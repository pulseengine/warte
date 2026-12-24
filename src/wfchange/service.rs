//! The second App's tokens and warte's GitHub calls for workflow changes:
//! minting a one-repository token, revoking it, opening and merging the pull
//! request, and reconciling every push the App made against approvals.
//! Tokens stay in memory; errors never carry a token or the key.

use super::config::WorkflowPushConfig;
use super::merge::{Check, PullState, Verdict};
use super::store::{self, Store};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};
use std::sync::Mutex;

pub const STEP_PUSH: &str = "push";
pub const STEP_PR: &str = "pr";
pub const STEP_MERGE: &str = "merge";

/// No push this long after a push claim raises the alarm.
pub const PUSH_DEADLINE_S: i64 = 20 * 60;

pub fn branch_of(id: i64) -> String {
    format!("agent-wf/{id}")
}

/// The permissions of every token this App mints. Nothing else, ever.
pub fn permissions() -> BTreeMap<String, String> {
    ["contents", "workflows", "pull_requests"]
        .iter()
        .map(|k| (k.to_string(), "write".to_string()))
        .collect()
}

pub struct Service {
    pub cfg: WorkflowPushConfig,
    pub store: Store,
    pub http: reqwest::Client,
    pub scratch: std::path::PathBuf,
    /// (item, step) -> (token, minted_at). Memory only.
    live: Mutex<HashMap<(i64, String), (String, i64)>>,
    /// The broker App, for read tokens only.
    reader: Option<crate::ghtoken::GithubAppConfig>,
    /// account -> (read token, None after a refused mint; minted_at). Memory only.
    read_tokens: Mutex<HashMap<String, (Option<String>, i64)>>,
    /// How many passes of the timer have ended.
    pub passes: std::sync::atomic::AtomicU64,
    /// Serialises submits and claims so the open limits and single use hold.
    pub lock: tokio::sync::Mutex<()>,
}

fn api_err(what: &str, status: u16) -> String {
    format!("GitHub answered {status} to {what}")
}

impl Service {
    pub fn new(
        cfg: WorkflowPushConfig,
        store: Store,
        scratch: std::path::PathBuf,
        reader: Option<crate::ghtoken::GithubAppConfig>,
    ) -> Self {
        // a token stays on the server that gave it
        let host = |u: &str| u.trim_end_matches('/').to_ascii_lowercase();
        let reader = reader.filter(|r| host(&r.api_base) == host(&cfg.api_base));
        Service {
            cfg,
            store,
            http: crate::tls::http()
                .user_agent("warte")
                .timeout(std::time::Duration::from_secs(30))
                .build()
                .unwrap_or_default(),
            scratch,
            live: Mutex::new(HashMap::new()),
            reader,
            read_tokens: Mutex::new(HashMap::new()),
            passes: Default::default(),
            lock: tokio::sync::Mutex::new(()),
        }
    }

    fn api(&self, path: &str) -> String {
        format!("{}{path}", self.cfg.api_base.trim_end_matches('/'))
    }

    async fn get(&self, path: &str, token: Option<&str>) -> Result<Value, String> {
        let mut r = self
            .http
            .get(self.api(path))
            .header("Accept", "application/vnd.github+json")
            .header("X-GitHub-Api-Version", "2022-11-28");
        if let Some(t) = token {
            r = r.bearer_auth(t);
        }
        let resp = r
            .send()
            .await
            .map_err(|_| "GitHub could not be reached".to_string())?;
        let s = resp.status().as_u16();
        if s != 200 {
            return Err(api_err("a read", s));
        }
        resp.json()
            .await
            .map_err(|_| "GitHub's answer did not parse".to_string())
    }

