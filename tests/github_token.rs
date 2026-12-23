//! Per-agent GitHub tokens (REQ-GHTOKEN-001..004, #189), through warte's real
//! router and auth middleware, against a local mock of GitHub's App API that
//! verifies the App JWT with the public key.

use axum::{
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{delete, get, post},
    Json, Router,
};
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD as B64};
use base64::Engine as _;
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};
use warte::auth::mint_agent_token_with;
use warte::ghtoken::{
    git_credential_answer, git_credential_wants, token_agent, Broker, GithubAppConfig, Grant, Store,
};

const APP_ID: u64 = 4242;
const INST: u64 = 77;
/// A second installation of the same App, on another account (REQ-GHTOKEN-006).
const INST2: u64 = 78;
const PK8: &[u8] = include_bytes!("fixtures/oidc-test-rsa.pk8");

#[derive(Default)]
struct Gh {
    asked: Vec<Value>,
    revoked: Vec<String>,
    minted: u32,
    overgrant: bool,
    /// The installation each mint went to.
    insts: Vec<u64>,
    /// Each re-run asked of GitHub: (run, the bearer it came with).
    reruns: Vec<(u64, String)>,
    /// GitHub's answer to `GET /rate_limit` per token; 200 when not set
    /// (REQ-GHTOKEN-012).
    upstream: std::collections::HashMap<String, u16>,
    /// `/rate_limit` answers nothing within warte's 5 s.
    hang: bool,
    /// GitHub takes 2.5 s to issue a token.
    slow: bool,
    /// The tokens `/rate_limit` was asked about, in order.
    checked: Vec<String>,
}

#[derive(Clone)]
struct Mock {
    gh: Arc<Mutex<Gh>>,
    public: Arc<Vec<u8>>,
}

fn jwt_ok(m: &Mock, headers: &HeaderMap) -> bool {
    let Some(jwt) = headers
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
    else {
        return false;
    };
    let parts: Vec<&str> = jwt.split('.').collect();
    if parts.len() != 3 {
        return false;
    }
    let msg = format!("{}.{}", parts[0], parts[1]);
    let Ok(sig) = B64.decode(parts[2]) else {
        return false;
    };
    let key = ring::signature::UnparsedPublicKey::new(
        &ring::signature::RSA_PKCS1_2048_8192_SHA256,
        m.public.as_slice(),
    );
    if key.verify(msg.as_bytes(), &sig).is_err() {
        return false;
    }
    let claims: Value = serde_json::from_slice(&B64.decode(parts[1]).unwrap()).unwrap();
    claims["iss"] == json!(APP_ID.to_string())
        && claims["exp"].as_i64().unwrap() - claims["iat"].as_i64().unwrap() == 600
}

async fn access_tokens(
    State(m): State<Mock>,
    Path(inst): Path<u64>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    if ![INST, INST2].contains(&inst) || !jwt_ok(&m, &headers) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let slow = m.gh.lock().unwrap().slow;
    if slow {
        tokio::time::sleep(std::time::Duration::from_millis(2500)).await;
    }
    let mut g = m.gh.lock().unwrap();
    g.minted += 1;
    g.insts.push(inst);
    g.asked.push(body.clone());
    let mut perms = body["permissions"].clone();
    if g.overgrant {
        perms["administration"] = json!("write");
    }
    let exp = chrono::Utc::now() + chrono::Duration::hours(1);
    (
        StatusCode::CREATED,
        Json(json!({"token": format!("ghs_planted{}", g.minted),
                    "expires_at": exp.to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
                    "permissions": perms})),
    )
        .into_response()
}

async fn rate_limit(State(m): State<Mock>, headers: HeaderMap) -> Response {
    let t = bearer(&headers);
    let (code, hang) = {
        let mut g = m.gh.lock().unwrap();
        g.checked.push(t.clone());
        (g.upstream.get(&t).copied().unwrap_or(200), g.hang)
    };
    if hang {
        tokio::time::sleep(std::time::Duration::from_secs(8)).await;
    }
    (
        StatusCode::from_u16(code).unwrap(),
        Json(json!({"resources": {}})),
    )
        .into_response()
}

fn bearer(headers: &HeaderMap) -> String {
    headers
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .unwrap_or("")
        .to_string()
}

/// Planted runs: 101 failed, 102
/// cancelled, 103 failed but started by hand, 104 passed, 105 still running.
async fn a_run(Path((_o, _n, run)): Path<(String, String, u64)>, headers: HeaderMap) -> Response {
    if !bearer(&headers).starts_with("ghs_planted") {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let (status, conclusion, event) = match run {
        101 => ("completed", json!("failure"), "push"),
        102 => ("completed", json!("cancelled"), "schedule"),
        103 => ("completed", json!("failure"), "workflow_dispatch"),
        104 => ("completed", json!("success"), "push"),
        105 => ("in_progress", Value::Null, "push"),
        _ => return StatusCode::NOT_FOUND.into_response(),
    };
    Json(json!({"id": run, "status": status, "conclusion": conclusion, "event": event}))
        .into_response()
}

/// The jobs of a planted run: two failed or cancelled, one passed.
async fn run_jobs(
    Path((_o, _n, _run)): Path<(String, String, u64)>,
    headers: HeaderMap,
) -> Response {
    if !bearer(&headers).starts_with("ghs_planted") {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    Json(json!({"total_count": 3, "jobs": [
        {"name": "Build", "conclusion": "success"},
        {"name": "Clippy", "conclusion": "failure"},
        {"name": "Playwright E2E", "conclusion": "cancelled"}
    ]}))
    .into_response()
}

async fn rerun_failed(
    State(m): State<Mock>,
    Path((_o, _n, run)): Path<(String, String, u64)>,
    headers: HeaderMap,
) -> Response {
    m.gh.lock().unwrap().reruns.push((run, bearer(&headers)));
    StatusCode::CREATED.into_response()
}

async fn revoke(State(m): State<Mock>, headers: HeaderMap) -> Response {
    let t = headers
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .unwrap_or("")
        .to_string();
    m.gh.lock().unwrap().revoked.push(t);
    StatusCode::NO_CONTENT.into_response()
}

/// The PKCS#1 RSAPrivateKey inside a PKCS#8 PrivateKeyInfo: the last element,
/// an OCTET STRING, of the outer SEQUENCE.
fn pkcs1_of(pk8: &[u8]) -> Vec<u8> {
    fn header(b: &[u8], i: usize) -> (usize, usize) {
        let l = b[i + 1] as usize;
        if l < 0x80 {
            (i + 2, l)
        } else {
            let n = l & 0x7f;
            let len = b[i + 2..i + 2 + n]
                .iter()
                .fold(0usize, |a, x| (a << 8) | *x as usize);
            (i + 2 + n, len)
        }
    }
    let (mut i, _) = header(pk8, 0); // SEQUENCE
    for _ in 0..2 {
        let (s, l) = header(pk8, i); // INTEGER version, AlgorithmIdentifier
        i = s + l;
    }
    assert_eq!(pk8[i], 0x04, "OCTET STRING");
    let (s, l) = header(pk8, i);
    pk8[s..s + l].to_vec()
}

fn pem(kind: &str, der: &[u8]) -> String {
    let b = STANDARD.encode(der);
    let lines: Vec<&str> = b
        .as_bytes()
        .chunks(64)
        .map(|c| std::str::from_utf8(c).unwrap())
        .collect();
    format!(
        "-----BEGIN {kind}-----\n{}\n-----END {kind}-----\n",
        lines.join("\n")
    )
}

fn write_key(dir: &std::path::Path, name: &str, text: &str, mode: u32) -> std::path::PathBuf {
    let p = dir.join(name);
    std::fs::write(&p, text).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(mode)).unwrap();
    }
    p
}

