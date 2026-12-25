//! The command-line side of workflow changes: `warte agent workflow-change`
//! for a session, and `warte push-helper` for the separate helper that pushes
//! approved changes.

use crate::cli::AgentConn;
use crate::routing::client::{http, post, UNREACHABLE};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

/// `warte agent workflow-change submit`: exit 0 when warte accepted it.
pub async fn submit(mut conn: AgentConn, repo: String, base: String, bundle: PathBuf) -> i32 {
    conn.fill(|k| std::env::var(k).ok());
    let bytes = match std::fs::read(&bundle) {
        Ok(b) => b,
        Err(e) => {
            eprintln!(
                "warte agent workflow-change submit: {}: {}",
                bundle.display(),
                e.kind()
            );
            return 1;
        }
    };
    let (Ok(base_url), Ok(token)) = (
        conn.base(),
        crate::ghtoken::read_warte_token(conn.token.clone(), conn.token_file.as_deref()),
    ) else {
        eprintln!("warte agent workflow-change submit: no warte URL or token");
        return 1;
    };
    let Some(agent) = crate::ghtoken::token_agent(&token) else {
        eprintln!("warte agent workflow-change submit: not a warte1 token");
        return 1;
    };
    let Ok(client) = http(&conn) else {
        eprintln!("warte agent workflow-change submit: bad --ca-cert");
        return 1;
    };
    let url = format!(
        "{}/api/agents/{agent}/workflow-changes",
        base_url.trim_end_matches('/')
    );
    let r = match client
        .post(&url)
        .query(&[("repo", repo.as_str()), ("base", base.as_str())])
        .bearer_auth(&token)
        .header("Content-Type", "application/octet-stream")
        .body(bytes)
        .send()
        .await
    {
        Ok(r) => r,
        Err(e) => {
            eprintln!("warte agent workflow-change submit: warte could not be reached: {e}");
            return UNREACHABLE;
        }
    };
    let status = r.status().as_u16();
    let text = r.text().await.unwrap_or_default();
    if status != 201 {
        eprintln!(
            "warte agent workflow-change submit: warte answered {status}: {}",
            text.trim()
        );
        return 1;
    }
    let v: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
    println!(
        "submitted as change {} ({} red of {} flags); the owner approves it at {}",
        v["item"],
        v["red"],
        v["flags"],
        v["page"].as_str().unwrap_or("")
    );
    0
}

/// `warte agent workflow-change status`: the agent's own changes.
pub async fn status(conn: AgentConn) -> i32 {
    match post(conn, "workflow-changes/list", json!({})).await {
        Ok(v) => {
            for i in v["items"].as_array().into_iter().flatten() {
                println!(
                    "{}  {}  {}  {}{}",
                    i["item"],
                    i["repo"].as_str().unwrap_or(""),
                    &i["head"].as_str().unwrap_or("")
                        [..12.min(i["head"].as_str().unwrap_or("").len())],
                    i["state"].as_str().unwrap_or(""),
                    i["reason"]
                        .as_str()
                        .map(|r| format!(": {r}"))
                        .unwrap_or_default()
                );
            }
            0
        }
        Err((code, why)) => {
            eprintln!("warte agent workflow-change status: {why}");
            code
        }
    }
}

/// The helper's settings.
pub struct Helper {
    pub conn: AgentConn,
    /// ssh allowed_signers the commit must verify against.
    pub allowed_signers: PathBuf,
    /// Its own scratch directory; nothing else is written.
    pub scratch: PathBuf,
    /// Its own append-only log (JSON lines, hash-chained).
    pub log: PathBuf,
    pub git_base: String,
    pub api_base: String,
    /// The pause before the next try when warte has no database or cannot be
    /// reached between the claim and its report.
    pub pause: std::time::Duration,
}

/// The pause of `warte push-helper` ([`Helper::pause`]).
pub const PAUSE: std::time::Duration = std::time::Duration::from_secs(10);
const TRIES: u32 = 6;

