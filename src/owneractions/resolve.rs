//! warte resolves an owner action itself when its `done_when` holds
//! (REQ-OWNERACT-003): at intake, and every 10 minutes for open items whose
//! repository is in the `[owner_actions]` account, else the `[routing]` one
//! (REQ-OWNERACT-004). GET only, with read-only App tokens
//! that are never handed out.

use super::{fold, Done, DoneWhen, ResolvedBy, DONE_KIND, KIND, SCHEMA_VERSION};
use crate::server::AppState;
use serde_json::Value;
use std::collections::BTreeMap;

/// Seconds between passes.
pub const INTERVAL_S: u64 = 600;

/// Every stored action and resolution, (agents row id, content).
pub async fn load(state: &AppState) -> (Vec<(String, Value)>, Vec<(String, Value)>) {
    let q = |kind: &'static str| {
        sqlx::query_as::<_, (String, String)>(
            "SELECT agent_id, content FROM agent_data WHERE data_type = ? ORDER BY captured_at DESC LIMIT 5000",
        )
        .bind(kind)
        .fetch_all(state.db.pool())
    };
    let parse = |rows: Vec<(String, String)>| {
        rows.into_iter()
            .filter_map(|(a, c)| serde_json::from_str(&c).ok().map(|v| (a, v)))
            .collect::<Vec<_>>()
    };
    (
        parse(q(KIND).await.unwrap_or_default()),
        parse(q(DONE_KIND).await.unwrap_or_default()),
    )
}

/// Store one row on an agents row.
pub async fn put(state: &AppState, agent_row: &str, kind: &str, content: &Value) -> bool {
    let r = sqlx::query(
        "INSERT INTO agent_data (id, agent_id, data_type, content, captured_at, instance_id) VALUES (?, ?, ?, ?, ?, ?)",
    )
    .bind(uuid::Uuid::now_v7().to_string())
    .bind(agent_row)
    .bind(kind)
    .bind(content.to_string())
    .bind(chrono::Utc::now().to_rfc3339())
    .bind(state.config.instance_id())
    .execute(state.db.pool())
    .await;
    if let Err(e) = &r {
        tracing::error!(error = %e, kind, "owner action row");
    }
    r.is_ok()
}

/// Whether GitHub's answer shows the condition holds; None when the answer
/// does not say.
pub fn holds(dw: &DoneWhen, v: &Value) -> Option<bool> {
    match dw {
        DoneWhen::PrMerged { .. } => v["merged"].as_bool(),
        DoneWhen::RunSuccess { .. } => {
            let status = v["status"].as_str()?;
            Some(status == "completed" && v["conclusion"].as_str() == Some("success"))
        }
        DoneWhen::BranchAt { sha, .. } => v["commit"]["sha"]
            .as_str()
            .map(|s| s.eq_ignore_ascii_case(sha)),
        DoneWhen::Manual => None,
    }
}

/// The API path warte reads for it.
pub fn path(dw: &DoneWhen) -> Option<String> {
    match dw {
        DoneWhen::PrMerged { repo, number } => Some(format!("/repos/{repo}/pulls/{number}")),
        DoneWhen::RunSuccess { repo, run } => Some(format!("/repos/{repo}/actions/runs/{run}")),
        DoneWhen::BranchAt { repo, branch, .. } => Some(format!("/repos/{repo}/branches/{branch}")),
        DoneWhen::Manual => None,
    }
}

/// Only repositories of the account warte reads for routing.
pub fn in_scope(dw: &DoneWhen, account: &str) -> bool {
    dw.repo()
        .and_then(|r| r.split_once('/'))
        .is_some_and(|(o, _)| !account.is_empty() && o.eq_ignore_ascii_case(account))
}

fn perms(branch: bool) -> BTreeMap<String, String> {
    let keys: &[&str] = if branch {
        &["contents"]
    } else {
        &["actions", "pull_requests"]
    };
    keys.iter()
        .map(|k| (k.to_string(), "read".to_string()))
        .collect()
}

struct Reader {
    http: reqwest::Client,
    app: crate::ghtoken::GithubAppConfig,
    account: String,
    tokens: BTreeMap<bool, Option<String>>,
}

impl Reader {
    fn new(state: &AppState) -> Option<Reader> {
        let account = super::resolver_account(&state.config)?;
        let app = state.config.github_app.clone()?;
        let http = reqwest::Client::builder()
            .user_agent("warte")
            .timeout(std::time::Duration::from_secs(15))
            .build()
            .ok()?;
        Some(Reader {
            http,
            app,
            account,
            tokens: BTreeMap::new(),
        })
    }

    async fn check(&mut self, dw: &DoneWhen) -> Option<bool> {
        if !in_scope(dw, &self.account) {
            return None;
        }
        let branch = matches!(dw, DoneWhen::BranchAt { .. });
        if !self.tokens.contains_key(&branch) {
            let t = crate::ghtoken::installation_token_with(
                &self.http,
                &self.app,
                &self.account,
                perms(branch),
                crate::hub::now(),
            )
            .await;
            if let Err(e) = &t {
                tracing::warn!(error = %e, "owner actions: no read token");
            }
            self.tokens.insert(branch, t.ok());
        }
        let token = self.tokens.get(&branch)?.as_ref()?;
        let r = self
            .http
            .get(format!(
                "{}{}",
                self.app.api_base.trim_end_matches('/'),
                path(dw)?
            ))
            .bearer_auth(token)
            .header("Accept", "application/vnd.github+json")
            .header("X-GitHub-Api-Version", "2022-11-28")
            .send()
            .await
            .ok()?;
        if !r.status().is_success() {
            tracing::warn!(
                status = r.status().as_u16(),
                "owner actions: GitHub read refused"
            );
            return None;
        }
        holds(dw, &r.json().await.ok()?)
    }
}

fn done_row(id: &str) -> Value {
    serde_json::to_value(Done {
        schema_version: SCHEMA_VERSION,
        id: id.to_string(),
        resolved_by: ResolvedBy::Warte,
        at: chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
    })
    .unwrap_or(Value::Null)
}

/// At intake: resolve the new item at once when its condition already holds.
/// True when it was resolved.
pub async fn at_intake(state: &AppState, agent_row: &str, id: &str, dw: &DoneWhen) -> bool {
    let Some(mut r) = Reader::new(state) else {
        return false;
    };
    if r.check(dw).await == Some(true) {
        return put(state, agent_row, DONE_KIND, &done_row(id)).await;
    }
    false
}

async fn pass(state: &AppState) {
    let Some(mut r) = Reader::new(state) else {
        return;
    };
    let (rows, dones) = load(state).await;
    let ghe = super::ghe_host(state.config.github.as_ref().map(|g| g.api_url.as_str()));
    let f = fold(&rows, &dones, ghe.as_deref(), crate::hub::now());
    for i in &f.open {
        if r.check(&i.done_when).await == Some(true) {
            put(state, &i.agent_row, DONE_KIND, &done_row(&i.id)).await;
        }
    }
}

/// Start the pass. Without `[github_app]` and an account from `[owner_actions]`
/// or `[routing]` it does not run, and the owner's button is the only
/// resolution.
pub fn spawn(state: AppState) {
    if super::resolver_account(&state.config).is_none() {
        return;
    }
    tokio::spawn(async move {
        loop {
            pass(&state).await;
            tokio::time::sleep(std::time::Duration::from_secs(INTERVAL_S)).await;
        }
    });
}