fn app_config(dir: &std::path::Path, api: &str) -> GithubAppConfig {
    // GitHub hands out PKCS#1 ("BEGIN RSA PRIVATE KEY"); that is the path tested.
    let key = write_key(
        dir,
        "app.pem",
        &pem("RSA PRIVATE KEY", &pkcs1_of(PK8)),
        0o600,
    );
    toml::from_str(&format!(
        "app_id = {APP_ID}\ninstallation_id = {INST}\naccount = \"pulseengine\"\nkey_path = {:?}\napi_base = {api:?}\n",
        key.display().to_string()
    ))
    .unwrap()
}

struct T {
    dir: tempfile::TempDir,
    base: String,
    config: warte::Config,
    gh: Arc<Mutex<Gh>>,
    broker: Arc<Broker>,
    store: Store,
}

async fn start(per_agent: u32) -> T {
    let mock = Mock {
        gh: Arc::new(Mutex::new(Gh::default())),
        public: Arc::new(
            ring::signature::RsaKeyPair::from_pkcs8(PK8)
                .unwrap()
                .public()
                .as_ref()
                .to_vec(),
        ),
    };
    let gh_app = Router::new()
        .route(
            "/app/installations/{inst}/access_tokens",
            post(access_tokens),
        )
        .route("/installation/token", delete(revoke))
        .route("/rate_limit", get(rate_limit))
        .route("/repos/{o}/{n}/actions/runs/{run}", get(a_run))
        .route("/repos/{o}/{n}/actions/runs/{run}/jobs", get(run_jobs))
        .route(
            "/repos/{o}/{n}/actions/runs/{run}/rerun-failed-jobs",
            post(rerun_failed),
        )
        .with_state(mock.clone());
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let api = format!("http://127.0.0.1:{}", l.local_addr().unwrap().port());
    tokio::spawn(async move { axum::serve(l, gh_app).await.unwrap() });

    let dir = tempfile::tempdir().unwrap();
    let mut g = app_config(dir.path(), &api);
    g.per_agent_per_hour = per_agent;
    g.installations.push(warte::ghtoken::Installation {
        account: "example-user".into(),
        installation_id: INST2,
    });
    let config = warte::Config {
        db_path: dir.path().join("state.db"),
        ca_cert_path: dir.path().join("ca.pem"),
        ca_key_path: dir.path().join("ca-key.pem"),
        github_app: Some(g),
        ..Default::default()
    };
    let db = warte::db::Database::connect(&config.db_path).await.unwrap();
    for id in ["a1", "b2"] {
        sqlx::query(
            "INSERT OR IGNORE INTO agents (id, name, identity_type, public_key, access_rights, \
             health_status, instance_id, created_at, updated_at) \
             VALUES (?, ?, 'token', x'6b', '[]', 'unknown', 'test', 'now', 'now')",
        )
        .bind(format!("row-{id}"))
        .bind(id)
        .execute(db.pool())
        .await
        .unwrap();
    }
    let store = Store::new(db.pool().clone());
    let state = warte::server::build_state(config.clone(), db).unwrap();
    let broker = state.github_tokens.clone().expect("broker built");
    let app = warte::server::build_router(state);
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", l.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    T {
        dir,
        base,
        config,
        gh: mock.gh,
        broker,
        store,
    }
}

fn tok(t: &T, agent: &str, rights: &[&str]) -> String {
    let extra: Vec<String> = rights.iter().map(|s| s.to_string()).collect();
    mint_agent_token_with(&t.config, agent, 1, &extra).unwrap()
}

async fn ask(t: &T, path_agent: &str, bearer: Option<&str>, body: Value) -> (u16, Value) {
    let mut r = warte::tls::client()
        .post(format!("{}/api/agents/{path_agent}/github-token", t.base))
        .json(&body);
    if let Some(b) = bearer {
        r = r.bearer_auth(b);
    }
    let r = r.send().await.unwrap();
    let s = r.status().as_u16();
    if s == 200 {
        assert_eq!(r.headers()["cache-control"], "no-store");
    }
    (s, r.json().await.unwrap_or(Value::Null))
}

async fn assign(t: &T, agent: &str, repos: &[&str]) {
    let v: Vec<String> = repos.iter().map(|s| s.to_string()).collect();
    t.store
        .set_repos(agent, &v, &["pulseengine".to_string()])
        .await
        .unwrap();
}

// rivet: verifies REQ-GHTOKEN-001
// rivet: verifies REQ-GHTOKEN-002
#[tokio::test]
async fn a_token_reaches_only_the_operator_assigned_repos_and_requests_only_narrow() {
    let t = start(12).await;
    let a1 = tok(&t, "a1", &["github:token"]);
    // planted: nothing assigned yet
    let (s, v) = ask(&t, "a1", Some(&a1), json!({})).await;
    assert_eq!(s, 403, "{v}");
    assert!(v["error"].as_str().unwrap().contains("operator"));

    assign(&t, "a1", &["pulseengine/warte", "pulseengine/rivet"]).await;
    let (s, v) = ask(&t, "a1", Some(&a1), json!({})).await;
    assert_eq!(s, 200, "{v}");
    assert_eq!(v["token"], "ghs_planted1");
    assert_eq!(
        v["repositories"],
        json!(["pulseengine/rivet", "pulseengine/warte"])
    );
    {
        let g = t.gh.lock().unwrap();
        assert_eq!(g.asked[0]["repositories"], json!(["rivet", "warte"]));
        assert_eq!(
            g.asked[0]["permissions"],
            json!({"actions":"read","contents":"write","issues":"write","metadata":"read","pull_requests":"write"})
        );
    }
    // planted: a repository that is not assigned, a permission above the set
    let (s, _) = ask(
        &t,
        "a1",
        Some(&a1),
        json!({"repositories":["pulseengine/sigil"]}),
    )
    .await;
    assert_eq!(s, 403);
    let (s, _) = ask(
        &t,
        "a1",
        Some(&a1),
        json!({"permissions":{"actions":"write"}}),
    )
    .await;
    assert_eq!(s, 403);
    let (s, _) = ask(
        &t,
        "a1",
        Some(&a1),
        json!({"permissions":{"administration":"read"}}),
    )
    .await;
    assert_eq!(s, 403);
    let (s, _) = ask(&t, "a1", Some(&a1), json!({"surprise":1})).await;
    assert_eq!(s, 400, "unknown fields are refused");
    // narrowing works
    let (s, v) = ask(
        &t,
        "a1",
        Some(&a1),
        json!({"repositories":["pulseengine/warte"],"permissions":{"contents":"read"}}),
    )
    .await;
    assert_eq!(s, 200, "{v}");
    assert_eq!(v["permissions"], json!({"contents":"read"}));
    assert_eq!(
        t.gh.lock().unwrap().asked[1]["repositories"],
        json!(["warte"])
    );
    // planted: the operator store refuses a repository outside the account
    let bad = vec!["someone-else/repo".to_string()];
    assert!(t
        .store
        .set_repos("a1", &bad, &["pulseengine".to_string()])
        .await
        .is_err());
}

