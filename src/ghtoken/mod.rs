//! Per-agent GitHub tokens (REQ-GHTOKEN-001..004, #189).
//!
//! An agent exchanges its warte bearer token (right `github:token`, bound to
//! its own name) for a GitHub App installation token that lasts one hour and
//! reaches only the repositories the operator assigned to it on the host.
//! warte signs the App JWT with the App's private key, which the operator
//! places on the host; warte never generates, uploads or logs it.
//!
//! Nothing is kept at rest: issued tokens live in memory only, so that an
//! agent removed or re-scoped on the host has its live tokens revoked within
//! a minute (`sweep`). The audit log names the agent, repositories,
//! permissions, expiry and outcome; never the token, nor a hash of it.

use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use base64::Engine;
use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

/// Most repositories one agent may be assigned, and one token may reach.
pub const MAX_REPOS: usize = 10;
/// A live token with more than this left is handed out again instead of a
/// new one being minted.
pub const REUSE_MIN_LEFT_S: i64 = 15 * 60;
/// How often live tokens are checked against the agents and assignments.
pub const SWEEP_EVERY_S: u64 = 60;

/// The permissions a token may carry, and the most each may be. `actions`
/// write and `workflows` are never in the configured set: the operator grants
/// `actions:write` per agent (see [`Grant`]), which lets the agent ask warte
/// for a re-run and never joins a token; `workflows` is never granted.
/// `checks` read lets agents read check runs on private repositories
/// (owner decision 2026-12-09); it is in no default, because GitHub refuses a
/// whole token when an installation has not accepted a permission it asks for.
const CEILING: [(&str, &str); 6] = [
    ("contents", "write"),
    ("pull_requests", "write"),
    ("issues", "write"),
    ("actions", "read"),
    ("metadata", "read"),
    ("checks", "read"),
];

/// What tokens carry when `[github_app] permissions` is not set.
const DEFAULT_PERMISSIONS: [(&str, &str); 5] = [
    ("contents", "write"),
    ("pull_requests", "write"),
    ("issues", "write"),
    ("actions", "read"),
    ("metadata", "read"),
];

fn level(v: &str) -> Option<u8> {
    match v {
        "read" => Some(1),
        "write" => Some(2),
        _ => None,
    }
}

fn default_api() -> String {
    "https://api.github.com".into()
}
fn default_permissions() -> BTreeMap<String, String> {
    DEFAULT_PERMISSIONS
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}
fn default_per_agent() -> u32 {
    12
}
fn default_global() -> u32 {
    300
}

/// `[github_app]` in warte's config. Without it the route answers 404.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct GithubAppConfig {
    /// The App's id.
    pub app_id: u64,
    /// The installation whose tokens are minted, with `account`. Optional when
    /// `[[github_app.installation]]` lists the installations instead.
    #[serde(default)]
    pub installation_id: Option<u64>,
    /// The account (organisation or user) that installation belongs to.
    #[serde(default)]
    pub account: Option<String>,
    /// More installations of the same App on other accounts
    /// (REQ-GHTOKEN-006). One token reaches repositories of one account only.
    #[serde(default, rename = "installation")]
    pub installations: Vec<Installation>,
    /// The App's private key (PEM, PKCS#1 or PKCS#8), readable by the owner only.
    pub key_path: PathBuf,
    #[serde(default = "default_api")]
    pub api_base: String,
    /// The permissions every token carries; may only lower the ceiling.
    #[serde(default = "default_permissions")]
    pub permissions: BTreeMap<String, String>,
    #[serde(default = "default_per_agent")]
    pub per_agent_per_hour: u32,
    #[serde(default = "default_global")]
    pub global_per_hour: u32,
}

/// One installation of the App: the account it is installed on and its id.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Installation {
    pub account: String,
    pub installation_id: u64,
}

impl GithubAppConfig {
    /// Every configured installation as (account, id): the top-level pair
    /// first, then the list.
    pub fn all_installations(&self) -> Vec<(String, u64)> {
        let mut v = Vec::new();
        if let (Some(a), Some(i)) = (&self.account, self.installation_id) {
            v.push((a.clone(), i));
        }
        v.extend(
            self.installations
                .iter()
                .map(|i| (i.account.clone(), i.installation_id)),
        );
        v
    }

    /// The installation id for `account`, compared without case.
    pub fn installation_for(&self, account: &str) -> Option<u64> {
        self.all_installations()
            .into_iter()
            .find(|(a, _)| a.eq_ignore_ascii_case(account))
            .map(|(_, i)| i)
    }

    /// Refuse a plain-http API, a permission above the ceiling, or limits
    /// that make no sense.
    pub fn check(&self) -> Result<(), String> {
        let loopback = ["http://127.0.0.1:", "http://localhost:"]
            .iter()
            .any(|p| self.api_base.starts_with(p));
        if !self.api_base.starts_with("https://") && !loopback {
            return Err("[github_app] api_base must be https (plain http only on loopback)".into());
        }
        if self.account.is_some() != self.installation_id.is_some() {
            return Err("[github_app] account and installation_id go together".into());
        }
        let all = self.all_installations();
        if all.is_empty() {
            return Err("[github_app] names no installation: set account and installation_id, or [[github_app.installation]]".into());
        }
        for (i, (a, id)) in all.iter().enumerate() {
            if !valid_part(a) {
                return Err(format!(
                    "[github_app] account {a:?} is not a GitHub account name"
                ));
            }
            if all[..i]
                .iter()
                .any(|(b, j)| b.eq_ignore_ascii_case(a) || j == id)
            {
                return Err(format!(
                    "[github_app] account {a} or installation {id} is listed twice"
                ));
            }
        }
        if self.permissions.is_empty() {
            return Err("[github_app] permissions is empty".into());
        }
        for (k, v) in &self.permissions {
            let Some((_, max)) = CEILING.iter().find(|(c, _)| c == k) else {
                if k == "workflows" {
                    return Err(
                        "[github_app] workflows is never in the configured set, and never granted per agent (owner decision 2026-12-02)".into(),
                    );
                }
                return Err(format!(
                    "[github_app] permission {k:?} is not one of {}",
                    CEILING.map(|(c, _)| c).join(", ")
                ));
            };
            match (level(v), level(max)) {
                (Some(a), Some(b)) if a <= b => {}
                (Some(_), _) => {
                    return Err(format!(
                        "[github_app] {k} may be at most {max}{}",
                        if *k == "actions" {
                            "; actions write is granted per agent with `warte agents repos grant`"
                        } else {
                            ""
                        }
                    ))
                }
                _ => return Err(format!("[github_app] {k} must be read or write")),
            }
        }
        if !(1..=60).contains(&self.per_agent_per_hour) {
            return Err("[github_app] per_agent_per_hour must be 1..=60".into());
        }
        if !(1..=5000).contains(&self.global_per_hour) {
            return Err("[github_app] global_per_hour must be 1..=5000".into());
        }
        Ok(())
    }
}

/// One part of `owner/name`: 1 to 100 of `A-Za-z0-9_.-`, not `.` or `..`.
fn valid_part(s: &str) -> bool {
    (1..=100).contains(&s.len())
        && s != "."
        && s != ".."
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b))
}

/// Is `s` an `owner/name` repository?
pub fn valid_repo(s: &str) -> bool {
    matches!(s.split_once('/'), Some((o, n)) if valid_part(o) && valid_part(n))
}

/// Read the App's private key. A key other users can read is refused; no
/// error quotes the file's contents.
pub fn load_key(path: &Path) -> Result<ring::rsa::KeyPair, String> {
    let shown = path.display();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(path)
            .map_err(|e| format!("{shown}: {}", e.kind()))?
            .permissions()
            .mode();
        if mode & 0o077 != 0 {
            return Err(format!(
                "{shown} is readable by other users (mode {:o}); chmod 600 it",
                mode & 0o777
            ));
        }
    }
    let text = std::fs::read_to_string(path).map_err(|e| format!("{shown}: {}", e.kind()))?;
    let block = |kind: &str| -> Option<Vec<u8>> {
        let begin = format!("-----BEGIN {kind}-----");
        let end = format!("-----END {kind}-----");
        let a = text.find(&begin)? + begin.len();
        let b = a + text[a..].find(&end)?;
        let body: String = text[a..b].chars().filter(|c| !c.is_whitespace()).collect();
        STANDARD.decode(body).ok()
    };
    let key = if let Some(der) = block("RSA PRIVATE KEY") {
        ring::rsa::KeyPair::from_der(&der)
    } else if let Some(der) = block("PRIVATE KEY") {
        ring::rsa::KeyPair::from_pkcs8(&der)
    } else {
        return Err(format!("{shown} holds no PEM RSA private key"));
    };
    key.map_err(|_| format!("{shown} is not a usable RSA private key"))
}