struct Log {
    prev: String,
    entries: Vec<Value>,
}

impl Log {
    fn new(anchor: &str) -> Self {
        Log {
            prev: anchor.to_string(),
            entries: Vec::new(),
        }
    }
    fn add(&mut self, record: String) {
        let hash = super::store::chain(&self.prev, &record);
        self.entries.push(json!({"record": record, "hash": hash}));
        self.prev = hash;
    }
}

fn append_local(path: &Path, entries: &[Value]) {
    use std::io::Write;
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
    {
        for e in entries {
            let _ = writeln!(f, "{e}");
        }
    }
}

async fn raw_post(h: &Helper, path: &str, body: Value) -> Result<(u16, Vec<u8>), String> {
    let base = h.conn.base()?;
    let token =
        crate::ghtoken::read_warte_token(h.conn.token.clone(), h.conn.token_file.as_deref())?;
    let agent = crate::ghtoken::token_agent(&token).ok_or("not a warte1 token")?;
    let r = http(&h.conn)?
        .post(format!(
            "{}/api/agents/{agent}/{path}",
            base.trim_end_matches('/')
        ))
        .bearer_auth(&token)
        .json(&body)
        .send()
        .await
        .map_err(|_| "warte could not be reached".to_string())?;
    let s = r.status().as_u16();
    Ok((s, r.bytes().await.map(|b| b.to_vec()).unwrap_or_default()))
}

/// [`raw_post`], again after a pause while warte answers 503 or cannot be
/// reached: the claim is taken already, so a passing fault must not end it.
async fn patient_post(h: &Helper, path: &str, body: &Value) -> Result<(u16, Vec<u8>), String> {
    let mut tries = 1;
    loop {
        let r = raw_post(h, path, body.clone()).await;
        if tries >= TRIES || !matches!(r, Ok((503, _)) | Err(_)) {
            return r;
        }
        tries += 1;
        tokio::time::sleep(h.pause).await;
    }
}