// rivet: verifies REQ-GHTOKEN-001
#[tokio::test]
async fn no_token_mints_for_another_agent_not_even_with_agents_any() {
    let t = start(12).await;
    assign(&t, "b2", &["pulseengine/warte"]).await;
    let any = tok(&t, "a1", &["github:token", "agents:any"]);
    let plain = tok(&t, "b2", &[]);
    let (s, _) = ask(&t, "b2", Some(&any), json!({})).await;
    assert_eq!(s, 403, "agents:any never lifts the github-token binding");
    let (s, _) = ask(&t, "b2", Some(&plain), json!({})).await;
    assert_eq!(s, 403, "the right is not a default");
    let (s, _) = ask(&t, "b2", None, json!({})).await;
    assert_eq!(s, 401);
    assert_eq!(t.gh.lock().unwrap().minted, 0, "GitHub was never asked");
    // a token for a name with no agents row (removed) mints nothing
    let ghost = tok(&t, "ghost", &["github:token"]);
    assign(&t, "ghost", &["pulseengine/warte"]).await;
    let (s, _) = ask(&t, "ghost", Some(&ghost), json!({})).await;
    assert_eq!(s, 403);
}

// rivet: verifies REQ-GHTOKEN-003
#[tokio::test]
async fn a_live_token_is_reused_and_the_hourly_limit_holds() {
    let t = start(2).await;
    assign(&t, "a1", &["pulseengine/warte"]).await;
    let a1 = tok(&t, "a1", &["github:token"]);
    let (_, first) = ask(&t, "a1", Some(&a1), json!({})).await;
    let (_, again) = ask(&t, "a1", Some(&a1), json!({})).await;
    assert_eq!(
        first["token"], again["token"],
        "same scope, time left: reused"
    );
    assert_eq!(t.gh.lock().unwrap().minted, 1);
    let (s, _) = ask(
        &t,
        "a1",
        Some(&a1),
        json!({"permissions":{"contents":"read"}}),
    )
    .await;
    assert_eq!(s, 200);
    let (s, v) = ask(
        &t,
        "a1",
        Some(&a1),
        json!({"permissions":{"issues":"read"}}),
    )
    .await;
    assert_eq!(s, 429, "{v}");
    assert_eq!(t.gh.lock().unwrap().minted, 2);
}

// rivet: verifies REQ-GHTOKEN-003
#[tokio::test]
async fn nothing_is_at_rest_and_the_audit_never_holds_the_token() {
    let t = start(12).await;
    assign(&t, "a1", &["pulseengine/warte"]).await;
    let a1 = tok(&t, "a1", &["github:token"]);
    let (s, _) = ask(&t, "a1", Some(&a1), json!({})).await;
    assert_eq!(s, 200);
    let (s, _) = ask(
        &t,
        "a1",
        Some(&a1),
        json!({"repositories":["pulseengine/nope"]}),
    )
    .await;
    assert_eq!(s, 403);
    let audit = std::fs::read_to_string(t.dir.path().join("github-tokens.jsonl")).unwrap();
    let outcomes: Vec<String> = audit
        .lines()
        .map(|l| {
            serde_json::from_str::<Value>(l).unwrap()["outcome"]
                .as_str()
                .unwrap()
                .to_string()
        })
        .collect();
    assert_eq!(outcomes, ["issued", "refused"]);
    // every file warte wrote, the database included, is searched for the token
    for e in std::fs::read_dir(t.dir.path()).unwrap() {
        let p = e.unwrap().path();
        let bytes = std::fs::read(&p).unwrap();
        assert!(
            !bytes.windows(11).any(|w| w == b"ghs_planted"),
            "{} holds the token",
            p.display()
        );
    }
}

/// One mint, then the same scope again: the token warte hands out second.
async fn again(t: &T, a1: &str) -> (String, String) {
    let (_, first) = ask(t, "a1", Some(a1), json!({})).await;
    let first = first["token"].as_str().unwrap().to_string();
    let (s, second) = ask(t, "a1", Some(a1), json!({})).await;
    assert_eq!(s, 200, "{second}");
    (first, second["token"].as_str().unwrap().to_string())
}

// rivet: verifies REQ-GHTOKEN-012
#[tokio::test]
async fn a_token_github_no_longer_accepts_is_never_handed_out_again() {
    // (a) GitHub answers 401 for the cached token
    let t = start(12).await;
    assign(&t, "a1", &["pulseengine/warte"]).await;
    let a1 = tok(&t, "a1", &["github:token"]);
    let (_, first) = ask(&t, "a1", Some(&a1), json!({})).await;
    let old = first["token"].as_str().unwrap().to_string();
    t.gh.lock().unwrap().upstream.insert(old.clone(), 401);
    for _ in 0..3 {
        let (s, v) = ask(&t, "a1", Some(&a1), json!({})).await;
        assert_eq!(s, 200, "{v}");
        assert_ne!(
            v["token"],
            json!(old),
            "a token GitHub refuses is never served"
        );
    }
    assert_eq!(t.gh.lock().unwrap().minted, 2, "one new token, then reused");
    assert_eq!(
        t.gh.lock().unwrap().checked.first().unwrap(),
        &old,
        "warte asked GitHub before reusing"
    );
    let audit = std::fs::read_to_string(t.dir.path().join("github-tokens.jsonl")).unwrap();
    assert!(
        audit.contains("GitHub did not accept it on recheck"),
        "{audit}"
    );
    assert!(!audit.contains(&old), "the audit never holds a token");
    // kept for revocation: the next sweep revokes it, and only it
    t.broker.sweep(chrono::Utc::now().timestamp()).await;
    assert_eq!(t.gh.lock().unwrap().revoked, std::slice::from_ref(&old));
    t.broker.sweep(chrono::Utc::now().timestamp()).await;
    assert_eq!(t.gh.lock().unwrap().revoked.len(), 1, "revoked once");

    // (d) a 403, as for a suspended installation, is no better
    let t = start(12).await;
    assign(&t, "a1", &["pulseengine/warte"]).await;
    let a1 = tok(&t, "a1", &["github:token"]);
    let (_, first) = ask(&t, "a1", Some(&a1), json!({})).await;
    let old = first["token"].as_str().unwrap().to_string();
    t.gh.lock().unwrap().upstream.insert(old.clone(), 403);
    let (s, v) = ask(&t, "a1", Some(&a1), json!({})).await;
    assert_eq!(s, 200, "{v}");
    assert_ne!(v["token"], json!(old), "403: mint new");

    // control: a token GitHub accepts is reused, after one check
    let t = start(12).await;
    assign(&t, "a1", &["pulseengine/warte"]).await;
    let a1 = tok(&t, "a1", &["github:token"]);
    let (first, second) = again(&t, &a1).await;
    assert_eq!(first, second, "200: reused");
    assert_eq!(t.gh.lock().unwrap().checked, [first]);
}

// rivet: verifies REQ-GHTOKEN-012
#[tokio::test]
async fn no_answer_from_github_mints_a_new_token_rather_than_reuse() {
    // (c) /rate_limit answers nothing within 5 s
    let t = start(12).await;
    assign(&t, "a1", &["pulseengine/warte"]).await;
    let a1 = tok(&t, "a1", &["github:token"]);
    let (_, first) = ask(&t, "a1", Some(&a1), json!({})).await;
    t.gh.lock().unwrap().hang = true;
    let (s, v) = ask(&t, "a1", Some(&a1), json!({})).await;
    assert_eq!(s, 200, "{v}");
    assert_ne!(v["token"], first["token"], "no answer: mint new");
    assert_eq!(t.gh.lock().unwrap().minted, 2);
    // no answer: the next sweep revokes it too
    t.gh.lock().unwrap().hang = false;
    t.broker.sweep(chrono::Utc::now().timestamp()).await;
    assert_eq!(
        t.gh.lock().unwrap().revoked,
        [first["token"].as_str().unwrap()]
    );
    let (_, again) = ask(&t, "a1", Some(&a1), json!({})).await;
    assert_eq!(again["token"], v["token"], "the new one is kept and reused");
}