/// The App JWT GitHub asks for: RS256, issued a minute back for clock skew,
/// valid nine minutes (GitHub's limit is ten).
pub fn app_jwt(key: &ring::rsa::KeyPair, app_id: u64, now: i64) -> Result<String, String> {
    let head = URL_SAFE_NO_PAD.encode(br#"{"alg":"RS256","typ":"JWT"}"#);
    let claims = serde_json::json!({"iat": now - 60, "exp": now + 540, "iss": app_id.to_string()});
    let body = URL_SAFE_NO_PAD.encode(claims.to_string());
    let msg = format!("{head}.{body}");
    let mut sig = vec![0u8; key.public().modulus_len()];
    key.sign(
        &ring::signature::RSA_PKCS1_SHA256,
        &ring::rand::SystemRandom::new(),
        msg.as_bytes(),
        &mut sig,
    )
    .map_err(|_| "signing the App JWT failed".to_string())?;
    Ok(format!("{msg}.{}", URL_SAFE_NO_PAD.encode(sig)))
}

/// The agent name a warte token names, read without verifying it: for the
/// client, which needs the name for the path. The server verifies.
pub fn token_agent(token: &str) -> Option<String> {
    let mut parts = token.split('.');
    if parts.next()? != "warte1" {
        return None;
    }
    let payload = URL_SAFE_NO_PAD.decode(parts.next()?).ok()?;
    let v: serde_json::Value = serde_json::from_slice(&payload).ok()?;
    v.get("agent_id")?.as_str().map(str::to_string)
}

/// A permission the operator may grant one agent beyond the configured set.
/// Nothing else can be granted per agent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Grant {
    /// `actions: write` on warte's side: the agent may ask warte to re-run
    /// a failed or cancelled run (REQ-GHTOKEN-009); its tokens never carry it.
    ActionsWrite,
    /// `read-only`: the agent's tokens carry `contents: read` and nothing
    /// else, whatever the configured set says (REQ-GHTOKEN-007; owner
    /// decision 2026-12-01). Lowers, never raises; excludes actions:write.
    ReadOnly,
}

/// Why `workflows:write` is refused: withdrawn by the owner on 2026-12-02
/// (REQ-GHTOKEN-005). Workflow files change through the owner's own push.
/// At most this many agent re-runs of one run (REQ-GHTOKEN-009, once since REQ-GHTOKEN-011): a flaky or
/// broken job cannot loop; a further re-run is the owner's.
pub const MAX_RERUNS_PER_RUN: usize = 1;

/// What a re-run through warte did.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct RerunDone {
    /// The run's conclusion before the re-run.
    pub conclusion: String,
    /// The event that started the run.
    pub event: String,
    /// The names of the failed, cancelled or timed-out jobs restarted
    /// (REQ-GHTOKEN-011), at most 20, each at most 100 characters.
    pub jobs: Vec<String>,
}

/// The names of the failed, cancelled and timed-out jobs in GitHub's job
/// list of a run (REQ-GHTOKEN-011): the ones rerun-failed-jobs starts again.
/// At most 20 names, each cut to 100 characters, control characters dropped.
pub fn failed_jobs(list: &serde_json::Value) -> Vec<String> {
    list["jobs"]
        .as_array()
        .map(|a| a.as_slice())
        .unwrap_or_default()
        .iter()
        .filter(|j| {
            matches!(
                j["conclusion"].as_str(),
                Some("failure" | "cancelled" | "timed_out")
            )
        })
        .filter_map(|j| j["name"].as_str())
        .map(|n| n.chars().filter(|c| !c.is_control()).take(100).collect())
        .take(20)
        .collect()
}

/// Whether an agent may re-run a run, from GitHub's answer (REQ-GHTOKEN-009):
/// completed with failure, cancelled or timed_out, and not started by hand
/// (`workflow_dispatch`) or from outside (`repository_dispatch`). Starting a
/// run, above all a manually started publish run, stays the owner's.
pub fn rerun_allowed(status: &str, conclusion: Option<&str>, event: &str) -> Result<(), String> {
    if status != "completed" {
        return Err(format!("the run is {status}, not completed"));
    }
    match conclusion {
        Some("failure" | "cancelled" | "timed_out") => {}
        Some(c) => {
            return Err(format!(
                "the run concluded {c}; only a failed, cancelled or timed-out run is re-run"
            ))
        }
        None => return Err("the run has no conclusion".into()),
    }
    if matches!(event, "workflow_dispatch" | "repository_dispatch") {
        return Err(format!(
            "the run was started by {event}; only the owner re-runs a run started by hand"
        ));
    }
    Ok(())
}

pub const WORKFLOWS_WITHDRAWN: &str = "workflows:write is withdrawn (owner decision 2026-12-02): workflow files change through the owner's push, never with an agent token; grantable are actions:write and read-only";

/// What a read-only agent's tokens carry: contents and metadata, read.
pub fn read_only_permissions() -> BTreeMap<String, String> {
    [("contents", "read"), ("metadata", "read")]
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

impl Grant {
    /// The CLI spelling, `actions:write` or `read-only`.
    pub fn parse(s: &str) -> Option<Grant> {
        match s {
            "actions:write" => Some(Grant::ActionsWrite),
            "read-only" => Some(Grant::ReadOnly),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Grant::ActionsWrite => "actions:write",
            Grant::ReadOnly => "read-only",
        }
    }
}

/// What the operator assigned to one agent.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Assignment {
    /// The listed repositories; empty when `all_account` is set.
    pub repos: Vec<String>,
    pub actions_write: bool,
    /// A workflows:write grant stored before v1.6.66: listed so the operator
    /// sees it, never minted (REQ-GHTOKEN-005).
    pub workflows_withdrawn: bool,
    /// Tokens carry `contents: read` only (REQ-GHTOKEN-007).
    pub read_only: bool,
    /// Tokens reach every repository of this account's installation; only on
    /// a read-only agent (REQ-GHTOKEN-007).
    pub all_account: Option<String>,
    /// actions:write only on these repositories; None: all of the agent's
    /// (REQ-GHTOKEN-008).
    pub actions_repos: Option<Vec<String>>,
    /// The operator dropped the agent's live tokens at this time (unix
    /// milliseconds): none issued at or before it is handed out again
    /// (REQ-GHTOKEN-012).
    pub tokens_dropped_at: Option<i64>,
}

/// Whether a token over `repos` may carry a write grant limited to `only`:
/// every repository inside the list (an every-repository token never is).
pub fn within(only: &Option<Vec<String>>, repos: &[String]) -> bool {
    match only {
        None => true,
        Some(list) => repos
            .iter()
            .all(|r| !r.ends_with("/*") && list.iter().any(|x| x.eq_ignore_ascii_case(r))),
    }
}

impl Assignment {
    /// Whether a repository is within the assignment.
    pub fn covers(&self, repo: &str) -> bool {
        match &self.all_account {
            Some(a) => repo
                .split('/')
                .next()
                .is_some_and(|o| o.eq_ignore_ascii_case(a) && valid_repo(repo)),
            None => self.repos.iter().any(|r| r.eq_ignore_ascii_case(repo)),
        }
    }

    /// Whether the assignment names anything a token could reach.
    pub fn is_empty(&self) -> bool {
        self.repos.is_empty() && self.all_account.is_none()
    }
}

/// How an every-repository token's scope is written in answers and the audit.
pub fn all_of(account: &str) -> String {
    format!("{account}/*")
}

/// The operator-set scope, in warte's database (REQ-GHTOKEN-002).
#[derive(Clone)]
pub struct Store {
    pool: SqlitePool,
}

