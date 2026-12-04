//! The second App's tokens and warte's GitHub calls for workflow changes:
//! minting a one-repository token, revoking it, opening and merging the pull
//! request, and reconciling every push the App made against approvals.
//! Tokens stay in memory; errors never carry a token or the key.

use super::config::WorkflowPushConfig;
use super::merge::{Check, PullState, Required, Verdict};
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
    /// Serialises submits and claims so the open limits and single use hold.
    pub lock: tokio::sync::Mutex<()>,
}

fn api_err(what: &str, status: u16) -> String {
    format!("GitHub answered {status} to {what}")
}

impl Service {
    pub fn new(cfg: WorkflowPushConfig, store: Store, scratch: std::path::PathBuf) -> Self {
        Service {
            cfg,
            store,
            http: reqwest::Client::builder()
                .user_agent("warte")
                .timeout(std::time::Duration::from_secs(30))
                .build()
                .unwrap_or_default(),
            scratch,
            live: Mutex::new(HashMap::new()),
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
        if !self.store.claim(item, step, now).await {
            let _ = self.revoke(&token).await;
            return Err("this step was claimed before".into());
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

    /// What GitHub says about the item's pull request, read without a token
    /// (public repositories only).
    pub async fn pull_state(&self, item: &store::Item) -> Result<(PullState, String), String> {
        let repo = &item.repo;
        let n = item.pr.ok_or("no pull request yet")?;
        let pr = self.get(&format!("/repos/{repo}/pulls/{n}"), None).await?;
        let head = pr["head"]["sha"].as_str().unwrap_or("").to_string();
        let node = pr["node_id"].as_str().unwrap_or("").to_string();
        let reviews = self
            .get(
                &format!("/repos/{repo}/pulls/{n}/reviews?per_page=100"),
                None,
            )
            .await?;
        let mut newest: BTreeMap<String, (String, String)> = BTreeMap::new();
        for r in reviews.as_array().into_iter().flatten() {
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
        let rules = self
            .get(
                &format!("/repos/{repo}/rules/branches/{}", item.base_branch),
                None,
            )
            .await
            .unwrap_or(Value::Null);
        let mut required = Vec::new();
        let mut merge_queue = false;
        for r in rules.as_array().into_iter().flatten() {
            match r["type"].as_str() {
                Some("required_status_checks") => {
                    for c in r["parameters"]["required_status_checks"]
                        .as_array()
                        .into_iter()
                        .flatten()
                    {
                        if let Some(ctx) = c["context"].as_str() {
                            required.push(Required {
                                context: ctx.to_string(),
                                app: c["integration_id"].as_i64().map(|i| i.to_string()),
                            });
                        }
                    }
                }
                Some("merge_queue") => merge_queue = true,
                _ => {}
            }
        }
        let mut checks = Vec::new();
        let runs = self
            .get(
                &format!("/repos/{repo}/commits/{head}/check-runs?per_page=100"),
                None,
            )
            .await?;
        for c in runs["check_runs"].as_array().into_iter().flatten() {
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
        let st = self
            .get(&format!("/repos/{repo}/commits/{head}/status"), None)
            .await?;
        for s in st["statuses"].as_array().into_iter().flatten() {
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
    /// this call only.
    pub async fn merge(
        &self,
        item: &store::Item,
        how: &Verdict,
        node: &str,
        now: i64,
    ) -> Result<(), String> {
        let step = format!("{STEP_MERGE}@{now}");
        let token = self.mint(&item.repo, item.id, &step, now).await?;
        let r = match how {
            Verdict::Merge => self
                .http
                .put(self.api(&format!("/repos/{}/pulls/{}/merge", item.repo, item.pr.unwrap_or(0))))
                .bearer_auth(&token)
                .header("Accept", "application/vnd.github+json")
                .json(&serde_json::json!({ "sha": item.head_sha, "merge_method": "squash" }))
                .send()
                .await
                .map(|r| r.status().as_u16() == 200),
            Verdict::Enqueue => self
                .http
                .post(self.api("/graphql"))
                .bearer_auth(&token)
                .json(&serde_json::json!({
                    "query": "mutation($id: ID!, $oid: GitObjectID!) { enqueuePullRequest(input: {pullRequestId: $id, expectedHeadOid: $oid}) { clientMutationId } }",
                    "variables": { "id": node, "oid": item.head_sha },
                }))
                .send()
                .await
                .map(|r| r.status().as_u16() == 200),
            _ => Ok(false),
        };
        self.drop_token(item.id, &step, "warte", now).await;
        match r {
            Ok(true) => Ok(()),
            _ => Err("GitHub refused the merge".into()),
        }
    }

    /// One pass: revoke tokens past their deadline, alarm on claims whose
    /// revocation is unconfirmed after a restart, alarm on a push claim that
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
                        &format!("item {item} {step}, live until its hour ends"),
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
    /// SHA to the item's branch, or the default branch after warte merged.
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
                .get(&format!("/repos/{repo}/events?per_page=100"), None)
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
                            (r == format!("refs/heads/{}", branch_of(it.id)) && head == it.head_sha)
                                || (r == format!("refs/heads/{}", it.base_branch)
                                    && it.state == store::MERGED)
                        })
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
            let Ok((pr, node)) = self.pull_state(&it).await else {
                continue;
            };
            match super::merge::verdict(&it.head_sha, &self.cfg.owner_login, &pr) {
                v @ (Verdict::Merge | Verdict::Enqueue) => {
                    match self.merge(&it, &v, &node, now).await {
                        // Merged, or queued: the queue merges it or drops it, and
                        // either shows on GitHub, not here.
                        Ok(()) => {
                            self.store.merged(it.id, now).await;
                        }
                        Err(e) => tracing::warn!(item = it.id, %e, "merge refused"),
                    }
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
        }
    });
}