// rivet: verifies REQ-GHTOKEN-012
#[tokio::test]
async fn the_operator_drops_an_agents_tokens_and_none_comes_back() {
    // (b) drop: the old token is in no later answer, and GitHub saw the revoke
    let t = start(12).await;
    assign(&t, "a1", &["pulseengine/warte"]).await;
    assign(&t, "b2", &["pulseengine/warte"]).await;
    let a1 = tok(&t, "a1", &["github:token"]);
    let b2 = tok(&t, "b2", &["github:token"]);
    let (_, first) = ask(&t, "a1", Some(&a1), json!({})).await;
    let old = first["token"].as_str().unwrap().to_string();
    let (_, other) = ask(&t, "b2", Some(&b2), json!({})).await;
    let now = chrono::Utc::now().timestamp();
    tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    let at = chrono::Utc::now().timestamp_millis();
    assert!(t.store.drop_tokens("a1", at).await.unwrap());
    assert!(
        !t.store.drop_tokens("nobody", at).await.unwrap(),
        "an agent without repositories has nothing to drop"
    );
    tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    for _ in 0..3 {
        let (s, v) = ask(&t, "a1", Some(&a1), json!({})).await;
        assert_eq!(s, 200, "{v}");
        assert_ne!(v["token"], json!(old), "a dropped token is never served");
    }
    t.broker.sweep(now + 1).await;
    let revoked = t.gh.lock().unwrap().revoked.clone();
    assert_eq!(revoked, [old], "only the dropped token is revoked");
    // the other agent keeps its token
    let (_, still) = ask(&t, "b2", Some(&b2), json!({})).await;
    assert_eq!(still["token"], other["token"]);
    // the new token minted after the drop survives the next sweep
    t.broker.sweep(now + 2).await;
    assert_eq!(t.gh.lock().unwrap().revoked.len(), 1);
    let audit = std::fs::read_to_string(t.dir.path().join("github-tokens.jsonl")).unwrap();
    assert!(
        audit.contains("the operator dropped the agent's tokens"),
        "{audit}"
    );
}

// rivet: verifies REQ-GHTOKEN-003
#[tokio::test]
async fn a_removed_or_narrowed_agent_has_its_live_tokens_revoked() {
    let t = start(12).await;
    assign(&t, "a1", &["pulseengine/warte", "pulseengine/rivet"]).await;
    let a1 = tok(&t, "a1", &["github:token"]);
    let (_, v) = ask(&t, "a1", Some(&a1), json!({})).await;
    let now = chrono::Utc::now().timestamp();
    t.broker.sweep(now).await;
    assert!(
        t.gh.lock().unwrap().revoked.is_empty(),
        "nothing changed, nothing revoked"
    );
    // planted: the operator narrows the scope
    assign(&t, "a1", &["pulseengine/warte"]).await;
    t.broker.sweep(now).await;
    assert_eq!(t.gh.lock().unwrap().revoked, [v["token"].as_str().unwrap()]);
    assert!(t.broker.live_counts(now).is_empty());
    // planted: the agents row disappears
    let (_, w) = ask(&t, "a1", Some(&a1), json!({})).await;
    sqlx::query("DELETE FROM agents WHERE name = 'a1'")
        .execute(
            &sqlx::SqlitePool::connect(&format!("sqlite:{}", t.config.db_path.display()))
                .await
                .unwrap(),
        )
        .await
        .unwrap();
    t.broker.sweep(now).await;
    assert_eq!(
        t.gh.lock().unwrap().revoked.last().unwrap(),
        w["token"].as_str().unwrap()
    );
    let audit = std::fs::read_to_string(t.dir.path().join("github-tokens.jsonl")).unwrap();
    assert_eq!(audit.matches("\"revoked\"").count(), 2);
}

// rivet: verifies REQ-GHTOKEN-009
#[tokio::test]
async fn actions_write_never_joins_a_token_even_with_the_grant() {
    let t = start(12).await;
    assign(&t, "a1", &["pulseengine/warte"]).await;
    let a1 = tok(&t, "a1", &["github:token"]);
    let want = json!({"permissions":{"actions":"write"}});
    let (s, _) = ask(&t, "a1", Some(&a1), want.clone()).await;
    assert_eq!(s, 403);
    // the grant lets the agent ask warte for a re-run, never put it in a token
    t.store.set_actions_write("a1", true).await.unwrap();
    let (s, v) = ask(&t, "a1", Some(&a1), want).await;
    assert_eq!(s, 403, "{v}");
    let (s, v) = ask(&t, "a1", Some(&a1), json!({})).await;
    assert_eq!(s, 200, "{v}");
    assert_eq!(v["permissions"]["actions"], "read", "{v}");
    // the configured set can never carry it
    let mut g = app_config(t.dir.path(), "https://api.github.com");
    g.permissions.insert("actions".into(), "write".into());
    assert!(g.check().unwrap_err().contains("per agent"));
}

// rivet: verifies REQ-GHTOKEN-005
#[tokio::test]
async fn workflows_write_is_never_granted_nor_minted_from_a_stored_grant() {
    let t = start(12).await;
    assign(&t, "a1", &["pulseengine/warte"]).await;
    let a1 = tok(&t, "a1", &["github:token"]);
    let want = json!({"permissions":{"workflows":"write","contents":"write"}});
    // a grant stored before v1.6.66, planted in the column directly
    let db = warte::db::Database::connect(&t.config.db_path)
        .await
        .unwrap();
    sqlx::query("UPDATE agent_github SET workflows_write = 1 WHERE name = 'a1'")
        .execute(db.pool())
        .await
        .unwrap();
    let shown = t.store.get("a1").await.unwrap().unwrap();
    assert!(shown.workflows_withdrawn);
    assert_eq!(
        warte::ghtoken::cli::line("a1", &shown),
        "a1: pulseengine/warte  (workflows:write withdrawn, not minted)"
    );
    // asking for it is refused, and the default set leaves it out
    let (s, _) = ask(&t, "a1", Some(&a1), want).await;
    assert_eq!(s, 403);
    let (s, v) = ask(&t, "a1", Some(&a1), json!({})).await;
    assert_eq!(s, 200, "{v}");
    assert!(v["permissions"].get("workflows").is_none(), "{v}");
    // nor does a token over that one repository carry it
    let (s, v) = ask(
        &t,
        "a1",
        Some(&a1),
        json!({"repositories": ["pulseengine/warte"]}),
    )
    .await;
    assert_eq!(s, 200, "{v}");
    assert!(v["permissions"].get("workflows").is_none(), "{v}");
    // the stored grant can be cleared, and read-only is not blocked by it
    assert!(t.store.clear_withdrawn_workflows("a1").await.unwrap());
    assert!(!t.store.clear_withdrawn_workflows("a1").await.unwrap());
    assert!(
        !t.store
            .get("a1")
            .await
            .unwrap()
            .unwrap()
            .workflows_withdrawn
    );
    sqlx::query("UPDATE agent_github SET workflows_write = 1 WHERE name = 'a1'")
        .execute(db.pool())
        .await
        .unwrap();
    t.store
        .set_grant("a1", Grant::ReadOnly, true)
        .await
        .unwrap();
    // the configured set can never carry it, at any level
    for level in ["read", "write"] {
        let mut g = app_config(t.dir.path(), "https://api.github.com");
        g.permissions.insert("workflows".into(), level.into());
        assert!(g.check().unwrap_err().contains("never granted"), "{level}");
    }
    // only actions:write and read-only can be granted
    assert_eq!(Grant::parse("actions:write"), Some(Grant::ActionsWrite));
    assert_eq!(Grant::parse("read-only"), Some(Grant::ReadOnly));
    for bad in [
        "workflows:write",
        "administration:write",
        "workflows:read",
        "workflows",
        "secrets:write",
    ] {
        assert_eq!(Grant::parse(bad), None, "{bad}");
    }
    assert!(warte::ghtoken::WORKFLOWS_WITHDRAWN.contains("withdrawn"));
}