/// name, repos, actions_write, workflows_write, read_only, all_account.
type Row = (
    String,
    String,
    i64,
    i64,
    i64,
    Option<String>,
    Option<String>,
    Option<i64>,
);

fn assignment((n, r, a, w, ro, all, ar, dropped): Row) -> (String, Assignment) {
    let list = |s: Option<String>| s.and_then(|s| serde_json::from_str::<Vec<String>>(&s).ok());
    (
        n,
        Assignment {
            repos: serde_json::from_str(&r).unwrap_or_default(),
            actions_write: a != 0,
            workflows_withdrawn: w != 0,
            read_only: ro != 0,
            all_account: all.filter(|s| !s.is_empty()),
            actions_repos: list(ar),
            tokens_dropped_at: dropped,
        },
    )
}

fn db(e: sqlx::Error) -> String {
    format!("database error: {e}")
}

impl Store {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    pub async fn get(&self, name: &str) -> Result<Option<Assignment>, String> {
        let row: Option<Row> = sqlx::query_as(
            "SELECT name, repos, actions_write, workflows_write, read_only, all_account, actions_repos, tokens_dropped_at FROM agent_github WHERE name = ?",
        )
        .bind(name)
        .fetch_optional(&self.pool)
        .await
        .map_err(db)?;
        Ok(row.map(|r| assignment(r).1))
    }

    pub async fn list(&self) -> Result<Vec<(String, Assignment)>, String> {
        let rows: Vec<Row> = sqlx::query_as(
            "SELECT name, repos, actions_write, workflows_write, read_only, all_account, actions_repos, tokens_dropped_at FROM agent_github ORDER BY name",
        )
        .fetch_all(&self.pool)
        .await
        .map_err(db)?;
        Ok(rows.into_iter().map(assignment).collect())
    }

    /// Every repository of `account`'s installation for a read-only agent
    /// (REQ-GHTOKEN-007): refused unless the agent has `read-only` and the App
    /// is installed on the account. Setting a list again ends it.
    pub async fn set_all(
        &self,
        name: &str,
        account: &str,
        accounts: &[String],
    ) -> Result<(), String> {
        let Some(acct) = accounts.iter().find(|a| a.eq_ignore_ascii_case(account)) else {
            return Err(format!(
                "{account} is not an account the App is installed on ({})",
                accounts.join(", ")
            ));
        };
        match self.get(name).await? {
            None => {
                return Err(format!(
                    "{name} has no assignment; set repositories and grant read-only first"
                ))
            }
            Some(a) if !a.read_only => {
                return Err(format!(
                    "{name} is not read-only; --all is accepted only with read-only"
                ))
            }
            Some(_) => {}
        }
        sqlx::query(
            "UPDATE agent_github SET all_account = ?, repos = '[]', updated_at = ? WHERE name = ? AND read_only = 1",
        )
        .bind(acct)
        .bind(chrono::Utc::now().to_rfc3339())
        .bind(name)
        .execute(&self.pool)
        .await
        .map_err(db)?;
        Ok(())
    }

    /// Replace an agent's repositories (1..=MAX_REPOS, each `owner/name`).
    /// With accounts configured, each is under one of them, and all under the
    /// same one: a token cannot span accounts. Keeps its grants.
    pub async fn set_repos(
        &self,
        name: &str,
        repos: &[String],
        accounts: &[String],
    ) -> Result<Vec<String>, String> {
        let mut v: Vec<String> = Vec::new();
        for r in repos {
            if !valid_repo(r) {
                return Err(format!("{r:?} is not owner/name"));
            }
            let owner = r.split('/').next().unwrap_or("");
            if !accounts.is_empty() && !accounts.iter().any(|a| a.eq_ignore_ascii_case(owner)) {
                return Err(format!(
                    "{r} is not under an account the App is installed on ({})",
                    accounts.join(", ")
                ));
            }
            if let Some(first) = v.first() {
                let first_owner = first.split('/').next().unwrap_or("");
                if !accounts.is_empty() && !first_owner.eq_ignore_ascii_case(owner) {
                    return Err(format!("{r} and {first} are under different accounts; one agent's repositories share one account"));
                }
            }
            if !v.iter().any(|x| x.eq_ignore_ascii_case(r)) {
                v.push(r.clone());
            }
        }
        if v.is_empty() || v.len() > MAX_REPOS {
            return Err(format!("assign 1 to {MAX_REPOS} repositories"));
        }
        v.sort();
        sqlx::query(
            "INSERT INTO agent_github (name, repos, actions_write, updated_at) VALUES (?, ?, 0, ?)
             ON CONFLICT(name) DO UPDATE SET repos = excluded.repos, all_account = NULL, updated_at = excluded.updated_at",
        )
        .bind(name)
        .bind(serde_json::to_string(&v).unwrap_or_default())
        .bind(chrono::Utc::now().to_rfc3339())
        .execute(&self.pool)
        .await
        .map_err(db)?;
        Ok(v)
    }

    /// Remove an agent's assignment; its live tokens are revoked by the next sweep.
    pub async fn clear(&self, name: &str) -> Result<bool, String> {
        let r = sqlx::query("DELETE FROM agent_github WHERE name = ?")
            .bind(name)
            .execute(&self.pool)
            .await
            .map_err(db)?;
        Ok(r.rows_affected() > 0)
    }

    /// Drop an agent's live tokens (REQ-GHTOKEN-012): none issued at or
    /// before `now_ms` (unix milliseconds) is handed out again, and the next sweep revokes them on
    /// GitHub. False when the agent has no repositories assigned.
    pub async fn drop_tokens(&self, name: &str, now_ms: i64) -> Result<bool, String> {
        let r = sqlx::query(
            "UPDATE agent_github SET tokens_dropped_at = ?, updated_at = ? WHERE name = ?",
        )
        .bind(now_ms)
        .bind(chrono::Utc::now().to_rfc3339())
        .bind(name)
        .execute(&self.pool)
        .await
        .map_err(db)?;
        Ok(r.rows_affected() > 0)
    }

    /// Grant or take back `actions: write` for an agent that has repositories.
    pub async fn set_actions_write(&self, name: &str, on: bool) -> Result<(), String> {
        self.set_grant(name, Grant::ActionsWrite, on).await
    }

    /// Clear a workflows:write grant stored before v1.6.66, so the listing
    /// stops showing it (REQ-GHTOKEN-005). It is never minted either way.
    pub async fn clear_withdrawn_workflows(&self, name: &str) -> Result<bool, String> {
        let r = sqlx::query(
            "UPDATE agent_github SET workflows_write = 0, updated_at = ? WHERE name = ? AND workflows_write != 0",
        )
        .bind(chrono::Utc::now().to_rfc3339())
        .bind(name)
        .execute(&self.pool)
        .await
        .map_err(db)?;
        Ok(r.rows_affected() > 0)
    }

    /// Grant or take back one per-agent permission, on all of the agent's
    /// repositories.
    pub async fn set_grant(&self, name: &str, grant: Grant, on: bool) -> Result<(), String> {
        self.set_grant_on(name, grant, on, &[]).await
    }