    /// A token of the broker App with metadata read and nothing else, kept
    /// for 50 minutes; a refused mint is tried again after ten. GitHub answers
    /// reads of public repositories to any App token, at the App's hourly
    /// limit rather than the 60 an address gets without one.
    async fn read_token(&self, account: &str) -> Option<String> {
        let app = self.reader.as_ref()?;
        let now = crate::hub::now();
        let kept = |m: &HashMap<String, (Option<String>, i64)>| {
            let (t, at) = m.get(account)?;
            let keep = if t.is_some() { 3000 } else { 600 };
            (now - at < keep).then(|| t.clone())
        };
        if let Some(t) = kept(&self.read_tokens.lock().unwrap_or_else(|e| e.into_inner())) {
            return t;
        }
        let perms = BTreeMap::from([("metadata".to_string(), "read".to_string())]);
        let t = crate::ghtoken::installation_token_with(&self.http, app, account, perms, now).await;
        if let Err(e) = &t {
            tracing::warn!(%e, "no read token for workflow changes; read without one");
        }
        let t = t.ok();
        self.read_tokens
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(account.to_string(), (t.clone(), now));
        t
    }

    /// Read about a public repository: with the read token, and without one
    /// when there is none or GitHub refuses it.
    async fn read(&self, repo: &str, path: &str) -> Result<Value, String> {
        let account = repo.split('/').next().unwrap_or("");
        if let Some(t) = self.read_token(account).await {
            if let Ok(v) = self.get(path, Some(&t)).await {
                return Ok(v);
            }
        }
        self.get(path, None).await
    }

    /// Every entry of a list. A page that cannot be read, or more than ten
    /// full ones, is an error, never a shorter list. So is a keyed list whose
    /// distinct entries do not add up to GitHub's total: one moved between
    /// two pages while they were read.
    async fn pages(&self, repo: &str, path: &str, key: Option<&str>) -> Result<Vec<Value>, String> {
        let mut out = Vec::new();
        for page in 1..=10 {
            let v = self
                .read(repo, &format!("{path}?per_page=100&page={page}"))
                .await?;
            let list = key.map_or(&v, |k| &v[k]).as_array();
            let list = list.ok_or("GitHub's answer is not the expected list")?;
            out.extend(list.iter().cloned());
            if list.len() < 100 {
                if key.is_some() {
                    let ids: std::collections::BTreeSet<i64> =
                        out.iter().filter_map(|e| e["id"].as_i64()).collect();
                    if v["total_count"].as_u64() != Some(ids.len() as u64) {
                        return Err("the list changed while it was read".into());
                    }
                }
                return Ok(out);
            }
        }
        Err("GitHub lists more than warte reads".into())
    }

    /// (default branch, its head SHA) of a public repository; refuses a private one.
    pub async fn public_default_head(&self, repo: &str) -> Result<(String, String), String> {
        let r = self.get(&format!("/repos/{repo}"), None).await
            .map_err(|_| "the repository is not public (private repositories are refused) or GitHub could not be read".to_string())?;
        if r["private"].as_bool() != Some(false) {
            return Err("private repositories are refused".into());
        }
        let branch = r["default_branch"]
            .as_str()
            .ok_or("no default branch")?
            .to_string();
        let h = self
            .get(&format!("/repos/{repo}/git/ref/heads/{branch}"), None)
            .await?;
        let sha = h["object"]["sha"].as_str().ok_or("no head")?.to_string();
        Ok((branch, sha))
    }