// rivet: verifies REQ-GHTOKEN-003
#[tokio::test]
async fn github_granting_more_than_asked_is_revoked_and_refused() {
    let t = start(12).await;
    assign(&t, "a1", &["pulseengine/warte"]).await;
    t.gh.lock().unwrap().overgrant = true;
    let a1 = tok(&t, "a1", &["github:token"]);
    let (s, v) = ask(&t, "a1", Some(&a1), json!({})).await;
    assert_eq!(s, 502, "{v}");
    assert_eq!(t.gh.lock().unwrap().revoked, ["ghs_planted1"]);
}

// rivet: verifies REQ-GHTOKEN-001
#[tokio::test]
async fn the_config_and_key_are_refused_when_unsafe() {
    let dir = tempfile::tempdir().unwrap();
    let pool = sqlx::SqlitePool::connect("sqlite::memory:").await.unwrap();
    let store = || Store::new(pool.clone());
    let ok = app_config(dir.path(), "https://api.github.com");
    assert!(ok.check().is_ok());
    // planted: plain http off loopback, an unknown permission, silly limits
    let mut bad = ok.clone();
    bad.api_base = "http://example.org".into();
    assert!(bad.check().is_err());
    let mut bad = ok.clone();
    bad.permissions
        .insert("administration".into(), "read".into());
    assert!(bad.check().is_err());
    let mut bad = ok.clone();
    bad.per_agent_per_hour = 0;
    assert!(bad.check().is_err());
    // planted: a key other users can read; a key file that is not a key
    let mut bad = ok.clone();
    bad.key_path = write_key(
        dir.path(),
        "open.pem",
        &pem("RSA PRIVATE KEY", &pkcs1_of(PK8)),
        0o644,
    );
    let e = Broker::new(bad, store(), dir.path()).err().unwrap();
    assert!(e.contains("readable by other users"), "{e}");
    let mut bad = ok.clone();
    bad.key_path = write_key(dir.path(), "junk.pem", "SECRET-LOOKING-JUNK", 0o600);
    let e = Broker::new(bad, store(), dir.path()).err().unwrap();
    assert!(
        !e.contains("SECRET-LOOKING-JUNK"),
        "never quotes the file: {e}"
    );
    // PKCS#8 is accepted too
    let mut p8 = ok.clone();
    p8.key_path = write_key(dir.path(), "p8.pem", &pem("PRIVATE KEY", PK8), 0o600);
    assert!(Broker::new(p8, store(), dir.path()).is_ok());
    // without [github_app] the route answers 404
    let cfg = warte::Config {
        db_path: dir.path().join("plain.db"),
        ca_cert_path: dir.path().join("ca.pem"),
        ca_key_path: dir.path().join("ca-key.pem"),
        ..Default::default()
    };
    let db = warte::db::Database::connect(&cfg.db_path).await.unwrap();
    let token = mint_agent_token_with(&cfg, "a1", 1, &["github:token".into()]).unwrap();
    let app = warte::server::build_router(warte::server::build_state(cfg, db).unwrap());
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", l.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    let s = warte::tls::client()
        .post(format!("{base}/api/agents/a1/github-token"))
        .bearer_auth(token)
        .send()
        .await
        .unwrap()
        .status();
    assert_eq!(s, 404);
}

// rivet: verifies REQ-GHTOKEN-004
#[tokio::test]
async fn the_client_and_git_helper_get_a_token_without_a_file() {
    let t = start(12).await;
    assign(&t, "a1", &["pulseengine/warte"]).await;
    let a1 = tok(&t, "a1", &["github:token"]);
    assert_eq!(token_agent(&a1).as_deref(), Some("a1"));
    assert_eq!(token_agent("ghp_notwarte"), None);
    let got = warte::ghtoken::fetch(&t.base, None, &a1, &[])
        .await
        .unwrap();
    assert_eq!(got.token, "ghs_planted1");
    let err = warte::ghtoken::fetch(&t.base, None, &a1, &["pulseengine/sigil".into()])
        .await
        .unwrap_err();
    assert!(err.contains("403") && err.contains("not assigned"), "{err}");
    // git's credential protocol: https on github.com only
    assert!(git_credential_wants(
        "protocol=https\nhost=github.com\npath=pulseengine/warte.git\n\n"
    ));
    assert!(!git_credential_wants("protocol=https\nhost=gitlab.com\n\n"));
    assert!(!git_credential_wants("protocol=http\nhost=github.com\n\n"));
    assert_eq!(
        git_credential_answer("ghs_x"),
        "username=x-access-token\npassword=ghs_x\n"
    );
    let before: Vec<_> = std::fs::read_dir(t.dir.path())
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    let _ = warte::ghtoken::fetch(&t.base, None, &a1, &[])
        .await
        .unwrap();
    let after: Vec<_> = std::fs::read_dir(t.dir.path())
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert_eq!(before, after, "the client wrote no file");
}

// rivet: verifies REQ-GHTOKEN-006
#[tokio::test]
async fn each_account_mints_from_its_own_installation_and_no_token_spans_two() {
    let t = start(10).await;
    let accounts: Vec<String> = t
        .config
        .github_app
        .as_ref()
        .unwrap()
        .all_installations()
        .into_iter()
        .map(|(a, _)| a)
        .collect();
    assert_eq!(accounts, ["pulseengine", "example-user"]);
    let set = |agent: &'static str, repos: &[&str]| {
        let v: Vec<String> = repos.iter().map(|s| s.to_string()).collect();
        let (store, accounts) = (t.store.clone(), accounts.clone());
        async move { store.set_repos(agent, &v, &accounts).await }
    };
    set("a1", &["pulseengine/warte"]).await.unwrap();
    set("b2", &["Example-User/reader"]).await.unwrap();
    // planted: one agent's repositories under two accounts, or under none
    assert!(set("a1", &["pulseengine/warte", "example-user/reader"])
        .await
        .unwrap_err()
        .contains("different accounts"));
    assert!(set("a1", &["someone-else/repo"]).await.is_err());

    let (s, _) = ask(&t, "a1", Some(&tok(&t, "a1", &["github:token"])), json!({})).await;
    assert_eq!(s, 200);
    let (s, _) = ask(&t, "b2", Some(&tok(&t, "b2", &["github:token"])), json!({})).await;
    assert_eq!(s, 200);
    let g = t.gh.lock().unwrap();
    assert_eq!(g.insts, [INST, INST2], "each account's own installation");
    assert_eq!(g.asked[1]["repositories"], json!(["reader"]));
}