    /// Grant or take back one per-agent permission. A write grant with
    /// `repos` applies to those of the agent's repositories only
    /// (REQ-GHTOKEN-008); without, to all of them. Taking a grant back drops
    /// its list; to narrow it, grant it again with the smaller list.
    pub async fn set_grant_on(
        &self,
        name: &str,
        grant: Grant,
        on: bool,
        repos: &[String],
    ) -> Result<(), String> {
        let list: Option<String> = if repos.is_empty() || !on {
            None
        } else {
            if grant == Grant::ReadOnly {
                return Err("read-only applies to all of the agent's repositories; --repo is for write grants".into());
            }
            let Some(a) = self.get(name).await? else {
                return Err(format!(
                    "{name} has no repositories assigned; set them first"
                ));
            };
            let mut v: Vec<String> = vec![];
            for r in repos {
                let Some(x) = a.repos.iter().find(|x| x.eq_ignore_ascii_case(r)) else {
                    return Err(format!("{r} is not one of {name}'s repositories"));
                };
                if !v.contains(x) {
                    v.push(x.clone());
                }
            }
            v.sort();
            Some(serde_json::to_string(&v).unwrap_or_default())
        };
        // read-only excludes the write grants, and --all needs read-only
        // (REQ-GHTOKEN-007)
        if let Some(a) = self.get(name).await? {
            match (grant, on) {
                (Grant::ActionsWrite, true) if a.read_only => {
                    return Err(format!(
                        "{name} is read-only; take read-only back before granting {}",
                        grant.as_str()
                    ))
                }
                (Grant::ReadOnly, true) if a.actions_write => {
                    return Err(format!(
                        "{name} has a write grant; take actions:write back first"
                    ))
                }
                (Grant::ReadOnly, false) if a.all_account.is_some() => {
                    return Err(format!(
                        "{name} reaches every repository of an account; set a list of repositories before taking read-only back"
                    ))
                }
                _ => {}
            }
        }
        // the column comes from a closed enum, never from input
        let sql = match grant {
            Grant::ActionsWrite => {
                "UPDATE agent_github SET actions_write = ?, actions_repos = ?, updated_at = ? WHERE name = ?"
            }
            Grant::ReadOnly => {
                // every arm takes the same four binds; ?2 (the list) is unused here
                "UPDATE agent_github SET read_only = ?1, updated_at = ?3 WHERE name = ?4"
            }
        };
        let r = sqlx::query(sql)
            .bind(on as i64)
            .bind(list)
            .bind(chrono::Utc::now().to_rfc3339())
            .bind(name)
            .execute(&self.pool)
            .await
            .map_err(db)?;
        if r.rows_affected() == 0 {
            return Err(format!(
                "{name} has no repositories assigned; set them first"
            ));
        }
        Ok(())
    }

    /// Is there an agents row with this name (a removed agent mints nothing)?
    pub async fn agent_exists(&self, name: &str) -> Result<bool, String> {
        let row: Option<(i64,)> = sqlx::query_as("SELECT 1 FROM agents WHERE name = ? LIMIT 1")
            .bind(name)
            .fetch_optional(&self.pool)
            .await
            .map_err(db)?;
        Ok(row.is_some())
    }
}

/// The optional body of a token request: it may only narrow.
#[derive(Deserialize, Debug, Default)]
#[serde(deny_unknown_fields)]
pub struct TokenRequest {
    #[serde(default)]
    pub repositories: Option<Vec<String>>,
    #[serde(default)]
    pub permissions: Option<BTreeMap<String, String>>,
}

/// What the route returns. `token` is GitHub's installation token.
#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct Issued {
    pub token: String,
    pub expires_at: String,
    pub repositories: Vec<String>,
    pub permissions: BTreeMap<String, String>,
}

/// Why a request was refused, with the HTTP status to answer.
#[derive(Debug, Clone, PartialEq)]
pub struct Refused {
    pub status: u16,
    pub why: String,
}

fn refuse(status: u16, why: impl Into<String>) -> Refused {
    Refused {
        status,
        why: why.into(),
    }
}

#[derive(Clone)]
struct Live {
    token: String,
    /// When warte minted it (unix milliseconds), against an operator's drop.
    issued_at: i64,
    expires_at: i64,
    expires_text: String,
    repos: Vec<String>,
    permissions: BTreeMap<String, String>,
    /// Its recheck failed: never handed out again, and the next sweep
    /// revokes it, whatever the recheck answered.
    refused: bool,
}

/// The broker: one per warte with `[github_app]`.
pub struct Broker {
    cfg: GithubAppConfig,
    key: ring::rsa::KeyPair,
    http: reqwest::Client,
    store: Store,
    audit: PathBuf,
    live: Mutex<HashMap<String, Vec<Live>>>,
    issued: Mutex<VecDeque<(String, i64)>>,
    /// One re-run at a time, so the per-run cap is counted and kept
    /// together (REQ-GHTOKEN-009).
    pub rerun_lock: tokio::sync::Mutex<()>,
}

/// GitHub's answer to an installation token request (the fields read).
#[derive(Deserialize)]
struct GhToken {
    token: String,
    expires_at: String,
    #[serde(default)]
    permissions: BTreeMap<String, String>,
}

impl Broker {
    /// Check the config and load the key. `dir` holds the audit log.
    pub fn new(cfg: GithubAppConfig, store: Store, dir: &Path) -> Result<Self, String> {
        cfg.check()?;
        let key = load_key(&cfg.key_path)?;
        let http = crate::tls::http()
            .timeout(std::time::Duration::from_secs(20))
            .redirect(reqwest::redirect::Policy::none())
            .user_agent(concat!("warte/", env!("CARGO_PKG_VERSION")))
            .build()
            .map_err(|e| format!("http client: {e}"))?;
        Ok(Self {
            cfg,
            key,
            http,
            store,
            audit: dir.join("github-tokens.jsonl"),
            live: Mutex::new(HashMap::new()),
            issued: Mutex::new(VecDeque::new()),
            rerun_lock: tokio::sync::Mutex::new(()),
        })
    }

    fn log(
        &self,
        agent: &str,
        outcome: &str,
        repos: &[String],
        perms: &BTreeMap<String, String>,
        expires: Option<&str>,
        why: Option<&str>,
    ) {
        let line = serde_json::json!({
            "at": chrono::Utc::now().to_rfc3339(),
            "agent": agent,
            "outcome": outcome,
            "repos": repos,
            "permissions": perms,
            "expires_at": expires,
            "why": why,
        });
        if let Err(e) = crate::jsonl::append_line(&self.audit, &line.to_string()) {
            tracing::warn!("github-tokens audit: {}", e.kind());
        }
    }

    fn refused(&self, agent: &str, r: Refused) -> Refused {
        self.log(agent, "refused", &[], &BTreeMap::new(), None, Some(&r.why));
        r
    }