    /// Mints a token of the second App for one repository and records the
    /// claim. Refused if GitHub grants more than [`permissions`].
    pub async fn mint(
        &self,
        repo: &str,
        item: i64,
        step: &str,
        now: i64,
    ) -> Result<String, String> {
        let (account, name) = repo.split_once('/').ok_or("not owner/name")?;
        let installation = self
            .cfg
            .installation_for(account)
            .ok_or_else(|| format!("[workflow_push] has no installation for {account}"))?;
        let key = crate::ghtoken::load_key(&self.cfg.key_path)?;
        let jwt = crate::ghtoken::app_jwt(&key, self.cfg.app_id, now)?;
        let perms = permissions();
        let resp = self
            .http
            .post(self.api(&format!("/app/installations/{installation}/access_tokens")))
            .bearer_auth(&jwt)
            .header("Accept", "application/vnd.github+json")
            .header("X-GitHub-Api-Version", "2022-11-28")
            .json(&serde_json::json!({ "repositories": [name], "permissions": perms }))
            .send()
            .await
            .map_err(|_| "GitHub could not be reached for a token".to_string())?;
        let s = resp.status().as_u16();
        if s != 201 {
            return Err(api_err("the token request", s));
        }
        let v: Value = resp
            .json()
            .await
            .map_err(|_| "the token answer did not parse".to_string())?;
        let token = v["token"]
            .as_str()
            .ok_or("no token in the answer")?
            .to_string();
        let granted: BTreeMap<String, String> =
            serde_json::from_value(v["permissions"].clone()).unwrap_or_default();
        if crate::ghtoken::grants_more(&perms, &granted) {
            let _ = self.revoke(&token).await;
            return Err("GitHub granted the token more than asked; refused".into());
        }
        let claimed = self.store.try_claim(item, step, now).await;
        if !matches!(claimed, Ok(true)) {
            let _ = self.revoke(&token).await;
            return Err(match claimed {
                Ok(_) => "this step was claimed before".into(),
                Err(_) => "warte could not store the claim".into(),
            });
        }
        self.live
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert((item, step.to_string()), (token.clone(), now));
        Ok(token)
    }

    async fn revoke(&self, token: &str) -> bool {
        self.http
            .delete(self.api("/installation/token"))
            .bearer_auth(token)
            .header("Accept", "application/vnd.github+json")
            .header("X-GitHub-Api-Version", "2022-11-28")
            .send()
            .await
            .map(|r| r.status().as_u16() == 204)
            .unwrap_or(false)
    }