// rivet: verifies REQ-GHTOKEN-006
#[test]
fn the_installation_list_is_checked() {
    let parse = |extra: &str| -> Result<(), String> {
        let g: GithubAppConfig = toml::from_str(&format!("app_id = 1\nkey_path = \"/k\"\n{extra}"))
            .map_err(|e| e.to_string())?;
        g.check()
    };
    let one = "[[installation]]\naccount = \"a\"\ninstallation_id = 1\n";
    parse("account = \"a\"\ninstallation_id = 1\n").unwrap();
    parse(one).unwrap();
    parse("account = \"a\"\ninstallation_id = 1\n[[installation]]\naccount = \"b\"\ninstallation_id = 2\n")
    .unwrap();
    // planted: none, half a pair, the same account twice (any case), the same id twice
    assert!(parse("").unwrap_err().contains("names no installation"));
    assert!(parse("account = \"a\"\n")
        .unwrap_err()
        .contains("go together"));
    assert!(
        parse(&format!("account = \"A\"\ninstallation_id = 9\n{one}"))
            .unwrap_err()
            .contains("listed twice")
    );
    assert!(parse(&format!(
        "{one}[[installation]]\naccount = \"b\"\ninstallation_id = 1\n"
    ))
    .unwrap_err()
    .contains("listed twice"));
    assert!(
        parse("[[installation]]\naccount = \"a/b\"\ninstallation_id = 3\n")
            .unwrap_err()
            .contains("not a GitHub account name")
    );
}

// rivet: verifies REQ-GHTOKEN-007
#[tokio::test]
async fn read_only_tokens_carry_contents_read_and_exclude_the_write_grants() {
    let t = start(12).await;
    assign(&t, "a1", &["pulseengine/warte"]).await;
    let a1 = tok(&t, "a1", &["github:token"]);
    // a token minted before the grant carries the configured write set
    let (s, before) = ask(&t, "a1", Some(&a1), json!({})).await;
    assert_eq!(s, 200, "{before}");
    t.store
        .set_grant("a1", Grant::ReadOnly, true)
        .await
        .unwrap();
    // the narrowed agent's old token is revoked by the next sweep
    t.broker.sweep(chrono::Utc::now().timestamp()).await;
    assert_eq!(
        t.gh.lock().unwrap().revoked,
        [before["token"].as_str().unwrap()]
    );
    let (s, v) = ask(&t, "a1", Some(&a1), json!({})).await;
    assert_eq!(s, 200, "{v}");
    assert_eq!(
        v["permissions"],
        json!({"contents":"read","metadata":"read"})
    );
    assert_eq!(
        t.gh.lock().unwrap().asked.last().unwrap()["permissions"],
        json!({"contents":"read","metadata":"read"})
    );
    // asking for more than read is refused
    let (s, _) = ask(
        &t,
        "a1",
        Some(&a1),
        json!({"permissions":{"contents":"write"}}),
    )
    .await;
    assert_eq!(s, 403);
    // read-only and the write grants exclude each other, both ways
    let e = t
        .store
        .set_grant("a1", Grant::ActionsWrite, true)
        .await
        .unwrap_err();
    assert!(e.contains("read-only"), "{e}");
    assign(&t, "b2", &["pulseengine/rivet"]).await;
    t.store
        .set_grant("b2", Grant::ActionsWrite, true)
        .await
        .unwrap();
    let e = t
        .store
        .set_grant("b2", Grant::ReadOnly, true)
        .await
        .unwrap_err();
    assert!(e.contains("write grant"), "{e}");
    assert_eq!(Grant::parse("read-only"), Some(Grant::ReadOnly));
}

// rivet: verifies REQ-GHTOKEN-007
#[tokio::test]
async fn every_repository_needs_read_only_and_mints_without_a_list() {
    let t = start(12).await;
    let accounts = ["pulseengine".to_string(), "example-user".to_string()];
    assign(&t, "a1", &["pulseengine/warte"]).await;
    let a1 = tok(&t, "a1", &["github:token"]);
    // planted: --all on an agent that is not read-only, and on an account
    // the App is not installed on
    let e = t
        .store
        .set_all("a1", "pulseengine", &accounts)
        .await
        .unwrap_err();
    assert!(e.contains("read-only"), "{e}");
    t.store
        .set_grant("a1", Grant::ReadOnly, true)
        .await
        .unwrap();
    let e = t
        .store
        .set_all("a1", "elsewhere", &accounts)
        .await
        .unwrap_err();
    assert!(e.contains("not an account"), "{e}");
    t.store
        .set_all("a1", "pulseengine", &accounts)
        .await
        .unwrap();
    let (s, all) = ask(&t, "a1", Some(&a1), json!({})).await;
    assert_eq!(s, 200, "{all}");
    assert_eq!(all["repositories"], json!(["pulseengine/*"]));
    {
        let g = t.gh.lock().unwrap();
        let asked = g.asked.last().unwrap();
        assert!(asked.get("repositories").is_none(), "{asked}");
        assert_eq!(
            asked["permissions"],
            json!({"contents":"read","metadata":"read"})
        );
        assert_eq!(*g.insts.last().unwrap(), INST);
    }
    // narrowing to named repositories of that account works, another account does not
    let (s, v) = ask(
        &t,
        "a1",
        Some(&a1),
        json!({"repositories":["pulseengine/anything"]}),
    )
    .await;
    assert_eq!(s, 200, "{v}");
    assert_eq!(v["repositories"], json!(["pulseengine/anything"]));
    let (s, _) = ask(
        &t,
        "a1",
        Some(&a1),
        json!({"repositories":["example-user/x"]}),
    )
    .await;
    assert_eq!(s, 403);
    // read-only cannot be taken back while the agent reaches every repository
    let e = t
        .store
        .set_grant("a1", Grant::ReadOnly, false)
        .await
        .unwrap_err();
    assert!(e.contains("list of repositories"), "{e}");
    // a list again ends --all, and the every-repository token is revoked
    assign(&t, "a1", &["pulseengine/warte"]).await;
    assert_eq!(t.store.get("a1").await.unwrap().unwrap().all_account, None);
    t.broker.sweep(chrono::Utc::now().timestamp()).await;
    assert!(t
        .gh
        .lock()
        .unwrap()
        .revoked
        .contains(&all["token"].as_str().unwrap().to_string()));
}

// rivet: verifies REQ-GHTOKEN-008
#[tokio::test]
async fn a_write_grant_limited_to_one_repo_is_checked_and_shown() {
    let t = start(12).await;
    assign(
        &t,
        "a1",
        &[
            "pulseengine/relay",
            "pulseengine/warte",
            "pulseengine/rivet",
        ],
    )
    .await;
    let a1 = tok(&t, "a1", &["github:token"]);
    // planted: a repository the agent does not have, and --repo on read-only
    let e = t
        .store
        .set_grant_on(
            "a1",
            Grant::ActionsWrite,
            true,
            &["pulseengine/other".into()],
        )
        .await
        .unwrap_err();
    assert!(e.contains("not one of"), "{e}");
    let e = t
        .store
        .set_grant_on("a1", Grant::ReadOnly, true, &["pulseengine/relay".into()])
        .await
        .unwrap_err();
    assert!(e.contains("write grants"), "{e}");
    t.store
        .set_grant_on(
            "a1",
            Grant::ActionsWrite,
            true,
            &["pulseengine/relay".into()],
        )
        .await
        .unwrap();
    let a = t.store.get("a1").await.unwrap().unwrap();
    assert_eq!(
        warte::ghtoken::cli::line("a1", &a),
        "a1: pulseengine/relay pulseengine/rivet pulseengine/warte  (actions:write on pulseengine/relay)"
    );
    // no token carries it, over all three repositories or over relay alone
    let (s, all) = ask(&t, "a1", Some(&a1), json!({})).await;
    assert_eq!(s, 200, "{all}");
    assert_ne!(all["permissions"]["actions"], "write", "{all}");
    let (s, _) = ask(
        &t,
        "a1",
        Some(&a1),
        json!({"repositories": ["pulseengine/relay"], "permissions": {"actions": "write"}}),
    )
    .await;
    assert_eq!(s, 403);
}