    /// Exchange for `agent` (already authenticated and bound by the
    /// middleware): REQ-GHTOKEN-001..003.
    pub async fn mint(&self, agent: &str, req: TokenRequest, now: i64) -> Result<Issued, Refused> {
        let fail = |r| Err(self.refused(agent, r));
        match self.store.agent_exists(agent).await {
            Ok(true) => {}
            Ok(false) => return fail(refuse(403, "no agent of this name is registered")),
            Err(e) => {
                tracing::warn!("github-token: {e}");
                return fail(refuse(500, "database error"));
            }
        }
        let assigned = match self.store.get(agent).await {
            Ok(Some(a)) if !a.is_empty() => a,
            Ok(_) => return fail(refuse(
                403,
                "no repositories are assigned to this agent; the operator assigns them on the host",
            )),
            Err(e) => {
                tracing::warn!("github-token: {e}");
                return fail(refuse(500, "database error"));
            }
        };
        let mut repos: Vec<String> = Vec::new();
        // every repository of the account (REQ-GHTOKEN-007): no list unless asked
        let all = assigned
            .all_account
            .clone()
            .filter(|_| req.repositories.is_none());
        for r in req.repositories.unwrap_or_else(|| assigned.repos.clone()) {
            let found = match &assigned.all_account {
                Some(_) if assigned.covers(&r) => Some(r.clone()),
                Some(_) => None,
                None => assigned
                    .repos
                    .iter()
                    .find(|a| a.eq_ignore_ascii_case(&r))
                    .cloned(),
            };
            let Some(a) = found else {
                return fail(refuse(403, format!("{r} is not assigned to this agent")));
            };
            if !repos.iter().any(|x| x.eq_ignore_ascii_case(&a)) {
                repos.push(a);
            }
        }
        if let Some(acct) = &all {
            repos = vec![all_of(acct)];
        } else if repos.is_empty() || repos.len() > MAX_REPOS {
            return fail(refuse(
                400,
                format!("ask for 1 to {MAX_REPOS} repositories"),
            ));
        }
        // one installation per token (REQ-GHTOKEN-006): every repository under
        // the same configured account
        let account = repos[0].split('/').next().unwrap_or("").to_string();
        let Some(installation) = self.cfg.installation_for(&account) else {
            return fail(refuse(
                403,
                format!(
                    "{} is not under an account the App is installed on",
                    repos[0]
                ),
            ));
        };
        for r in &repos {
            let owner = r.split('/').next().unwrap_or("");
            if !owner.eq_ignore_ascii_case(&account) {
                return fail(refuse(
                    403,
                    format!("{r} is under another account; one token reaches one account"),
                ));
            }
        }
        repos.sort();

        let base = if assigned.read_only {
            read_only_permissions()
        } else {
            self.cfg.permissions.clone()
        };
        // actions:write never leaves warte (REQ-GHTOKEN-009, owner
        // 2026-12-03): the grant lets the agent ask warte for a re-run
        // (`warte agent rerun`), and a token in its hands could also start,
        // cancel or delete runs for an hour
        let perms = match req.permissions {
            None => base.clone(),
            Some(want) => {
                for (k, v) in &want {
                    match (base.get(k).and_then(|b| level(b)), level(v)) {
                        (Some(b), Some(w)) if w <= b => {}
                        _ => {
                            return fail(refuse(
                                403,
                                format!("{k}: {v} is above what this agent may have"),
                            ))
                        }
                    }
                }
                if want.is_empty() {
                    return fail(refuse(400, "permissions is empty"));
                }
                want
            }
        };

        // A live token for the same scope with time left is handed out again,
        // unless the operator dropped the agent's tokens since it was minted
        // and only if GitHub still accepts it (REQ-GHTOKEN-012).
        let dropped = assigned.tokens_dropped_at;
        let reuse = self.live.lock().ok().and_then(|l| {
            l.get(agent)?
                .iter()
                .find(|x| {
                    x.repos == repos
                        && x.permissions == perms
                        && x.expires_at - now > REUSE_MIN_LEFT_S
                        && dropped.is_none_or(|d| x.issued_at > d)
                        && !x.refused
                })
                .cloned()
        });
        if let Some(x) = reuse {
            if self.still_accepted(&x.token).await {
                self.log(agent, "reused", &repos, &perms, Some(&x.expires_text), None);
                return Ok(Issued {
                    token: x.token,
                    expires_at: x.expires_text,
                    repositories: repos,
                    permissions: perms,
                });
            }
            // kept, marked: never handed out again, revoked by the next sweep
            if let Ok(mut l) = self.live.lock() {
                if let Some(v) = l.get_mut(agent) {
                    for y in v.iter_mut().filter(|y| y.token == x.token) {
                        y.refused = true;
                    }
                }
            }
            self.log(
                agent,
                "dropped",
                &repos,
                &perms,
                Some(&x.expires_text),
                Some("GitHub did not accept it on recheck; a new one is minted, and the next sweep revokes it"),
            );
        }

        if let Ok(mut q) = self.issued.lock() {
            while q.front().is_some_and(|(_, t)| *t <= now - 3600) {
                q.pop_front();
            }
            let mine = q.iter().filter(|(a, _)| a == agent).count() as u32;
            if mine >= self.cfg.per_agent_per_hour {
                drop(q);
                return fail(refuse(
                    429,
                    "this agent's token limit for the hour is reached",
                ));
            }
            if q.len() as u32 >= self.cfg.global_per_hour {
                drop(q);
                return fail(refuse(429, "the token limit for the hour is reached"));
            }
            q.push_back((agent.to_string(), now));
        }

        let jwt = match app_jwt(&self.key, self.cfg.app_id, now) {
            Ok(j) => j,
            Err(e) => return fail(refuse(500, e)),
        };
        let names: Vec<&str> = repos.iter().filter_map(|r| r.split('/').nth(1)).collect();
        let url = format!(
            "{}/app/installations/{}/access_tokens",
            self.cfg.api_base.trim_end_matches('/'),
            installation
        );
        // an every-repository token names no repositories: GitHub then
        // scopes it to the whole installation
        let body = if all.is_some() {
            serde_json::json!({"permissions": perms})
        } else {
            serde_json::json!({"repositories": names, "permissions": perms})
        };
        let resp = self
            .http
            .post(&url)
            .bearer_auth(&jwt)
            .header("Accept", "application/vnd.github+json")
            .header("X-GitHub-Api-Version", "2022-11-28")
            .json(&body)
            .send()
            .await;
        let resp = match resp {
            Ok(r) => r,
            Err(_) => return fail(refuse(502, "GitHub could not be reached")),
        };
        let status = resp.status();
        if status.as_u16() != 201 {
            return fail(refuse(502, format!("GitHub answered {}", status.as_u16())));
        }
        let got: GhToken = match resp.json().await {
            Ok(g) => g,
            Err(_) => return fail(refuse(502, "GitHub's answer did not parse")),
        };
        // Defence in depth: GitHub must not grant more than was asked.
        let over = got.permissions.iter().find(|(k, v)| {
            let asked = perms.get(*k).and_then(|a| level(a));
            let granted = level(v);
            !(k.as_str() == "metadata" && v.as_str() == "read")
                && !matches!((asked, granted), (Some(a), Some(g)) if g <= a)
        });
        if let Some((k, v)) = over {
            let why = format!("GitHub granted {k}: {v}, more than asked; revoked");
            self.revoke(&got.token).await;
            return fail(refuse(502, why));
        }
        let Ok(exp) = chrono::DateTime::parse_from_rfc3339(&got.expires_at) else {
            self.revoke(&got.token).await;
            return fail(refuse(502, "GitHub's expiry did not parse; revoked"));
        };
        let live = Live {
            token: got.token.clone(),
            issued_at: chrono::Utc::now().timestamp_millis(),
            expires_at: exp.timestamp(),
            expires_text: got.expires_at.clone(),
            repos: repos.clone(),
            permissions: perms.clone(),
            refused: false,
        };
        if let Ok(mut l) = self.live.lock() {
            l.entry(agent.to_string()).or_default().push(live);
        }
        self.log(agent, "issued", &repos, &perms, Some(&got.expires_at), None);
        Ok(Issued {
            token: got.token,
            expires_at: got.expires_at,
            repositories: repos,
            permissions: perms,
        })
    }

    /// Re-run the failed and cancelled jobs of `run` in `repo` for `agent`
    /// (REQ-GHTOKEN-009): the agent has the repository and actions:write on
    /// it, agents re-ran the run fewer than [`MAX_RERUNS_PER_RUN`] times
    /// (`prior`), and GitHub says the run may be re-run ([`rerun_allowed`]).
    /// warte mints an actions:write token for the one repository, uses it for
    /// one GET and one POST, and revokes it; the token is never handed out.
    pub async fn rerun(
        &self,
        agent: &str,
        repo: &str,
        run: u64,
        reason: &str,
        prior: usize,
        now: i64,
    ) -> Result<RerunDone, Refused> {
        let fail = |r| Err(self.refused(agent, r));
        if !valid_repo(repo) || run == 0 {
            return fail(refuse(400, "repo is owner/name and run is a run id"));
        }
        let assigned = match self.store.get(agent).await {
            Ok(Some(a)) => a,
            Ok(None) => return fail(refuse(403, "no repositories are assigned to this agent")),
            Err(e) => {
                tracing::warn!("rerun: {e}");
                return fail(refuse(500, "database error"));
            }
        };
        let repos = vec![repo.to_string()];
        if !assigned.covers(repo) {
            return fail(refuse(403, format!("{repo} is not assigned to this agent")));
        }
        if !(assigned.actions_write && within(&assigned.actions_repos, &repos)) {
            return fail(refuse(
                403,
                format!("this agent may not re-run jobs in {repo}: the operator grants actions:write on it"),
            ));
        }
        if prior >= MAX_RERUNS_PER_RUN {
            return fail(refuse(
                429,
                format!("agents re-ran run {run} {prior} times, the most they may; a further re-run is the owner's"),
            ));
        }
        let Some((owner, name)) = repo.split_once('/') else {
            return fail(refuse(400, "repo is owner/name"));
        };
        let Some(installation) = self.cfg.installation_for(owner) else {
            return fail(refuse(
                403,
                format!("{repo} is not under an account the App is installed on"),
            ));
        };
        let jwt = match app_jwt(&self.key, self.cfg.app_id, now) {
            Ok(j) => j,
            Err(e) => return fail(refuse(500, e)),
        };
        let api = self.cfg.api_base.trim_end_matches('/').to_string();
        let perms: BTreeMap<String, String> = [("actions".to_string(), "write".to_string())].into();
        let resp = self
            .http
            .post(format!(
                "{api}/app/installations/{installation}/access_tokens"
            ))
            .bearer_auth(&jwt)
            .header("Accept", "application/vnd.github+json")
            .header("X-GitHub-Api-Version", "2022-11-28")
            .json(&serde_json::json!({"repositories": [name], "permissions": perms}))
            .send()
            .await;
        let got: GhToken = match resp {
            Ok(r) if r.status().as_u16() == 201 => match r.json().await {
                Ok(g) => g,
                Err(_) => return fail(refuse(502, "GitHub's answer did not parse")),
            },
            Ok(r) => {
                return fail(refuse(
                    502,
                    format!("GitHub answered {}", r.status().as_u16()),
                ))
            }
            Err(_) => return fail(refuse(502, "GitHub could not be reached")),
        };
        if grants_more(&perms, &got.permissions) {
            self.revoke(&got.token).await;
            return fail(refuse(
                502,
                "GitHub granted more than actions:write; revoked",
            ));
        }
        let done = self.rerun_with(&api, &got.token, repo, run).await;
        self.revoke(&got.token).await;
        match done {
            Ok(d) => {
                let why = format!(
                    "run {run}, {} by {}; jobs: {}; reason: {reason}",
                    d.conclusion,
                    d.event,
                    d.jobs.join(", ")
                );
                self.log(agent, "rerun", &repos, &perms, None, Some(&why));
                Ok(d)
            }
            Err(r) => fail(r),
        }
    }