    /// Revokes warte's copy of a claim's token and records who confirmed it.
    pub async fn drop_token(&self, item: i64, step: &str, by: &str, now: i64) {
        let t = self
            .live
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&(item, step.to_string()));
        if let Some((t, _)) = t {
            let ok = self.revoke(&t).await;
            if by == "warte" && !ok {
                self.store
                    .alarm(
                        "workflow push token not revoked",
                        &format!("item {item} {step}"),
                        now,
                    )
                    .await;
                return;
            }
        }
        self.store.revoked(item, step, by, now).await;
    }

    pub fn live_count(&self) -> usize {
        self.live.lock().unwrap_or_else(|e| e.into_inner()).len()
    }

    /// Opens the pull request for a pushed item with a token used for this
    /// call only.
    pub async fn open_pr(&self, item: &store::Item, now: i64) -> Result<i64, String> {
        let step = format!("{STEP_PR}@{now}");
        let token = self.mint(&item.repo, item.id, &step, now).await?;
        let body = format!(
            "Workflow change {} from agent {}, approved in warte for commit {}. warte merges it only when every required check on that commit passed and the owner approved it here too.",
            item.id, item.agent, item.head_sha
        );
        let r = self
            .http
            .post(self.api(&format!("/repos/{}/pulls", item.repo)))
            .bearer_auth(&token)
            .header("Accept", "application/vnd.github+json")
            .json(&serde_json::json!({
                "title": format!("Workflow change {} ({})", item.id, &item.head_sha[..12]),
                "head": branch_of(item.id),
                "base": item.base_branch,
                "body": body,
            }))
            .send()
            .await;
        self.drop_token(item.id, &step, "warte", now).await;
        let resp = r.map_err(|_| "GitHub could not be reached".to_string())?;
        let s = resp.status().as_u16();
        if s != 201 {
            return Err(api_err("opening the pull request", s));
        }
        let v: Value = resp
            .json()
            .await
            .map_err(|_| "the answer did not parse".to_string())?;
        v["number"]
            .as_i64()
            .ok_or_else(|| "no pull request number".to_string())
    }

    /// What GitHub says about the item's pull request (public
    /// repositories only).
    pub async fn pull_state(&self, item: &store::Item) -> Result<(PullState, String), String> {
        let repo = &item.repo;
        let n = item.pr.ok_or("no pull request yet")?;
        let pr = self.read(repo, &format!("/repos/{repo}/pulls/{n}")).await?;
        if pr["base"]["repo"]["private"].as_bool() != Some(false) {
            return Err("the repository is not public".into());
        }
        let into = pr["base"]["ref"].as_str();
        let into = into.ok_or("the pull request names no base branch")?;
        let head = pr["head"]["sha"].as_str().unwrap_or("").to_string();
        let node = pr["node_id"].as_str().unwrap_or("").to_string();
        let reviews = self
            .pages(repo, &format!("/repos/{repo}/pulls/{n}/reviews"), None)
            .await?;
        let mut newest: BTreeMap<String, (String, String)> = BTreeMap::new();
        for r in &reviews {
            let (Some(login), Some(state)) = (r["user"]["login"].as_str(), r["state"].as_str())
            else {
                continue;
            };
            if state == "COMMENTED" {
                continue;
            }
            newest.insert(
                login.to_string(),
                (
                    state.to_string(),
                    r["commit_id"].as_str().unwrap_or("").to_string(),
                ),
            );
        }
        let base = crate::owneractions::resolve::enc(&item.base_branch, true);
        let rules = self
            .pages(repo, &format!("/repos/{repo}/rules/branches/{base}"), None)
            .await?;
        let branch = self
            .read(repo, &format!("/repos/{repo}/branches/{base}"))
            .await?;
        let required = super::merge::required_of(&rules, &branch)?;
        let merge_queue = rules.iter().any(|r| r["type"] == "merge_queue");
        let mut checks = Vec::new();
        for c in self
            .pages(
                repo,
                &format!("/repos/{repo}/commits/{head}/check-runs"),
                Some("check_runs"),
            )
            .await?
        {
            checks.push(Check {
                name: c["name"].as_str().unwrap_or("").to_string(),
                app: Some(
                    c["app"]["id"]
                        .as_i64()
                        .map(|i| i.to_string())
                        .unwrap_or_default(),
                ),
                status: c["status"].as_str().unwrap_or("").to_string(),
                conclusion: c["conclusion"].as_str().map(String::from),
            });
        }
        for s in self
            .pages(
                repo,
                &format!("/repos/{repo}/commits/{head}/status"),
                Some("statuses"),
            )
            .await?
        {
            checks.push(Check {
                name: s["context"].as_str().unwrap_or("").to_string(),
                app: None,
                status: s["state"].as_str().unwrap_or("").to_string(),
                conclusion: None,
            });
        }
        Ok((
            PullState {
                head_sha: head,
                open: pr["state"] == "open",
                merged: pr["merged"] == true,
                merged_by: pr["merged_by"]["login"].as_str().map(String::from),
                base_changed: into != item.base_branch,
                conflicts: pr["mergeable_state"] == "dirty",
                behind: pr["mergeable_state"] == "behind",
                merge_queue,
                reviews: newest.into_iter().map(|(l, (s, c))| (l, s, c)).collect(),
                required,
                checks,
            },
            node,
        ))
    }

    /// Merges or enqueues, pinned to the approved SHA, with a token used for
    /// this call only. True when it went into the approved branch, false when
    /// the base changed in between; an error also when the base cannot be
    /// read afterwards, and the next pass then judges what GitHub shows.
    pub async fn merge(
        &self,
        item: &store::Item,
        how: &Verdict,
        node: &str,
        now: i64,
    ) -> Result<bool, String> {
        let step = format!("{STEP_MERGE}@{now}");
        let token = self.mint(&item.repo, item.id, &step, now).await?;
        // the base is read once more directly before the merge
        let ready = match self.base_is_still(item).await {
            Ok(true) if self.store.ask_merge(item.id, now).await => Ok(()),
            Ok(true) => Err("the merge could not be recorded".to_string()),
            Ok(false) => Err("the base branch changed after the checks were read".into()),
            Err(e) => Err(e),
        };
        if let Err(e) = ready {
            self.drop_token(item.id, &step, "warte", now).await;
            return Err(e);
        }
        let r = match how {
            Verdict::Merge => self
                .http
                .put(self.api(&format!("/repos/{}/pulls/{}/merge", item.repo, item.pr.unwrap_or(0))))
                .bearer_auth(&token)
                .header("Accept", "application/vnd.github+json")
                .json(&serde_json::json!({ "sha": item.head_sha, "merge_method": "squash" }))
                .send()
                .await
                .map(|r| match r.status().as_u16() {
                    200 => Some(true),
                    400..=499 => Some(false),
                    // it may have merged before it failed to say so
                    _ => None,
                }),
            Verdict::Enqueue => match self
                .http
                .post(self.api("/graphql"))
                .bearer_auth(&token)
                .json(&serde_json::json!({
                    "query": "mutation($id: ID!, $oid: GitObjectID!) { enqueuePullRequest(input: {pullRequestId: $id, expectedHeadOid: $oid}) { clientMutationId } }",
                    "variables": { "id": node, "oid": item.head_sha },
                }))
                .send()
                .await
            {
                // GraphQL refuses with 200 and a list of errors
                Ok(r) if r.status().as_u16() == 200 => r.json::<Value>().await.map(|v| {
                    Some(v["errors"].is_null() && v["data"]["enqueuePullRequest"].is_object())
                }),
                Ok(r) if r.status().is_client_error() => Ok(Some(false)),
                Ok(_) => Ok(None),
                Err(e) => Err(e),
            },
            _ => Ok(Some(false)),
        };
        self.drop_token(item.id, &step, "warte", now).await;
        match r {
            Ok(Some(true)) => {
                // and once after it (REQ-WFPUSH-008)
                let still = self.base_is_still(item).await;
                if still != Ok(true) {
                    let what = format!("{}#{}", item.repo, item.pr.unwrap_or(0));
                    tracing::error!(item = item.id, ?still, "base after the merge");
                    let rule = match how {
                        Verdict::Enqueue => "a queued change's base branch is not confirmed",
                        _ => "a merged change's base branch is not confirmed",
                    };
                    self.store.alarm(rule, &what, now).await;
                }
                still
            }
            Ok(Some(false)) => {
                self.store.merge_refused(item.id, now).await;
                Err("GitHub refused the merge".into())
            }
            _ => Err("GitHub's answer to the merge was lost".into()),
        }
    }

    /// Whether the pull request still goes into the branch that was approved.
    async fn base_is_still(&self, item: &store::Item) -> Result<bool, String> {
        let path = format!("/repos/{}/pulls/{}", item.repo, item.pr.unwrap_or(0));
        let pr = self.read(&item.repo, &path).await?;
        match pr["base"]["ref"].as_str() {
            Some(b) => Ok(b == item.base_branch),
            None => Err("the pull request names no base branch".into()),
        }
    }

    /// One pass: revoke tokens past their deadline, alarm on claims whose
    /// revocation cannot be confirmed, alarm on a push claim that
    /// never pushed, then reconcile the App's pushes against approvals, and
    /// advance pushed items toward the merge.
    pub async fn sweep(&self, now: i64) {
        let due: Vec<(i64, String)> = self
            .live
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .filter(|(_, (_, at))| now - at >= store::REVOKE_AFTER_S)
            .map(|((i, s), _)| (*i, s.clone()))
            .collect();
        for (i, s) in due {
            self.drop_token(i, &s, "warte", now).await;
        }
        for (item, step, minted) in self.store.unconfirmed(now).await {
            let held = self
                .live
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .contains_key(&(item, step.clone()));
            if !held && now - minted >= 0 {
                self.store
                    .alarm(
                        "workflow push token revocation unconfirmed",
                        &format!("item {item} {step}"),
                        now,
                    )
                    .await;
                self.store.mark_alarmed(item, &step).await;
            }
        }
        for it in self.store.in_states(&[store::APPROVED]).await {
            let claimed = self
                .store
                .live_claims(now)
                .await
                .into_iter()
                .any(|(i, s, at)| i == it.id && s == STEP_PUSH && now - at >= PUSH_DEADLINE_S);
            if claimed {
                self.store
                    .alarm(
                        "workflow push claimed but not pushed",
                        &format!("item {}", it.id),
                        now,
                    )
                    .await;
                self.store.mark_alarmed(it.id, STEP_PUSH).await;
            }
        }
        self.reconcile(now).await;
        self.advance(now).await;
    }

    /// Every push by the App inside a live claim's hour must be the approved
    /// SHA to the item's branch, or the commit of a merge warte asked for.
    async fn reconcile(&self, now: i64) {
        let claims = self.store.live_claims(now).await;
        let mut repos: BTreeMap<String, Vec<i64>> = BTreeMap::new();
        for (item, _, _) in &claims {
            if let Some(it) = self.store.get(*item).await {
                repos.entry(it.repo.clone()).or_default().push(*item);
            }
        }
        let bot = format!("{}[bot]", self.cfg.app_slug);
        for (repo, items) in repos {
            let Ok(ev) = self
                .read(&repo, &format!("/repos/{repo}/events?per_page=100"))
                .await
            else {
                continue;
            };
            let mut items_full = Vec::new();
            for i in &items {
                if let Some(it) = self.store.get(*i).await {
                    items_full.push(it);
                }
            }
            for e in ev.as_array().into_iter().flatten() {
                if e["actor"]["login"].as_str() != Some(bot.as_str()) {
                    continue;
                }
                let at = e["created_at"]
                    .as_str()
                    .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
                    .map(|d| d.timestamp())
                    .unwrap_or(0);
                if now - at > store::TOKEN_LIFE_S {
                    continue;
                }
                let kind = e["type"].as_str().unwrap_or("");
                let ok = match kind {
                    "PushEvent" => {
                        let r = e["payload"]["ref"].as_str().unwrap_or("");
                        let head = e["payload"]["head"].as_str().unwrap_or("");
                        items_full.iter().any(|it| {
                            r == format!("refs/heads/{}", branch_of(it.id)) && head == it.head_sha
                        }) || match self.our_merge(&items_full, &e["payload"]).await {
                            Ok(yes) => yes,
                            // read again next pass, but not for ever
                            Err(e) if now - at < 600 => {
                                tracing::warn!(%repo, %e, "merge not confirmed; read again");
                                continue;
                            }
                            Err(_) => false,
                        }
                    }
                    "PullRequestEvent" | "PullRequestReviewEvent" => true,
                    "CreateEvent" => {
                        e["payload"]["ref_type"] == "branch"
                            && items_full.iter().any(|it| {
                                e["payload"]["ref"].as_str() == Some(branch_of(it.id).as_str())
                            })
                    }
                    "DeleteEvent" => {
                        e["payload"]["ref_type"] == "branch"
                            && items_full.iter().any(|it| {
                                e["payload"]["ref"].as_str() == Some(branch_of(it.id).as_str())
                            })
                    }
                    _ => false,
                };
                if !ok {
                    self.store
                        .alarm(
                            "workflow push App changed a repository without an approval",
                            &format!("{repo}: {kind} {}", e["id"].as_str().unwrap_or("")),
                            now,
                        )
                        .await;
                }
            }
        }
    }

    /// Whether `head`, pushed to `r`, is the merge of an approved change that
    /// warte asked GitHub for. The state in the store is not enough: the
    /// answer may have been lost, and another push may follow a merge. Nor is
    /// GitHub's "merged": it also says that of a commit pushed directly on top
    /// of the approved one. A squash is one commit on the old base, without
    /// the approved commit in its history.
    async fn our_merge(&self, items: &[store::Item], push: &Value) -> Result<bool, String> {
        let text = |k: &str| push[k].as_str().unwrap_or("");
        let (r, head, before) = (text("ref"), text("head"), text("before"));
        for it in items {
            let Some(n) = it.pr else { continue };
            if r != format!("refs/heads/{}", it.base_branch) || !self.store.asked_merge(it.id).await
            {
                continue;
            }
            let read = |path: String| async move {
                let path = format!("/repos/{}{path}", it.repo);
                self.read(&it.repo, &path).await
            };
            let pr = read(format!("/pulls/{n}")).await?;
            let named = pr["merged"] == true
                && !head.is_empty()
                && pr["merge_commit_sha"].as_str() == Some(head)
                && pr["head"]["sha"].as_str() == Some(it.head_sha.as_str())
                && pr["base"]["ref"].as_str() == Some(it.base_branch.as_str());
            if !named {
                continue;
            }
            let commit = read(format!("/commits/{head}")).await?;
            let since = read(format!("/compare/{}...{head}", it.head_sha)).await?;
            let parents = commit["parents"].as_array().map(Vec::as_slice);
            return Ok(since["status"] == "diverged"
                && matches!(parents, Some([p]) if p["sha"].as_str() == Some(before)));
        }
        Ok(false)
    }

    /// Pushed items: open the PR if missing, then merge under the rule.
    async fn advance(&self, now: i64) {
        for it in self.store.in_states(&[store::PUSHED]).await {
            if it.pr.is_none() {
                match self.open_pr(&it, now).await {
                    Ok(n) => self.store.set_pr(it.id, n).await,
                    Err(e) => tracing::warn!(item = it.id, %e, "pull request not opened"),
                }
                continue;
            }
            let (pr, node) = match self.pull_state(&it).await {
                Ok(x) => x,
                Err(e) => {
                    tracing::warn!(item = it.id, %e, "pull request not read; tried again");
                    continue;
                }
            };
            // a merge by the App, or by nobody named, that is not warte's
            let app = format!("{}[bot]", self.cfg.app_slug);
            if pr.merged && pr.merged_by.as_deref().is_none_or(|b| b == app) {
                let approved = pr.head_sha == it.head_sha && !pr.base_changed;
                if !approved || !self.store.asked_merge(it.id).await {
                    let what = format!("{}#{}", it.repo, it.pr.unwrap_or(0));
                    self.store
                        .alarm("a change was merged without warte asking", &what, now)
                        .await;
                }
            }
            match super::merge::verdict(&it.head_sha, &self.cfg.owner_login, &pr) {
                v @ (Verdict::Merge | Verdict::Enqueue) => {
                    match self.merge(&it, &v, &node, now).await {
                        // Merged, or queued: the queue merges it or drops it, and
                        // either shows on GitHub, not here.
                        Ok(true) => {
                            self.store.merged(it.id, now).await;
                        }
                        Ok(false) => {
                            let why = match v {
                                Verdict::Enqueue => "its base branch changed after it was queued",
                                _ => "it was merged into another branch than the approved one",
                            };
                            self.store
                                .transition(it.id, store::PUSHED, store::RETURNED, Some(why))
                                .await;
                        }
                        Err(e) => tracing::warn!(item = it.id, %e, "merge not confirmed"),
                    }
                }
                Verdict::Merged => {
                    self.store.merged(it.id, now).await;
                }
                Verdict::Return(why) => {
                    self.store
                        .transition(it.id, store::PUSHED, store::RETURNED, Some(&why))
                        .await;
                }
                Verdict::Wait(_) => {}
            }
        }
    }
}

pub fn spawn(s: std::sync::Arc<Service>) {
    tokio::spawn(async move {
        let mut t = tokio::time::interval(std::time::Duration::from_secs(120));
        loop {
            t.tick().await;
            s.sweep(crate::hub::now()).await;
            s.passes.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
    });
}