/// One pass: claim, check, push, revoke, report. 0 pushed, 3 nothing to do,
/// 1 refused or failed (reported to warte), 2 warte unreachable or without
/// its database: nothing is pushed or refused then.
pub async fn once(h: &Helper) -> i32 {
    let (s, body) = match raw_post(h, "workflow-push/claim", json!({})).await {
        Ok(x) => x,
        Err(e) => {
            eprintln!("push-helper: {e}");
            return UNREACHABLE;
        }
    };
    if s == 204 {
        return 3;
    }
    if s != 200 {
        eprintln!("push-helper: warte answered {s} to the claim");
        return 1;
    }
    let c: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
    let (
        Some(item),
        Some(repo),
        Some(branch),
        Some(sha),
        Some(base),
        Some(digest),
        Some(token),
        Some(anchor),
    ) = (
        c["item"].as_i64(),
        c["repo"].as_str(),
        c["branch"].as_str(),
        c["sha"].as_str(),
        c["base_sha"].as_str(),
        c["bundle_digest"].as_str(),
        c["token"].as_str(),
        c["log_anchor"].as_str(),
    )
    else {
        eprintln!("push-helper: the claim did not parse");
        return 1;
    };
    let mut log = Log::new(anchor);
    log.add(format!("claimed item {item} {repo} {sha}"));
    let bundle = match patient_post(h, "workflow-push/bundle", &json!({"item": item})).await {
        Ok((200, b)) => Ok(b),
        r @ (Ok((503, _)) | Err(_)) => {
            // no refusal: the change stays approved. warte holds the token
            // too and revokes it.
            let why = r.err().unwrap_or("warte can't read its database".into());
            log.add(format!("no bundle for item {item}: {why}; nothing pushed"));
            append_local(&h.log, &log.entries);
            eprintln!("push-helper: change {item}: {why}; nothing was pushed or refused");
            return UNREACHABLE;
        }
        Ok((s, _)) => Err(format!("warte answered {s} to the bundle request")),
    };
    let outcome = match bundle {
        Ok(b) => push_one(h, item, repo, branch, sha, base, digest, token, b).await,
        Err(e) => Err(e),
    };
    match &outcome {
        Ok(()) => log.add(format!("pushed {sha} to {repo} {branch}")),
        Err(e) => log.add(format!("refused item {item}: {e}")),
    }
    let revoked = revoke(h, token).await;
    log.add(format!("token revoked: {revoked}"));
    append_local(&h.log, &log.entries);
    let report = json!({
        "item": item,
        "ok": outcome.is_ok(),
        "pushed_sha": outcome.is_ok().then_some(sha),
        "revoked": revoked,
        "error": outcome.as_ref().err(),
        "log": log.entries,
    });
    match patient_post(h, "workflow-push/report", &report).await {
        Ok((204, _)) => {}
        Ok((s, b)) => eprintln!(
            "push-helper: warte answered {s} to the report: {}",
            String::from_utf8_lossy(&b)
        ),
        Err(e) => eprintln!("push-helper: {e}"),
    }
    match outcome {
        Ok(()) => {
            println!("pushed change {item} ({sha}) to {repo} {branch}");
            0
        }
        Err(e) => {
            eprintln!("push-helper: change {item}: {e}");
            1
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn push_one(
    h: &Helper,
    item: i64,
    repo: &str,
    branch: &str,
    sha: &str,
    base: &str,
    digest: &str,
    token: &str,
    bundle: Vec<u8>,
) -> Result<(), String> {
    let got: String = Sha256::digest(&bundle)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    if got != digest {
        return Err("the bundle is not the one the owner approved".into());
    }
    let dir = h.scratch.join(format!("item-{item}"));
    let remote = format!("{}/{repo}.git", h.git_base.trim_end_matches('/'));
    let (signers, sha, base, branch, token) = (
        h.allowed_signers.clone(),
        sha.to_string(),
        base.to_string(),
        branch.to_string(),
        token.to_string(),
    );
    let r = tokio::task::spawn_blocking(move || {
        let mut sc = super::git::Scratch::new(&dir)?;
        let head = sc.verified_head(super::git::Base::Https(&remote), &base, &bundle, &signers)?;
        if head != sha {
            return Err("the bundle's head is not the approved commit".to_string());
        }
        let pushed = sc.push(&remote, &sha, &branch, &token);
        let _ = std::fs::remove_dir_all(&dir);
        pushed
    })
    .await
    .unwrap_or_else(|_| Err("the push stopped".into()));
    r
}

async fn revoke(h: &Helper, token: &str) -> bool {
    let Ok(c) = crate::tls::http()
        .user_agent("warte-push-helper")
        .timeout(std::time::Duration::from_secs(20))
        .build()
    else {
        return false;
    };
    c.delete(format!(
        "{}/installation/token",
        h.api_base.trim_end_matches('/')
    ))
    .bearer_auth(token)
    .header("Accept", "application/vnd.github+json")
    .send()
    .await
    .map(|r| r.status().as_u16() == 204)
    .unwrap_or(false)
}

/// `warte push-helper`: one pass with --once, else a pass every `every_s`.
pub async fn run(mut h: Helper, once_only: bool, every_s: u64) -> i32 {
    // the PULSEENGINE_WARTE_* names too, as every agent command reads them
    h.conn.fill(|k| std::env::var(k).ok());
    if !h.git_base.starts_with("https://") || !h.api_base.starts_with("https://") {
        eprintln!("push-helper: --git-base and --api-base must be https");
        return 1;
    }
    if let Err(e) = std::fs::create_dir_all(&h.scratch) {
        eprintln!("push-helper: {}: {}", h.scratch.display(), e.kind());
        return 1;
    }
    if once_only {
        return once(&h).await;
    }
    loop {
        let _ = once(&h).await;
        tokio::time::sleep(std::time::Duration::from_secs(every_s.max(30))).await;
    }
}