    async fn rerun_with(
        &self,
        api: &str,
        token: &str,
        repo: &str,
        run: u64,
    ) -> Result<RerunDone, Refused> {
        let url = format!("{api}/repos/{repo}/actions/runs/{run}");
        let r = self
            .http
            .get(&url)
            .bearer_auth(token)
            .header("Accept", "application/vnd.github+json")
            .header("X-GitHub-Api-Version", "2022-11-28")
            .send()
            .await
            .map_err(|_| refuse(502, "GitHub could not be reached"))?;
        match r.status().as_u16() {
            200 => {}
            404 => return Err(refuse(404, format!("no run {run} in {repo}"))),
            s => return Err(refuse(502, format!("GitHub answered {s} for the run"))),
        }
        let v: serde_json::Value = r
            .json()
            .await
            .map_err(|_| refuse(502, "GitHub's run did not parse"))?;
        let status = v["status"].as_str().unwrap_or("");
        let conclusion = v["conclusion"].as_str();
        let event = v["event"].as_str().unwrap_or("");
        rerun_allowed(status, conclusion, event).map_err(|e| refuse(409, e))?;
        // the jobs that will start again, for the record (REQ-GHTOKEN-011)
        let r = self
            .http
            .get(format!("{url}/jobs?filter=latest&per_page=100"))
            .bearer_auth(token)
            .header("Accept", "application/vnd.github+json")
            .header("X-GitHub-Api-Version", "2022-11-28")
            .send()
            .await
            .map_err(|_| refuse(502, "GitHub could not be reached"))?;
        if r.status().as_u16() != 200 {
            return Err(refuse(
                502,
                format!("GitHub answered {} for the run's jobs", r.status().as_u16()),
            ));
        }
        let v: serde_json::Value = r
            .json()
            .await
            .map_err(|_| refuse(502, "GitHub's job list did not parse"))?;
        let jobs = failed_jobs(&v);
        let r = self
            .http
            .post(format!("{url}/rerun-failed-jobs"))
            .bearer_auth(token)
            .header("Accept", "application/vnd.github+json")
            .header("X-GitHub-Api-Version", "2022-11-28")
            .send()
            .await
            .map_err(|_| refuse(502, "GitHub could not be reached"))?;
        match r.status().as_u16() {
            201 => Ok(RerunDone {
                conclusion: conclusion.unwrap_or_default().to_string(),
                event: event.to_string(),
                jobs,
            }),
            s => Err(refuse(502, format!("GitHub answered {s} to the re-run"))),
        }
    }

    /// Whether GitHub still accepts a cached token (REQ-GHTOKEN-012):
    /// `GET /rate_limit` does not count against the rate limit. Only a 200
    /// counts; any other answer, or none within 5 s, means mint a new one.
    async fn still_accepted(&self, token: &str) -> bool {
        let url = format!("{}/rate_limit", self.cfg.api_base.trim_end_matches('/'));
        matches!(
            self.http
                .get(&url)
                .bearer_auth(token)
                .header("Accept", "application/vnd.github+json")
                .header("X-GitHub-Api-Version", "2022-11-28")
                .timeout(std::time::Duration::from_secs(5))
                .send()
                .await,
            Ok(r) if r.status().as_u16() == 200
        )
    }

    /// End a token that must not be handed over after all: the agent's own
    /// token was withdrawn while this one was being made (REQ-TOKREVOKE-001).
    pub async fn take_back(&self, agent: &str, t: &Issued) {
        if let Ok(mut l) = self.live.lock() {
            if let Some(v) = l.get_mut(agent) {
                v.retain(|x| x.token != t.token);
            }
        }
        let why = match self.revoke(&t.token).await {
            true => "the agent's token was withdrawn meanwhile".to_string(),
            false => format!(
                "the agent's token was withdrawn meanwhile; GitHub did not confirm, it expires at {}",
                t.expires_at
            ),
        };
        self.log(
            agent,
            "revoked",
            &t.repositories,
            &t.permissions,
            Some(&t.expires_at),
            Some(&why),
        );
    }

    async fn revoke(&self, token: &str) -> bool {
        let url = format!(
            "{}/installation/token",
            self.cfg.api_base.trim_end_matches('/')
        );
        match self
            .http
            .delete(&url)
            .bearer_auth(token)
            .header("Accept", "application/vnd.github+json")
            .header("X-GitHub-Api-Version", "2022-11-28")
            .send()
            .await
        {
            Ok(r) => r.status().as_u16() == 204,
            Err(_) => false,
        }
    }

    /// How many live (unexpired) tokens warte holds, per agent.
    pub fn live_counts(&self, now: i64) -> BTreeMap<String, usize> {
        let Ok(l) = self.live.lock() else {
            return BTreeMap::new();
        };
        l.iter()
            .map(|(a, v)| (a.clone(), v.iter().filter(|x| x.expires_at > now).count()))
            .filter(|(_, n)| *n > 0)
            .collect()
    }

    /// Drop expired tokens; revoke those whose agent is gone or whose scope
    /// the operator narrowed since (REQ-GHTOKEN-003).
    pub async fn sweep(&self, now: i64) {
        let snapshot: Vec<(String, Vec<Live>)> = match self.live.lock() {
            Ok(mut l) => {
                for v in l.values_mut() {
                    v.retain(|x| x.expires_at > now);
                }
                l.retain(|_, v| !v.is_empty());
                l.iter().map(|(a, v)| (a.clone(), v.clone())).collect()
            }
            Err(_) => return,
        };
        for (agent, lives) in snapshot {
            let exists = self.store.agent_exists(&agent).await;
            let assigned = self.store.get(&agent).await;
            let (Ok(exists), Ok(assigned)) = (exists, assigned) else {
                continue; // a database error revokes nothing; next sweep retries
            };
            for x in lives {
                let still = exists
                    && assigned.as_ref().is_some_and(|a| {
                        x.repos.iter().all(|r| match r.strip_suffix("/*") {
                            Some(acct) => a.all_account.as_deref() == Some(acct),
                            None => a.covers(r),
                        }) && (!a.read_only
                            || x.permissions
                                .iter()
                                .all(|(k, v)| v == "read" && (k == "contents" || k == "metadata")))
                            && x.permissions.get("actions").map(String::as_str) != Some("write")
                            && !x.permissions.contains_key("workflows")
                    });
                let dropped = assigned
                    .as_ref()
                    .and_then(|a| a.tokens_dropped_at)
                    .is_some_and(|d| x.issued_at <= d);
                if still && !dropped && !x.refused {
                    continue;
                }
                let why = if !exists {
                    "the agent was removed"
                } else if x.refused {
                    "GitHub did not accept it on recheck"
                } else if still {
                    "the operator dropped the agent's tokens"
                } else {
                    "the operator narrowed the agent's scope"
                };
                let done = self.revoke(&x.token).await;
                if let Ok(mut l) = self.live.lock() {
                    if let Some(v) = l.get_mut(&agent) {
                        v.retain(|y| y.token != x.token);
                    }
                }
                let why = if done {
                    why.to_string()
                } else {
                    format!(
                        "{why}; GitHub did not confirm, it expires at {}",
                        x.expires_text
                    )
                };
                self.log(
                    &agent,
                    "revoked",
                    &x.repos,
                    &x.permissions,
                    Some(&x.expires_text),
                    Some(&why),
                );
            }
        }
    }
}