async fn rerun(t: &T, path_agent: &str, bearer: Option<&str>, body: Value) -> (u16, String) {
    let mut r = warte::tls::client()
        .post(format!("{}/api/agents/{path_agent}/rerun", t.base))
        .json(&body);
    if let Some(b) = bearer {
        r = r.bearer_auth(b);
    }
    let r = r.send().await.unwrap();
    (r.status().as_u16(), r.text().await.unwrap_or_default())
}

// rivet: verifies REQ-GHTOKEN-009
// rivet: verifies REQ-OWNERACT-015
// rivet: verifies REQ-GHTOKEN-011
#[tokio::test]
async fn an_agent_re_runs_its_own_failed_run_through_warte_once_with_a_reason_and_the_jobs_named() {
    let t = start(12).await;
    assign(&t, "a1", &["pulseengine/warte", "pulseengine/rivet"]).await;
    assign(&t, "b2", &["pulseengine/warte"]).await;
    let a1 = tok(&t, "a1", &["github:token"]);
    let b2 = tok(&t, "b2", &["github:token"]);
    let run = |n: u64| json!({"repo": "pulseengine/warte", "run": n, "reason": "Playwright timed out on a slow runner"});
    // planted: no grant yet
    let (s, why) = rerun(&t, "a1", Some(&a1), run(101)).await;
    assert_eq!(s, 403, "{why}");
    assert!(why.contains("actions:write"), "{why}");
    t.store
        .set_grant_on(
            "a1",
            Grant::ActionsWrite,
            true,
            &["pulseengine/warte".into()],
        )
        .await
        .unwrap();
    // a failed push run: re-run, with a one-repository actions:write token
    // that is revoked afterwards
    let (s, v) = rerun(&t, "a1", Some(&a1), run(101)).await;
    assert_eq!(s, 201, "{v}");
    let v: Value = serde_json::from_str(&v).unwrap();
    assert_eq!(
        (v["reruns"].as_u64(), v["max"].as_u64()),
        (Some(1), Some(1))
    );
    {
        let g = t.gh.lock().unwrap();
        assert_eq!(g.reruns.len(), 1);
        let used = &g.reruns[0].1;
        let asked = g.asked.last().unwrap();
        assert_eq!(asked["repositories"], json!(["warte"]));
        assert_eq!(asked["permissions"], json!({"actions": "write"}));
        assert!(g.revoked.contains(used), "the re-run token is revoked");
    }
    // REQ-OWNERACT-015: the re-runs show under Health to a signed-in viewer
    // only; anonymous Health never lists them
    let health = warte::tls::get(format!("{}/api/dashboard/health-partial", t.base))
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(health.contains("<h2>Health</h2>"), "{health}");
    assert!(
        !health.contains("agent-reruns") && !health.contains("Playwright"),
        "{health}"
    );
    // a cancelled scheduled run may be re-run too
    let (s, v) = rerun(&t, "a1", Some(&a1), run(102)).await;
    assert_eq!(s, 201, "{v}");
    // planted: started by hand, passed, still running, unknown
    for (n, code, says) in [
        (103, 409, "by hand"),
        (104, 409, "success"),
        (105, 409, "not completed"),
        (999, 404, "no run"),
    ] {
        let (s, why) = rerun(&t, "a1", Some(&a1), run(n)).await;
        assert_eq!(s, code, "run {n}: {why}");
        assert!(why.contains(says), "run {n}: {why}");
    }
    // planted: a repository outside the grant, and one not assigned
    let (s, _) = rerun(
        &t,
        "a1",
        Some(&a1),
        json!({"repo": "pulseengine/rivet", "run": 101, "reason": "r"}),
    )
    .await;
    assert_eq!(s, 403);
    let (s, _) = rerun(
        &t,
        "a1",
        Some(&a1),
        json!({"repo": "pulseengine/sigil", "run": 101, "reason": "r"}),
    )
    .await;
    assert_eq!(s, 403);
    // planted: another agent's path, no token, an unknown field
    let (s, _) = rerun(&t, "a1", Some(&b2), run(101)).await;
    assert_eq!(s, 403);
    let (s, _) = rerun(&t, "a1", None, run(101)).await;
    assert_eq!(s, 401);
    let (s, _) = rerun(
        &t,
        "a1",
        Some(&a1),
        json!({"repo": "pulseengine/warte", "run": 101, "reason": "r", "jobs": "all"}),
    )
    .await;
    assert_eq!(s, 422);
    // planted: no reason, an empty one, two lines, one too long (REQ-GHTOKEN-011)
    for body in [
        json!({"repo": "pulseengine/warte", "run": 102}),
        json!({"repo": "pulseengine/warte", "run": 102, "reason": "  "}),
        json!({"repo": "pulseengine/warte", "run": 102, "reason": "red\ngit push"}),
        json!({"repo": "pulseengine/warte", "run": 102, "reason": "x".repeat(201)}),
    ] {
        let (s, why) = rerun(&t, "a1", Some(&a1), body.clone()).await;
        assert_eq!(s, 422, "{body}: {why}");
    }
    // the cap: a second re-run of 101 is refused, whichever agent asks
    let (s, why) = rerun(&t, "a1", Some(&a1), run(101)).await;
    assert_eq!(s, 429, "{why}");
    assert!(why.contains("owner"), "{why}");
    t.store
        .set_grant_on(
            "b2",
            Grant::ActionsWrite,
            true,
            &["pulseengine/warte".into()],
        )
        .await
        .unwrap();
    let (s, _) = rerun(&t, "b2", Some(&b2), run(101)).await;
    assert_eq!(s, 429);
    let asked: Vec<u64> = t.gh.lock().unwrap().reruns.iter().map(|r| r.0).collect();
    assert_eq!(asked, [101, 102], "nothing refused reached GitHub");
    // each re-run is a rerun.v1 row on the asking agent, and the audit names it
    let db = warte::db::Database::connect(&t.config.db_path)
        .await
        .unwrap();
    let rows: Vec<(String, String)> = sqlx::query_as(
        "SELECT agent_id, content FROM agent_data WHERE data_type = 'rerun.v1' ORDER BY captured_at",
    )
    .fetch_all(db.pool())
    .await
    .unwrap();
    assert_eq!(rows.len(), 2);
    assert!(rows.iter().all(|(a, _)| a == "row-a1"));
    let first: Value = serde_json::from_str(&rows[0].1).unwrap();
    assert_eq!(
        (
            first["run"].as_u64(),
            first["conclusion"].as_str(),
            first["event"].as_str()
        ),
        (Some(101), Some("failure"), Some("push"))
    );
    assert_eq!(first["reason"], "Playwright timed out on a slow runner");
    assert_eq!(
        first["jobs"],
        json!(["Clippy", "Playwright E2E"]),
        "the passed job is not named"
    );
    let audit = std::fs::read_to_string(t.dir.path().join("github-tokens.jsonl")).unwrap();
    assert_eq!(audit.matches("\"rerun\"").count(), 2);
    assert!(
        audit.contains("jobs: Clippy, Playwright E2E; reason: Playwright timed out"),
        "{audit}"
    );
    assert!(
        !audit.contains("ghs_planted"),
        "the audit never holds a token"
    );
}