/// Sweep every minute.
pub fn spawn(b: Arc<Broker>) {
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(std::time::Duration::from_secs(SWEEP_EVERY_S));
        loop {
            tick.tick().await;
            b.sweep(chrono::Utc::now().timestamp()).await;
        }
    });
}

/// The client side (REQ-GHTOKEN-004): ask warte at `base` for a token.
pub async fn fetch(
    base: &str,
    ca_cert: Option<&Path>,
    warte_token: &str,
    repos: &[String],
) -> Result<Issued, String> {
    let agent = token_agent(warte_token).ok_or("the warte token is not a warte1 token")?;
    let mut http = crate::tls::http().timeout(std::time::Duration::from_secs(30));
    if let Some(p) = ca_cert {
        let pem = std::fs::read(p).map_err(|e| format!("{}: {}", p.display(), e.kind()))?;
        let certs = reqwest::Certificate::from_pem_bundle(&pem)
            .map_err(|_| format!("{}: not a PEM certificate", p.display()))?;
        for c in certs {
            http = http.add_root_certificate(c);
        }
    }
    let http = http.build().map_err(|e| format!("http client: {e}"))?;
    let url = format!(
        "{}/api/agents/{}/github-token",
        base.trim_end_matches('/'),
        agent
    );
    let mut body = serde_json::json!({});
    if !repos.is_empty() {
        body["repositories"] = serde_json::json!(repos);
    }
    let resp = http
        .post(&url)
        .bearer_auth(warte_token)
        .json(&body)
        .send()
        .await
        .map_err(|e| format!("warte could not be reached: {e}"))?;
    let status = resp.status();
    if !status.is_success() {
        let why = resp
            .json::<serde_json::Value>()
            .await
            .ok()
            .and_then(|v| v.get("error").and_then(|e| e.as_str()).map(str::to_string))
            .unwrap_or_default();
        return Err(format!("warte answered {}: {why}", status.as_u16()));
    }
    resp.json()
        .await
        .map_err(|_| "warte's answer did not parse".into())
}

/// git's credential-helper protocol, `get` only: answer for https on
/// github.com, stay silent for anything else (git then asks the next helper).
pub fn git_credential_wants(input: &str) -> bool {
    let mut protocol = None;
    let mut host = None;
    for line in input.lines() {
        if line.is_empty() {
            break;
        }
        if let Some((k, v)) = line.split_once('=') {
            match k {
                "protocol" => protocol = Some(v),
                "host" => host = Some(v),
                _ => {}
            }
        }
    }
    protocol == Some("https") && host.is_some_and(|h| h.eq_ignore_ascii_case("github.com"))
}

/// The credential-helper answer for a token.
pub fn git_credential_answer(token: &str) -> String {
    format!("username=x-access-token\npassword={token}\n")
}

/// The token for the client: `--token`, else the first line of `--token-file`.
pub fn read_warte_token(token: Option<String>, file: Option<&Path>) -> Result<String, String> {
    let t = match (token, file) {
        (Some(t), _) => t,
        (None, Some(p)) => std::fs::read_to_string(p)
            .map_err(|e| format!("{}: {}", p.display(), e.kind()))?
            .lines()
            .next()
            .unwrap_or("")
            .to_string(),
        (None, None) => {
            return Err("give --token or --token-file (or WARTE_TOKEN / WARTE_TOKEN_FILE)".into())
        }
    };
    let t = t.trim().to_string();
    if t.is_empty() || !t.is_ascii() || t.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err("the warte token is empty or has whitespace".into());
    }
    Ok(t)
}

/// The command-line halves: the operator's `warte agents repos` and the
/// agent's `warte agent github-token` / `git-credential`.
pub mod cli {
    use super::*;
    use crate::cli::{AgentClientCommands, ReposCommands};

    /// One line per agent: its scope and grants, a limited grant with its
    /// repositories (`actions:write on owner/name`).
    pub fn line(name: &str, a: &Assignment) -> String {
        let on = |g: &str, only: &Option<Vec<String>>| match only {
            Some(l) => format!("{g} on {}", l.join(" ")),
            None => g.to_string(),
        };
        let mut grants: Vec<String> = vec![];
        if a.actions_write {
            grants.push(on("actions:write", &a.actions_repos));
        }
        if a.workflows_withdrawn {
            grants.push("workflows:write withdrawn, not minted".into());
        }
        if a.read_only {
            grants.push("read-only".into());
        }
        let grant = if grants.is_empty() {
            String::new()
        } else {
            format!("  ({})", grants.join(", "))
        };
        let scope = match &a.all_account {
            Some(acct) => format!("every repository of {acct}"),
            None => a.repos.join(" "),
        };
        format!("{name}: {scope}{grant}")
    }

    fn show(name: &str, a: &Assignment) {
        println!("{}", line(name, a));
    }

    /// `warte agents repos …`, on the host, against the database directly.
    pub async fn repos(config_path: Option<&Path>, action: ReposCommands) -> i32 {
        let run = async {
            let config = crate::config::Config::load_at(config_path).map_err(|e| e.to_string())?;
            let accounts: Vec<String> = config
                .github_app
                .as_ref()
                .map(|g| g.all_installations().into_iter().map(|(a, _)| a).collect())
                .unwrap_or_default();
            let db = crate::db::Database::connect(&config.db_path)
                .await
                .map_err(|e| e.to_string())?;
            let store = Store::new(db.pool().clone());
            match action {
                ReposCommands::List => {
                    for (n, a) in store.list().await? {
                        show(&n, &a);
                    }
                }
                ReposCommands::Show { name } => match store.get(&name).await? {
                    Some(a) => show(&name, &a),
                    None => return Err(format!("{name} has no repositories assigned")),
                },
                ReposCommands::Set { name, repos, all } => {
                    if !store.agent_exists(&name).await? {
                        eprintln!("note: no agent named {name} is registered yet");
                    }
                    match all {
                        Some(acct) => {
                            store.set_all(&name, &acct, &accounts).await?;
                            println!("{name}: every repository of {acct} (read-only)");
                        }
                        None => {
                            let v = store.set_repos(&name, &repos, &accounts).await?;
                            println!("{name}: {}", v.join(" "));
                        }
                    }
                }
                ReposCommands::Clear { name } => {
                    if !store.clear(&name).await? {
                        return Err(format!("{name} had no repositories assigned"));
                    }
                    println!("{name}: cleared; live tokens are revoked within a minute");
                }
                ReposCommands::Drop { name } => {
                    if !store
                        .drop_tokens(&name, chrono::Utc::now().timestamp_millis())
                        .await?
                    {
                        return Err(format!("{name} has no repositories assigned"));
                    }
                    println!(
                        "{name}: live tokens dropped; none is handed out again, they are revoked within a minute"
                    );
                }
                ReposCommands::Grant {
                    name, permission, ..
                } if permission == "workflows:write" => {
                    return Err(format!("{name}: {WORKFLOWS_WITHDRAWN}"));
                }
                // clears a grant stored before v1.6.66 from the listing
                ReposCommands::Revoke { name, permission } if permission == "workflows:write" => {
                    if store.clear_withdrawn_workflows(&name).await? {
                        println!("{name}: the withdrawn workflows:write grant is cleared");
                    } else {
                        println!("{name}: holds no workflows:write grant");
                    }
                }
                ReposCommands::Grant {
                    name, permission, ..
                }
                | ReposCommands::Revoke { name, permission }
                    if Grant::parse(&permission).is_none() =>
                {
                    return Err(format!(
                        "{name}: only actions:write and read-only can be granted per agent, not {permission:?}"
                    ));
                }
                ReposCommands::Grant {
                    name,
                    permission,
                    repos,
                } => {
                    let g = Grant::parse(&permission).expect("checked above");
                    store.set_grant_on(&name, g, true, &repos).await?;
                    match store.get(&name).await? {
                        Some(a) => println!("{} (granted)", line(&name, &a)),
                        None => println!("{name}: {} granted", g.as_str()),
                    }
                }
                ReposCommands::Revoke { name, permission } => {
                    let g = Grant::parse(&permission).expect("checked above");
                    store.set_grant(&name, g, false).await?;
                    println!(
                        "{name}: {} taken back; live tokens with it are revoked within a minute",
                        g.as_str()
                    );
                }
            }
            Ok::<(), String>(())
        };
        match run.await {
            Ok(()) => 0,
            Err(e) => {
                eprintln!("warte agents repos: {e}");
                1
            }
        }
    }

    /// `warte agent …`, on the agent's machine. Nothing is written to a file.
    pub async fn client(action: AgentClientCommands) -> i32 {
        let (conn, repos, mode) = match action {
            AgentClientCommands::Inbox {
                conn,
                kinds,
                format,
            } => return crate::routing::client::inbox(conn, kinds, &format).await,
            AgentClientCommands::Action { action } => {
                return crate::owneractions::client::run(*action).await
            }
            AgentClientCommands::WorkflowChange { action } => {
                return match action {
                    crate::cli::WorkflowChangeCommands::Submit {
                        repo,
                        base,
                        bundle,
                        conn,
                    } => crate::wfchange::client::submit(conn, repo, base, bundle).await,
                    crate::cli::WorkflowChangeCommands::Status { conn } => {
                        crate::wfchange::client::status(conn).await
                    }
                };
            }
            AgentClientCommands::Findings { action } => {
                return crate::lanes::client::run(action).await
            }
            AgentClientCommands::Decision { action } => {
                return crate::decisions::recorded::client(action).await
            }
            AgentClientCommands::DayNote {
                action,
                format,
                conn,
            } => {
                use crate::cli::DayNoteCommands as D;
                use crate::daynote::client::{read, send};
                return match action {
                    None => read(conn, &format).await,
                    Some(D::Write {
                        lines,
                        valid_h,
                        conn,
                    }) => {
                        let b = serde_json::json!({"lines": lines, "valid_h": valid_h});
                        send(conn, "day-note", b).await
                    }
                    Some(D::Goal { text, conn }) => {
                        send(conn, "day-note/goal", serde_json::json!({"text": text})).await
                    }
                    Some(D::Ask { conn }) => {
                        send(conn, "day-note/ask", serde_json::json!({})).await
                    }
                };
            }
            AgentClientCommands::NextRelease { release, conn } => {
                return crate::daynote::client::next_release(conn, &release).await
            }
            AgentClientCommands::WeekAnswer {
                closer,
                next,
                stop,
                wrong,
                conn,
            } => {
                let b = serde_json::json!({"closer": closer, "next": next, "stop": stop, "wrong": wrong});
                return crate::daynote::client::send(conn, "week-answer", b).await;
            }
            AgentClientCommands::Answers {
                action:
                    crate::cli::AnswersCommands::Wait {
                        flow,
                        timeout,
                        since,
                        format,
                        conn,
                    },
            } => return crate::decisions::wait::client(conn, flow, timeout, since, &format).await,
            AgentClientCommands::Rerun {
                repo,
                run,
                reason,
                conn,
            } => return crate::rerun::client(conn, repo, run, reason).await,
            AgentClientCommands::Ack {
                id,
                action,
                arg,
                conn,
            } => return crate::routing::client::ack(conn, &id, &action, arg.as_deref()).await,
            AgentClientCommands::GithubToken { conn, repos, json } => {
                (conn, repos, if json { "json" } else { "token" })
            }
            AgentClientCommands::GitCredential { operation, conn } => {
                if operation != "get" {
                    return 0; // store / erase: nothing is kept
                }
                let mut input = String::new();
                use std::io::Read;
                let _ = std::io::stdin().take(64 * 1024).read_to_string(&mut input);
                if !git_credential_wants(&input) {
                    return 0;
                }
                (conn, Vec::new(), "git")
            }
        };
        let mut conn = conn;
        conn.fill(|k| std::env::var(k).ok());
        let base = match conn.base() {
            Ok(b) => b.to_string(),
            Err(e) => {
                eprintln!("warte agent: {e}");
                return 1;
            }
        };
        let token = match read_warte_token(conn.token, conn.token_file.as_deref()) {
            Ok(t) => t,
            Err(e) => {
                eprintln!("warte agent: {e}");
                return 1;
            }
        };
        match fetch(&base, conn.ca_cert.as_deref(), &token, &repos).await {
            Ok(t) => {
                match mode {
                    "json" => println!("{}", serde_json::to_string(&t).unwrap_or_default()),
                    "git" => print!("{}", git_credential_answer(&t.token)),
                    _ => println!("{}", t.token),
                }
                0
            }
            Err(e) => {
                eprintln!("warte agent: {e}");
                1
            }
        }
    }
}

/// The read permissions the queue and outside views ask for (REQ-PRREVIEW-003).
/// `members` only when teams are read, since a user installation has no
/// organisation permissions.
pub fn queue_permissions(members: bool) -> BTreeMap<String, String> {
    let mut p: BTreeMap<String, String> = ["pull_requests", "issues", "checks", "statuses"]
        .iter()
        .map(|k| (k.to_string(), "read".to_string()))
        .collect();
    if members {
        p.insert("members".into(), "read".into());
    }
    p
}

/// Whether GitHub granted more than was asked: any permission not asked for
/// (bar metadata:read, which every token has), or a higher level.
pub fn grants_more(asked: &BTreeMap<String, String>, granted: &BTreeMap<String, String>) -> bool {
    granted.iter().any(|(k, v)| {
        let a = asked.get(k).and_then(|a| level(a));
        !(k == "metadata" && v == "read") && !matches!((a, level(v)), (Some(a), Some(g)) if g <= a)
    })
}

/// A read-only installation token for `account`'s installation, covering its
/// repositories, for the views that search on a person's behalf. It is never
/// handed out, kept only for one scan, and refused if GitHub grants more than
/// read. Errors never carry the token or the key.
pub async fn installation_read_token(
    http: &reqwest::Client,
    cfg: &GithubAppConfig,
    account: &str,
    members: bool,
    now: i64,
) -> Result<String, String> {
    installation_token_with(http, cfg, account, queue_permissions(members), now).await
}

/// The read permissions red-run routing reads with (REQ-ROUTE-004): runs and
/// job logs, check-run annotations, and the PR search. Read only.
pub fn routing_permissions() -> BTreeMap<String, String> {
    ["actions", "checks", "pull_requests"]
        .iter()
        .map(|k| (k.to_string(), "read".to_string()))
        .collect()
}

/// An installation token for `account` limited to `perms`, refused if
/// GitHub grants more. Never handed out; errors never carry the token or the
/// key.
pub async fn installation_token_with(
    http: &reqwest::Client,
    cfg: &GithubAppConfig,
    account: &str,
    perms: BTreeMap<String, String>,
    now: i64,
) -> Result<String, String> {
    let installation = cfg
        .installation_for(account)
        .ok_or_else(|| format!("[github_app] has no installation for {account}"))?;
    let key = load_key(&cfg.key_path)?;
    let jwt = app_jwt(&key, cfg.app_id, now)?;
    let url = format!(
        "{}/app/installations/{installation}/access_tokens",
        cfg.api_base.trim_end_matches('/')
    );
    let resp = http
        .post(&url)
        .bearer_auth(&jwt)
        .header("Accept", "application/vnd.github+json")
        .header("X-GitHub-Api-Version", "2022-11-28")
        .json(&serde_json::json!({ "permissions": perms }))
        .send()
        .await
        .map_err(|_| "GitHub could not be reached for an App token".to_string())?;
    let status = resp.status().as_u16();
    if status != 201 {
        return Err(format!("GitHub answered {status} to the App token request"));
    }
    let got: GhToken = resp
        .json()
        .await
        .map_err(|_| "GitHub's App token answer did not parse".to_string())?;
    if grants_more(&perms, &got.permissions) {
        return Err("GitHub granted the App token more than read; refused".into());
    }
    Ok(got.token)
}