// rivet: verifies REQ-GHTOKEN-009
#[test]
fn only_a_finished_failed_or_cancelled_run_not_started_by_hand_is_re_run() {
    use warte::ghtoken::rerun_allowed;
    assert!(rerun_allowed("completed", Some("failure"), "push").is_ok());
    assert!(rerun_allowed("completed", Some("timed_out"), "schedule").is_ok());
    assert!(rerun_allowed("completed", Some("cancelled"), "pull_request").is_ok());
    for (st, c, ev) in [
        ("completed", Some("success"), "push"),
        ("completed", Some("skipped"), "push"),
        ("completed", None, "push"),
        ("in_progress", None, "push"),
        ("queued", Some("failure"), "push"),
        ("completed", Some("failure"), "workflow_dispatch"),
        ("completed", Some("cancelled"), "repository_dispatch"),
    ] {
        assert!(rerun_allowed(st, c, ev).is_err(), "{st} {c:?} {ev}");
    }
}

// rivet: verifies REQ-GHTOKEN-010
#[tokio::test]
async fn checks_read_may_be_configured_but_is_in_no_default() {
    let dir = tempfile::tempdir().unwrap();
    let ok = app_config(dir.path(), "https://api.github.com");
    // the default set is unchanged: an installation that never accepted
    // checks would otherwise refuse every token
    assert!(
        !ok.permissions.contains_key("checks"),
        "{:?}",
        ok.permissions
    );
    assert_eq!(ok.permissions.len(), 5, "{:?}", ok.permissions);
    let mut with = ok.clone();
    with.permissions.insert("checks".into(), "read".into());
    assert_eq!(with.check(), Ok(()));
    // planted: checks write is above the ceiling
    let mut bad = ok.clone();
    bad.permissions.insert("checks".into(), "write".into());
    let e = bad.check().unwrap_err();
    assert!(e.contains("checks may be at most read"), "{e}");
    // and statuses is still not one of them
    let mut bad = ok.clone();
    bad.permissions.insert("statuses".into(), "read".into());
    let e = bad.check().unwrap_err();
    assert!(e.contains("is not one of") && e.contains("checks"), "{e}");
}

// rivet: verifies REQ-GHTOKEN-011
#[test]
fn the_re_run_line_names_the_jobs_and_the_reason_escaped_and_bounded() {
    use warte::ghtoken::failed_jobs;
    // only failed, cancelled and timed-out jobs; at most 20, 100 characters
    let many: Vec<Value> = (0..30)
        .map(|i| json!({"name": format!("job{i}"), "conclusion": "failure"}))
        .collect();
    assert_eq!(failed_jobs(&json!({"jobs": many})).len(), 20);
    let one = failed_jobs(&json!({"jobs": [
        {"name": "x".repeat(300), "conclusion": "timed_out"},
        {"name": "ok", "conclusion": "success"},
        {"name": "skipped", "conclusion": "skipped"},
        {"name": "running", "conclusion": null}
    ]}));
    assert_eq!(one.len(), 1);
    assert_eq!(one[0].chars().count(), 100);
    assert!(failed_jobs(&json!({})).is_empty());
    // the reason: one line, 1 to 200 characters
    use warte::rerun::valid_reason;
    assert!(valid_reason("Playwright timed out").is_ok());
    assert!(valid_reason(&"x".repeat(200)).is_ok());
    for bad in ["", "   ", "a\nb", "a\rb", "a\tb", &"x".repeat(201)] {
        assert!(valid_reason(bad).is_err(), "{bad:?}");
    }
    // My actions: the jobs and the reason, escaped; rows before v1.6.77 still show
    let now = chrono::Utc::now();
    let at = now.to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    let rows = vec![
        (
            "row-a1".to_string(),
            json!({"schema_version": 1, "repo": "example-org/tool", "run": 7, "at": at,
                   "conclusion": "failure", "event": "push",
                   "reason": "<b>flaky</b> runner", "jobs": ["Clippy", "E2E <x>"]}),
        ),
        (
            "row-a1".to_string(),
            json!({"schema_version": 1, "repo": "example-org/tool", "run": 6, "at": at,
                   "conclusion": "cancelled", "event": "schedule"}),
        ),
    ];
    let names = std::collections::BTreeMap::from([("row-a1".to_string(), "a1".to_string())]);
    let html = warte::rerun::view(&rows, &names, now.timestamp());
    assert!(html.contains("jobs: Clippy, E2E &lt;x&gt;"), "{html}");
    assert!(
        html.contains("why: &lt;b&gt;flaky&lt;/b&gt; runner"),
        "{html}"
    );
    assert!(!html.contains("<b>flaky"), "{html}");
    assert!(
        html.contains("run 6</a> in example-org/tool (cancelled by schedule)</li>"),
        "{html}"
    );
    assert!(html.contains("at most once per run"), "{html}");
}

// rivet: verifies REQ-TOKREVOKE-001
#[tokio::test]
async fn withdrawing_an_agents_tokens_ends_its_github_tokens_too() {
    let t = start(12).await;
    let mut held = vec![];
    for a in ["a1", "b2"] {
        assign(&t, a, &["pulseengine/warte"]).await;
        let own = tok(&t, a, &["github:token"]);
        let (_, v) = ask(&t, a, Some(&own), json!({})).await;
        held.push((own, v["token"].as_str().unwrap().to_string()));
    }
    let db = warte::db::Database::connect(&t.config.db_path)
        .await
        .unwrap();
    let now = chrono::Utc::now().timestamp();
    let withdraw = |a: &'static str| {
        warte::auth::withdraw::list(&t.config, a, "x", now).unwrap();
        warte::auth::withdraw::follow_up(&db, a, "x", now)
    };
    assert!(withdraw("a1").await.unwrap());
    assert!(!withdraw("nobody").await.unwrap(), "holds no GitHub token");
    let (s, v) = ask(&t, "a1", Some(&held[0].0), json!({})).await;
    assert_eq!(s, 401, "{v}");
    t.broker.sweep(now).await;
    let revoked = t.gh.lock().unwrap().revoked.clone();
    assert_eq!(revoked, [held[0].1.clone()], "its own and no other");
    // a new warte token draws a new GitHub token
    let new = tok(&t, "a1", &["github:token"]);
    let (s, v) = ask(&t, "a1", Some(&new), json!({})).await;
    assert_eq!(s, 200, "{v}");
    assert_ne!(v["token"], json!(held[0].1));
    t.broker.sweep(now + 1).await;
    assert_eq!(t.gh.lock().unwrap().revoked.len(), 1);
}

// rivet: verifies REQ-TOKREVOKE-001
#[tokio::test]
async fn a_token_withdrawn_while_github_answers_gets_nothing() {
    let t = start(12).await;
    assign(&t, "a1", &["pulseengine/warte"]).await;
    let own = tok(&t, "a1", &["github:token"]);
    t.gh.lock().unwrap().slow = true;
    let db = warte::db::Database::connect(&t.config.db_path)
        .await
        .unwrap();
    let later = async {
        tokio::time::sleep(std::time::Duration::from_millis(400)).await;
        let now = chrono::Utc::now().timestamp();
        warte::auth::withdraw::list(&t.config, "a1", "x", now).unwrap();
        warte::auth::withdraw::follow_up(&db, "a1", "x", now)
            .await
            .unwrap()
    };
    let ((s, v), had) = tokio::join!(ask(&t, "a1", Some(&own), json!({})), later);
    assert!(had);
    assert_eq!((s, v["token"].is_null()), (401, true), "{v}");
    let g = t.gh.lock().unwrap();
    assert_eq!((g.minted, g.revoked.len()), (1, 1), "made, then ended");
}
