//! Adversarial review lanes (REQ-LANE-001..005), through warte's real router
//! and auth middleware, against a local mock of GitHub (App tokens, the PR
//! search, changed files, compare, runs, commits) and a mock OIDC provider
//! for the owner's session.

use axum::{
    extract::{Form, Path, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD as B64};
use base64::Engine as _;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use warte::hub::now;
use warte::lanes::store::Store;
use warte::lanes::{LanesConfig, Status};

const PK8: &[u8] = include_bytes!("fixtures/oidc-test-rsa.pk8");
const REPO: &str = "example-org/tool";
const SECRET: &str = "planted-secret-overflow-in-parse_header";

// ---------- the mock GitHub ----------

#[derive(Default)]
struct Gh {
    prs: Vec<Value>,
    files: HashMap<(String, u64), Value>,
    file_calls: u32,
    searches: u32,
    on_main: HashSet<String>,
    // (ancestor, descendant) pairs: compare ancestor...descendant is "ahead"
    descends: HashSet<(String, String)>,
    compares: u32,
    runs: HashMap<u64, Value>,
    commits: HashMap<String, Value>,
    pulls_of: HashMap<String, Value>,
}

type G = Arc<Mutex<Gh>>;

async fn access_tokens(Json(body): Json<Value>) -> Response {
    let exp = chrono::Utc::now() + chrono::Duration::hours(1);
    (
        StatusCode::CREATED,
        Json(json!({"token": "ghs_lanes", "expires_at": exp.to_rfc3339(),
                    "permissions": body["permissions"]})),
    )
        .into_response()
}

async fn graphql(State(g): State<G>) -> Response {
    let mut g = g.lock().unwrap();
    g.searches += 1;
    Json(json!({"data": {"search": {"nodes": g.prs}}})).into_response()
}

async fn files(State(g): State<G>, Path((o, n, pr)): Path<(String, String, u64)>) -> Response {
    let mut g = g.lock().unwrap();
    g.file_calls += 1;
    match g.files.get(&(format!("{o}/{n}"), pr)) {
        Some(v) => Json(v.clone()).into_response(),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

async fn compare(
    State(g): State<G>,
    Path((_o, _n, spec)): Path<(String, String, String)>,
) -> Response {
    let (base, head) = spec.split_once("...").unwrap_or_default();
    let mut g = g.lock().unwrap();
    g.compares += 1;
    let status = if base == "main" {
        if g.on_main.contains(head) {
            "behind"
        } else {
            "diverged"
        }
    } else if base == head {
        "identical"
    } else if g.descends.contains(&(base.to_string(), head.to_string())) {
        "ahead"
    } else {
        "diverged"
    };
    Json(json!({"status": status})).into_response()
}

async fn run(State(g): State<G>, Path((_o, _n, id)): Path<(String, String, u64)>) -> Response {
    match g.lock().unwrap().runs.get(&id) {
        Some(v) => Json(v.clone()).into_response(),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

async fn commit(
    State(g): State<G>,
    Path((_o, _n, sha)): Path<(String, String, String)>,
) -> Response {
    match g.lock().unwrap().commits.get(&sha) {
        Some(v) => Json(v.clone()).into_response(),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

async fn pulls_of(
    State(g): State<G>,
    Path((_o, _n, sha)): Path<(String, String, String)>,
) -> Response {
    Json(
        g.lock()
            .unwrap()
            .pulls_of
            .get(&sha)
            .cloned()
            .unwrap_or(json!([])),
    )
    .into_response()
}

async fn github() -> (G, String) {
    let g: G = Default::default();
    let app = Router::new()
        .route(
            "/app/installations/{inst}/access_tokens",
            post(access_tokens),
        )
        .route("/graphql", post(graphql))
        .route("/repos/{o}/{n}/pulls/{pr}/files", get(files))
        .route("/repos/{o}/{n}/compare/{*spec}", get(compare))
        .route("/repos/{o}/{n}/actions/runs/{id}", get(run))
        .route("/repos/{o}/{n}/commits/{sha}", get(commit))
        .route("/repos/{o}/{n}/commits/{sha}/pulls", get(pulls_of))
        .with_state(g.clone());
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", l.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    (g, base)
}

// ---------- the mock OIDC provider ----------

const PROJECT: &str = "proj123";
const CLIENT: &str = "client456";

#[derive(Clone, Default)]
struct Idp {
    base: Arc<Mutex<String>>,
    nonces: Arc<Mutex<HashMap<String, String>>>,
    role: Arc<Mutex<String>>,
}

fn sign(claims: Value) -> String {
    let h = B64.encode(json!({"alg": "RS256", "kid": "k1", "typ": "JWT"}).to_string());
    let c = B64.encode(claims.to_string());
    let msg = format!("{h}.{c}");
    let kp = ring::signature::RsaKeyPair::from_pkcs8(PK8).unwrap();
    let mut sig = vec![0; kp.public().modulus_len()];
    kp.sign(
        &ring::signature::RSA_PKCS1_SHA256,
        &ring::rand::SystemRandom::new(),
        msg.as_bytes(),
        &mut sig,
    )
    .unwrap();
    format!("{msg}.{}", B64.encode(sig))
}

async fn discovery(State(i): State<Idp>) -> Response {
    let b = i.base.lock().unwrap().clone();
    Json(
        json!({"issuer": b, "authorization_endpoint": format!("{b}/authorize"),
        "token_endpoint": format!("{b}/token"), "jwks_uri": format!("{b}/jwks")}),
    )
    .into_response()
}

async fn jwks() -> Response {
    let kp = ring::signature::RsaKeyPair::from_pkcs8(PK8).unwrap();
    let pk = ring::rsa::PublicKeyComponents::<Vec<u8>>::from(kp.public());
    Json(
        json!({"keys": [{"kty": "RSA", "kid": "k1", "alg": "RS256", "use": "sig",
        "n": B64.encode(&pk.n), "e": B64.encode(&pk.e)}]}),
    )
    .into_response()
}

async fn token(State(i): State<Idp>, Form(f): Form<HashMap<String, String>>) -> Response {
    let code = f.get("code").cloned().unwrap_or_default();
    let Some(nonce) = i.nonces.lock().unwrap().remove(&code) else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let b = i.base.lock().unwrap().clone();
    let role = i.role.lock().unwrap().clone();
    let mut c = json!({"iss": b, "sub": format!("u-{role}"), "aud": [CLIENT, PROJECT],
                       "exp": now() + 600, "iat": now(), "preferred_username": role, "nonce": nonce});
    c[format!("urn:zitadel:iam:org:project:{PROJECT}:roles")] = json!({ role: {"org1": "home"} });
    Json(json!({"id_token": sign(c), "access_token": "x", "token_type": "Bearer"})).into_response()
}

async fn idp() -> (Idp, String) {
    let i = Idp::default();
    let app = Router::new()
        .route("/.well-known/openid-configuration", get(discovery))
        .route("/jwks", get(jwks))
        .route("/token", post(token))
        .with_state(i.clone());
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", l.local_addr().unwrap());
    *i.base.lock().unwrap() = base.clone();
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    (i, base)
}

fn client() -> reqwest::Client {
    warte::tls::http()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap()
}

fn query_of(url: &str) -> HashMap<String, String> {
    url.split_once('?')
        .map(|(_, q)| q)
        .unwrap_or("")
        .split('&')
        .filter_map(|kv| kv.split_once('='))
        .map(|(k, v)| (k.to_string(), v.replace("%2F", "/")))
        .collect()
}

/// Sign in with `role`; the session cookie and its CSRF token.
async fn sign_in(s: &S, role: &str) -> (String, String) {
    let i = s.idp.as_ref().unwrap();
    *i.role.lock().unwrap() = role.into();
    let r = client()
        .get(format!("{}/auth/login?back=/", s.base))
        .send()
        .await
        .unwrap();
    let loc = r.headers()["location"].to_str().unwrap().to_string();
    let lc = r.headers()["set-cookie"].to_str().unwrap();
    let lc = lc.split(';').next().unwrap().to_string();
    let q = query_of(&loc);
    let code = format!("code-{role}");
    i.nonces
        .lock()
        .unwrap()
        .insert(code.clone(), q["nonce"].clone());
    let r = client()
        .get(format!(
            "{}/auth/callback?code={code}&state={}",
            s.base, q["state"]
        ))
        .header("Cookie", &lc)
        .send()
        .await
        .unwrap();
    assert_eq!(r.status().as_u16(), 303);
    let cookie = r.headers()["set-cookie"]
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_string();
    // from the server's own key: a member has no page that carries it
    let session = cookie.trim_start_matches("warte_session=");
    let csrf = s.tokens.csrf_token(session);
    (cookie, csrf)
}

// ---------- warte ----------

struct S {
    _dir: tempfile::TempDir,
    base: String,
    gh: G,
    config: warte::Config,
    pool: sqlx::SqlitePool,
    tokens: Arc<warte::auth::TokenManager>,
    idp: Option<Idp>,
    state: warte::server::AppState,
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

fn app_config(dir: &std::path::Path, api: &str) -> warte::ghtoken::GithubAppConfig {
    let p = dir.join("app.pem");
    std::fs::write(&p, pem("PRIVATE KEY", PK8)).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o600)).unwrap();
    }
    toml::from_str(&format!(
        "app_id = 4242\ninstallation_id = 77\naccount = \"example-org\"\nkey_path = {:?}\napi_base = {api:?}\n",
        p.display().to_string()
    ))
    .unwrap()
}

fn lanes_cfg() -> LanesConfig {
    LanesConfig {
        accounts: vec!["example-org".into()],
        skip: vec!["example-org/docs-only".into()],
        ..Default::default()
    }
}

#[derive(Default)]
struct Opts {
    auth: bool,
    snapshot: Option<warte::hub::model::Snapshot>,
    lanes: Option<LanesConfig>,
}

async fn start(o: Opts) -> S {
    let (gh, api) = github().await;
    let dir = tempfile::tempdir().unwrap();
    let (idp, auth) = if o.auth {
        let (i, iss) = idp().await;
        (
            Some(i),
            Some(warte::login::AuthConfig {
                issuer: iss,
                client_id: CLIENT.into(),
                project_id: Some(PROJECT.into()),
                base_url: "https://tower.example/warte".into(),
                roles: Default::default(),
                session_hours: 12,
                ca_bundle: None,
                owner_only: false,
            }),
        )
    } else {
        (None, None)
    };
    let hub = o.snapshot.as_ref().map(|snap| {
        let d = dir.path().join("hub");
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(
            d.join("hub-state.json"),
            json!({"latest": snap, "received_at": now(), "history": []}).to_string(),
        )
        .unwrap();
        warte::config::HubConfig {
            udp: "127.0.0.1:0".into(),
            allow: vec![std::net::Ipv4Addr::LOCALHOST.into()],
            data_dir: d.to_str().unwrap().into(),
            org: "example-org".into(),
            probe_self: false,
            costs_file: None,
            skill_usage_file: None,
            quic: None,
            quic_names: vec![],
            require_quic: false,
        }
    });
    // `tool` is public: an admission question without a token is about it
    let list = json!({"org": "example-org", "repos": ["tool"], "at": now()});
    std::fs::write(dir.path().join("public-repos.json"), list.to_string()).unwrap();
    let config = warte::Config {
        names: Some(warte::names::NamesConfig {
            org: "example-org".into(),
            api_url: "http://127.0.0.1:9".into(),
        }),
        db_path: dir.path().join("state.db"),
        ca_cert_path: dir.path().join("ca.pem"),
        ca_key_path: dir.path().join("ca-key.pem"),
        github_app: Some(app_config(dir.path(), &api)),
        lanes: Some(o.lanes.unwrap_or_else(lanes_cfg)),
        auth,
        hub,
        ..Default::default()
    };
    let db = warte::db::Database::connect(&config.db_path).await.unwrap();
    let pool = db.pool().clone();
    let state = warte::server::build_state(config.clone(), db).unwrap();
    let tokens = state.tokens.clone();
    let app = warte::server::build_router(state.clone());
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", l.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    S {
        _dir: dir,
        base,
        gh,
        config,
        pool,
        tokens,
        idp,
        state,
    }
}

impl S {
    fn tok(&self, agent: &str, rights: &[&str]) -> String {
        self.tokens
            .issue_token(agent, rights.iter().map(|r| r.to_string()).collect())
            .unwrap()
    }
    fn store(&self) -> Store {
        Store::new(
            self.pool.clone(),
            self.config.lanes.as_ref().unwrap().shadow_lanes,
        )
    }
    fn cfg(&self) -> LanesConfig {
        self.config.lanes.clone().unwrap()
    }
    async fn scan(&self) -> warte::lanes::scan::Scanned {
        warte::lanes::scan::scan_once(
            &warte::tls::client(),
            &self.cfg(),
            self.config.github_app.as_ref().unwrap(),
            &self.store(),
            now(),
        )
        .await
    }
    async fn queue(&self, repo: &str, pr: i64) -> i64 {
        self.store()
            .insert_lane(
                repo,
                pr,
                &format!("{pr:040x}"),
                "release/next",
                "main",
                Status::Queued,
                now(),
            )
            .await
            .unwrap()
    }
    async fn assign(&self, agent: &str, repos: &[&str]) {
        let v: Vec<String> = repos.iter().map(|s| s.to_string()).collect();
        warte::ghtoken::Store::new(self.pool.clone())
            .set_repos(agent, &v, &["example-org".to_string()])
            .await
            .unwrap();
    }
}

async fn send(req: reqwest::RequestBuilder) -> (u16, Value) {
    let r = req.send().await.unwrap();
    let code = r.status().as_u16();
    let text = r.text().await.unwrap();
    (
        code,
        serde_json::from_str(&text).unwrap_or(Value::String(text)),
    )
}

async fn call(s: &S, path: &str, bearer: Option<&str>, body: Value) -> (u16, Value) {
    let mut r = client().post(format!("{}{path}", s.base)).json(&body);
    if let Some(b) = bearer {
        r = r.bearer_auth(b);
    }
    send(r).await
}

async fn get_as(s: &S, path: &str, bearer: Option<&str>) -> (u16, Value) {
    let mut r = client().get(format!("{}{path}", s.base));
    if let Some(b) = bearer {
        r = r.bearer_auth(b);
    }
    send(r).await
}

async fn owner_post(s: &S, path: &str, session: &(String, String), body: Value) -> (u16, Value) {
    let host = s.base.trim_start_matches("http://");
    send(
        client()
            .post(format!("{}{path}", s.base))
            .header("Cookie", &session.0)
            .header("X-Warte-CSRF", &session.1)
            .header("Origin", format!("http://{host}"))
            .json(&body),
    )
    .await
}

fn exec() -> Value {
    json!({"kind": "probe", "target": "parse_header", "exit_code": 1, "result": "panicked"})
}

fn finding(severity: &str, summary: &str, confidential: bool) -> Value {
    json!({"severity": severity, "class": "memory", "summary": summary,
           "repro": "cargo test repro_overflow", "confidential": confidential})
}

fn report(findings: Vec<Value>) -> Value {
    json!({"model": "example-model", "tokens": 1000, "minutes": 10,
           "executions": [exec()], "findings": findings})
}

/// Queue, start and report a lane; the report's answer.
async fn run_lane(s: &S, runner: &str, repo: &str, pr: i64, body: Value) -> Value {
    let id = s.queue(repo, pr).await;
    let (c, v) = call(
        s,
        &format!("/api/lanes/{id}/start"),
        Some(runner),
        json!({}),
    )
    .await;
    assert_eq!(c, 200, "{v}");
    let (c, v) = call(s, &format!("/api/lanes/{id}/report"), Some(runner), body).await;
    assert_eq!(c, 200, "{v}");
    v
}

fn pr_node(repo: &str, n: u64, head: &str, head_ref: &str, base: &str, author: &str) -> Value {
    json!({"number": n, "headRefOid": head, "headRefName": head_ref, "baseRefName": base,
           "author": {"login": author},
           "repository": {"nameWithOwner": repo, "defaultBranchRef": {"name": "main"}}})
}

fn bump_files() -> Value {
    json!([{"filename": "Cargo.toml",
            "patch": "@@ -1,4 +1,4 @@\n [package]\n name = \"tool\"\n-version = \"1.0.0\"\n+version = \"1.1.0\""}])
}

fn dep_files() -> Value {
    json!([{"filename": "Cargo.toml",
            "patch": "@@ -8,3 +8,3 @@\n [dependencies]\n-serde = { version = \"1.0.1\" }\n+serde = { version = \"1.0.2\" }"}])
}

// ---------- candidates ----------

// rivet: verifies REQ-LANE-001
#[tokio::test]
async fn the_scan_queues_version_bumps_and_reads_each_head_once() {
    let s = start(Opts::default()).await;
    {
        let mut g = s.gh.lock().unwrap();
        g.prs = vec![
            pr_node(REPO, 1, "a1", "release/1.1", "main", "example-user"),
            pr_node(REPO, 2, "b1", "dependabot/cargo/x", "main", "dependabot"),
            pr_node(REPO, 3, "c1", "security/fix", "main", "example-user"),
            pr_node(REPO, 4, "d1", "feature/x", "develop", "example-user"),
            pr_node(REPO, 5, "e1", "deps", "main", "example-user"),
            pr_node(
                "example-org/docs-only",
                6,
                "f1",
                "release/2",
                "main",
                "example-user",
            ),
        ];
        for n in 1..=6 {
            g.files.insert((REPO.into(), n), bump_files());
        }
        g.files.insert((REPO.into(), 5), dep_files());
        g.files
            .insert(("example-org/docs-only".into(), 6), bump_files());
    }
    let r = s.scan().await;
    assert!(r.errors.is_empty(), "{:?}", r.errors);
    // one search per account; files only of PRs to the default branch that
    // dependabot, a security branch and the skip list leave
    assert_eq!(s.gh.lock().unwrap().searches, 1);
    assert_eq!((r.file_checks, r.queued, r.skipped), (2, 1, 0));
    assert_eq!(s.gh.lock().unwrap().file_calls, 2);
    let lanes = s.store().lanes(10).await.unwrap();
    assert_eq!(lanes.len(), 1);
    assert_eq!((lanes[0].pr, lanes[0].head_sha.as_str()), (1, "a1"));

    // never twice for one head
    let r = s.scan().await;
    assert_eq!(r.file_checks, 0);
    assert_eq!(s.gh.lock().unwrap().file_calls, 2);

    // a new head on a lane that has not started moves it; one more check
    s.gh.lock().unwrap().prs[0] = pr_node(REPO, 1, "a2", "release/1.1", "main", "example-user");
    let r = s.scan().await;
    assert_eq!((r.file_checks, r.moved, r.queued), (1, 1, 0));
    let lanes = s.store().lanes(10).await.unwrap();
    assert_eq!((lanes.len(), lanes[0].head_sha.as_str()), (1, "a2"));

    // a new head that is no bump withdraws it
    s.gh.lock().unwrap().prs[0] = pr_node(REPO, 1, "a3", "release/1.1", "main", "example-user");
    s.gh.lock()
        .unwrap()
        .files
        .insert((REPO.into(), 1), dep_files());
    let r = s.scan().await;
    assert_eq!(r.withdrawn, 1);
    assert_eq!(s.store().lanes(10).await.unwrap()[0].status, "withdrawn");
}

// rivet: verifies REQ-LANE-001
#[tokio::test]
async fn a_started_lane_finishes_on_its_commit_and_file_checks_are_capped() {
    let mut cfg = lanes_cfg();
    cfg.max_file_checks_per_hour = 2;
    let s = start(Opts {
        lanes: Some(cfg),
        ..Default::default()
    })
    .await;
    {
        let mut g = s.gh.lock().unwrap();
        for n in 1..=3 {
            g.prs.push(pr_node(
                REPO,
                n,
                &format!("h{n}"),
                "release/x",
                "main",
                "example-user",
            ));
            g.files.insert((REPO.into(), n), dep_files());
        }
    }
    let r = s.scan().await;
    assert_eq!((r.file_checks, r.deferred), (2, 1));
    assert_eq!(s.gh.lock().unwrap().file_calls, 2);
    assert_eq!(
        s.scan().await.file_checks,
        0,
        "the hour's checks are used up"
    );

    // a started lane: a new head on its pull request queues nothing
    let s = start(Opts::default()).await;
    s.gh.lock().unwrap().prs = vec![pr_node(REPO, 9, "s1", "release/9", "main", "example-user")];
    s.gh.lock()
        .unwrap()
        .files
        .insert((REPO.into(), 9), bump_files());
    s.scan().await;
    let id = s.store().lanes(1).await.unwrap()[0].id;
    s.store().start(id, now()).await.unwrap();
    s.gh.lock().unwrap().prs = vec![pr_node(REPO, 9, "s2", "release/9", "main", "example-user")];
    let r = s.scan().await;
    assert_eq!((r.file_checks, r.queued, r.moved), (0, 0, 0));
    let l = s.store().get(id).await.unwrap().unwrap();
    assert_eq!((l.status.as_str(), l.head_sha.as_str()), ("running", "s1"));
}

// rivet: verifies REQ-LANE-002
#[tokio::test]
async fn the_cadence_thins_out_after_clean_lanes_and_records_skips() {
    let s = start(Opts::default()).await;
    let runner = s.tok("lane-runner", &["lanes:run"]);
    for pr in 1..=3 {
        run_lane(&s, &runner, REPO, pr, report(vec![])).await;
    }
    assert_eq!(s.store().streak(REPO).await.unwrap(), 3);
    // streak 3: every second candidate; the skipped one is recorded
    let mut g_prs = vec![];
    for n in [10u64, 11, 12] {
        g_prs.push(pr_node(
            REPO,
            n,
            &format!("c{n}"),
            "release/x",
            "main",
            "example-user",
        ));
        s.gh.lock()
            .unwrap()
            .files
            .insert((REPO.into(), n), bump_files());
    }
    s.gh.lock().unwrap().prs = vec![g_prs[0].clone()];
    assert_eq!(s.scan().await.skipped, 1);
    s.gh.lock().unwrap().prs = vec![g_prs[1].clone()];
    assert_eq!(s.scan().await.queued, 1);
    let statuses: Vec<String> = s
        .store()
        .lanes(10)
        .await
        .unwrap()
        .iter()
        .map(|l| l.status.clone())
        .collect();
    assert_eq!(&statuses[..2], ["queued", "skipped"]);

    // capped and read-only lanes neither extend nor end the streak
    let q = s.store().lanes(1).await.unwrap()[0].id;
    call(
        &s,
        &format!("/api/lanes/{q}/start"),
        Some(&runner),
        json!({}),
    )
    .await;
    let mut ro = report(vec![]);
    ro["executions"] = json!([]);
    let (c, v) = call(&s, &format!("/api/lanes/{q}/report"), Some(&runner), ro).await;
    assert_eq!((c, v["status"].as_str()), (200, Some("read-only")));
    assert_eq!(s.store().streak(REPO).await.unwrap(), 3);

    // an accepted finding resets the streak to 0: every candidate again
    let v = run_lane(
        &s,
        &runner,
        REPO,
        20,
        report(vec![finding("low", "minor", false)]),
    )
    .await;
    assert_eq!(s.store().streak(REPO).await.unwrap(), 4);
    s.assign("tool-session", &[REPO]).await;
    let sess = s.tok("tool-session", &["lanes:findings"]);
    let fid = v["findings"][0].as_i64().unwrap();
    let (c, _) = call(
        &s,
        "/api/agents/tool-session/findings/accept",
        Some(&sess),
        json!({"id": fid}),
    )
    .await;
    assert_eq!(c, 200);
    assert_eq!(s.store().streak(REPO).await.unwrap(), 0);
    s.gh.lock().unwrap().prs = vec![g_prs[2].clone()];
    assert_eq!(s.scan().await.queued, 1);
}

// ---------- the runner ----------

// rivet: verifies REQ-OWNERACT-032
#[tokio::test]
async fn a_review_queue_that_cannot_be_read_is_not_an_empty_one() {
    let s = start(Opts::default()).await;
    let runner = s.tok("lane-runner", &["lanes:run"]);
    let a = s.queue(REPO, 1).await;
    let pending = || get_as(&s, "/api/lanes/pending", Some(&runner));
    // planted: the lanes, then the findings the next lane probes again
    for table in ["lanes", "lane_findings"] {
        let away = format!("{table}_away");
        for (from, to, code) in [(table, away.as_str(), 503), (away.as_str(), table, 200)] {
            let sql = format!("ALTER TABLE {from} RENAME TO {to}");
            sqlx::query(sqlx::AssertSqlSafe(sql))
                .execute(&s.pool)
                .await
                .unwrap();
            let (c, v) = pending().await;
            assert_eq!(c, code, "{from} to {to}: {v}");
            if code == 200 {
                assert_eq!(v["lanes"][0]["id"].as_i64(), Some(a), "{v}");
            }
            // a lane that cannot be read is not a lane that does not exist
            if to == "lanes_away" {
                let start = format!("/api/lanes/{a}/start");
                let (c, v) = call(&s, &start, Some(&runner), json!({})).await;
                assert_eq!(c, 500, "{v}");
                let done = format!("/api/lanes/{a}/report");
                let (c, v) = call(&s, &done, Some(&runner), report(vec![])).await;
                assert_eq!(c, 500, "{v}");
            }
        }
    }
}

// rivet: verifies REQ-LANE-003
#[tokio::test]
async fn the_runner_polls_starts_and_reports_once() {
    let s = start(Opts::default()).await;
    let runner = s.tok("lane-runner", &["lanes:run"]);
    let other = s.tok(
        "lane-runner",
        &["alerts:triage", "agents:data", "lanes:findings"],
    );
    let a = s.queue(REPO, 1).await;
    let b = s.queue("example-org/other", 2).await;

    // planted: no token, and a token without lanes:run
    assert_eq!(get_as(&s, "/api/lanes/pending", None).await.0, 401);
    assert_eq!(get_as(&s, "/api/lanes/pending", Some(&other)).await.0, 403);
    assert_eq!(
        call(
            &s,
            &format!("/api/lanes/{a}/start"),
            Some(&other),
            json!({})
        )
        .await
        .0,
        403
    );
    assert_eq!(
        call(
            &s,
            &format!("/api/lanes/{a}/report"),
            Some(&other),
            report(vec![])
        )
        .await
        .0,
        403
    );
    assert_eq!(
        call(&s, &format!("/api/lanes/{a}/start"), None, json!({}))
            .await
            .0,
        401
    );

    let (c, v) = get_as(&s, "/api/lanes/pending", Some(&runner)).await;
    assert_eq!(c, 200);
    assert_eq!(v["schema"], "warte.lanes.v1");
    let l = &v["lanes"][0];
    assert_eq!(v["lanes"].as_array().unwrap().len(), 1, "at most one lane");
    assert_eq!(
        (l["id"].as_i64(), l["repo"].as_str()),
        (Some(a), Some(REPO))
    );
    assert_eq!(l["caps"], json!({"minutes": 45, "tokens": 400000}));
    assert!(
        s.store().last_poll().await.unwrap().is_some(),
        "the poll is the heartbeat"
    );

    assert_eq!(
        call(
            &s,
            &format!("/api/lanes/{a}/start"),
            Some(&runner),
            json!({})
        )
        .await
        .0,
        200
    );
    // nothing while one runs, and no second start
    let (_, v) = get_as(&s, "/api/lanes/pending", Some(&runner)).await;
    assert_eq!(v["lanes"], json!([]));
    assert_eq!(
        call(
            &s,
            &format!("/api/lanes/{b}/start"),
            Some(&runner),
            json!({})
        )
        .await
        .0,
        409
    );
    assert_eq!(
        call(
            &s,
            &format!("/api/lanes/{a}/start"),
            Some(&runner),
            json!({})
        )
        .await
        .0,
        409
    );

    // planted bad reports
    let mut unknown = report(vec![]);
    unknown["verdict"] = json!("fine");
    assert_eq!(
        call(
            &s,
            &format!("/api/lanes/{a}/report"),
            Some(&runner),
            unknown
        )
        .await
        .0,
        422
    );
    let mut deep = report(vec![finding("high", "x", false)]);
    deep["findings"][0]["cvss"] = json!(9.8);
    assert_eq!(
        call(&s, &format!("/api/lanes/{a}/report"), Some(&runner), deep)
            .await
            .0,
        422
    );
    let long = report(vec![finding("high", &"x".repeat(201), false)]);
    let (c, v) = call(&s, &format!("/api/lanes/{a}/report"), Some(&runner), long).await;
    assert_eq!(c, 422);
    assert!(v.as_str().unwrap().contains("summary"), "{v}");
    let mut sev = report(vec![finding("critical", "x", false)]);
    sev["model"] = json!("m");
    assert_eq!(
        call(&s, &format!("/api/lanes/{a}/report"), Some(&runner), sev)
            .await
            .0,
        422
    );
    assert_eq!(
        call(&s, "/api/lanes/999/report", Some(&runner), report(vec![]))
            .await
            .0,
        404
    );
    assert_eq!(
        call(
            &s,
            &format!("/api/lanes/{b}/report"),
            Some(&runner),
            report(vec![])
        )
        .await
        .0,
        409,
        "not started"
    );

    let (c, v) = call(
        &s,
        &format!("/api/lanes/{a}/report"),
        Some(&runner),
        report(vec![finding("high", "overflow", false)]),
    )
    .await;
    assert_eq!((c, v["status"].as_str()), (200, Some("done")), "{v}");
    assert_eq!(v["findings"].as_array().unwrap().len(), 1);
    // once
    assert_eq!(
        call(
            &s,
            &format!("/api/lanes/{a}/report"),
            Some(&runner),
            report(vec![])
        )
        .await
        .0,
        409
    );
    // the next queued lane is offered now
    let (_, v) = get_as(&s, "/api/lanes/pending", Some(&runner)).await;
    assert_eq!(v["lanes"][0]["id"].as_i64(), Some(b));
}

// rivet: verifies REQ-LANE-003
#[tokio::test]
async fn reports_end_read_only_or_capped_and_overdue_lanes_are_capped() {
    let s = start(Opts::default()).await;
    let runner = s.tok("lane-runner", &["lanes:run"]);
    // no execution: read-only
    let mut ro = report(vec![finding("medium", "looked only", false)]);
    ro["executions"] = json!([]);
    assert_eq!(
        run_lane(&s, &runner, REPO, 1, ro).await["status"],
        "read-only"
    );
    // over the token cap: capped, findings kept
    let mut big = report(vec![finding("high", "kept", false)]);
    big["tokens"] = json!(400_001);
    let v = run_lane(&s, &runner, REPO, 2, big).await;
    assert_eq!(
        (
            v["status"].as_str(),
            v["findings"].as_array().unwrap().len()
        ),
        (Some("capped"), 1)
    );
    let mut long = report(vec![]);
    long["minutes"] = json!(46);
    assert_eq!(
        run_lane(&s, &runner, REPO, 3, long).await["status"],
        "capped"
    );

    // running past max_minutes + 5: warte caps it; a late report is kept, still capped
    let id = s.queue(REPO, 4).await;
    call(
        &s,
        &format!("/api/lanes/{id}/start"),
        Some(&runner),
        json!({}),
    )
    .await;
    sqlx::query("UPDATE lanes SET started_at = ? WHERE id = ?")
        .bind(now() - 51 * 60)
        .bind(id)
        .execute(&s.pool)
        .await
        .unwrap();
    get_as(&s, "/api/lanes/pending", Some(&runner)).await;
    assert_eq!(s.store().get(id).await.unwrap().unwrap().status, "capped");
    let (c, v) = call(
        &s,
        &format!("/api/lanes/{id}/report"),
        Some(&runner),
        report(vec![finding("low", "late", false)]),
    )
    .await;
    assert_eq!((c, v["status"].as_str()), (200, Some("capped")));
    assert_eq!(
        call(
            &s,
            &format!("/api/lanes/{id}/report"),
            Some(&runner),
            report(vec![])
        )
        .await
        .0,
        409
    );
    // a lane started 49 minutes ago is not capped
    let id = s.queue(REPO, 5).await;
    call(
        &s,
        &format!("/api/lanes/{id}/start"),
        Some(&runner),
        json!({}),
    )
    .await;
    sqlx::query("UPDATE lanes SET started_at = ? WHERE id = ?")
        .bind(now() - 49 * 60)
        .bind(id)
        .execute(&s.pool)
        .await
        .unwrap();
    get_as(&s, "/api/lanes/pending", Some(&runner)).await;
    assert_eq!(s.store().get(id).await.unwrap().unwrap().status, "running");
    // rivet: verifies REQ-LANE-003
    // ...but past max_minutes by warte's clock its report ends it capped,
    // whatever minutes the runner claims, and its findings are stored
    let mut short = report(vec![finding("low", "kept although capped", false)]);
    short["minutes"] = json!(10);
    let (c, v) = call(&s, &format!("/api/lanes/{id}/report"), Some(&runner), short).await;
    assert_eq!(
        (
            c,
            v["status"].as_str(),
            v["findings"].as_array().map(Vec::len)
        ),
        (200, Some("capped"), Some(1)),
        "{v}"
    );
    assert_eq!(s.store().get(id).await.unwrap().unwrap().status, "capped");
}

fn saturated() -> warte::hub::model::Snapshot {
    use warte::hub::model::{PoolQueue, Queue, Runner, Snapshot};
    let mut pools = std::collections::BTreeMap::new();
    pools.insert(
        "rust-cpu".to_string(),
        PoolQueue {
            jobs_queued: 60,
            oldest_s: 1800,
            median_s: 600,
        },
    );
    let busy = |id| Runner {
        id,
        local_busy: true,
        gh_busy: Some(true),
        ..Default::default()
    };
    Snapshot {
        host: "ci-test".into(),
        taken_at: now(),
        runners: vec![busy(1), busy(2)],
        queue: Some(Queue {
            scanned_at: now(),
            jobs_queued: 60,
            pools,
            queued_complete: true,
            ..Default::default()
        }),
        ..Default::default()
    }
}

// rivet: verifies REQ-LANE-003
#[tokio::test]
async fn no_lane_is_offered_while_admission_is_not_open() {
    let s = start(Opts {
        snapshot: Some(saturated()),
        ..Default::default()
    })
    .await;
    let runner = s.tok("lane-runner", &["lanes:run"]);
    s.queue(REPO, 1).await;
    let (c, v) = get_as(&s, "/api/lanes/pending", Some(&runner)).await;
    assert_eq!((c, v["lanes"].clone()), (200, json!([])));
    // the same lane is offered on a fleet with room (no snapshot: never gates)
    let s = start(Opts::default()).await;
    s.queue(REPO, 1).await;
    let runner = s.tok("lane-runner", &["lanes:run"]);
    let (_, v) = get_as(&s, "/api/lanes/pending", Some(&runner)).await;
    assert_eq!(v["lanes"].as_array().unwrap().len(), 1);
}

// rivet: verifies REQ-LANE-003
#[tokio::test]
async fn without_lanes_the_routes_answer_404_and_lanes_need_the_app() {
    let dir = tempfile::tempdir().unwrap();
    let config = warte::Config {
        db_path: dir.path().join("state.db"),
        ca_cert_path: dir.path().join("ca.pem"),
        ca_key_path: dir.path().join("ca-key.pem"),
        ..Default::default()
    };
    let db = warte::db::Database::connect(&config.db_path).await.unwrap();
    let state = warte::server::build_state(config.clone(), db).unwrap();
    let t = state
        .tokens
        .issue_token("r", vec!["lanes:run".into()])
        .unwrap();
    let app = warte::server::build_router(state);
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", l.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    let r = client()
        .get(format!("{base}/api/lanes/pending"))
        .bearer_auth(&t)
        .send()
        .await
        .unwrap();
    assert_eq!(r.status().as_u16(), 404);
    let r = client()
        .post(format!("{base}/api/lanes/1/start"))
        .bearer_auth(&t)
        .send()
        .await
        .unwrap();
    assert_eq!(r.status().as_u16(), 404);
    // release admission answers open without [lanes] and without a ground station
    let a: Value = client()
        .get(format!("{base}/api/admission?repo=tool&kind=release"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(a["verdict"], "open");

    // [lanes] without [github_app] does not start
    let mut c = config.clone();
    c.db_path = dir.path().join("other.db");
    c.lanes = Some(lanes_cfg());
    let db = warte::db::Database::connect(&c.db_path).await.unwrap();
    let e = warte::server::build_state(c.clone(), db)
        .err()
        .unwrap()
        .to_string();
    assert!(e.contains("[lanes] needs [github_app]"), "{e}");
    // and an account without an installation does not either
    c.github_app = Some(app_config(dir.path(), "http://127.0.0.1:9"));
    c.lanes.as_mut().unwrap().accounts = vec!["example-elsewhere".into()];
    let db = warte::db::Database::connect(&c.db_path).await.unwrap();
    let e = warte::server::build_state(c, db).err().unwrap().to_string();
    assert!(e.contains("no installation for example-elsewhere"), "{e}");
}

// ---------- findings ----------

const FIX: &str = "f1f1f1f1f1f1f1f1f1f1f1f1f1f1f1f1f1f1f1f1";
const PRHEAD: &str = "a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0";
const RED: &str = "b1b1b1b1b1b1b1b1b1b1b1b1b1b1b1b1b1b1b1b1";
const NONTEST: &str = "c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1";
const UNRELATED: &str = "d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1";
// a failing test commit on the branch that the green head does not descend from
const SIDE: &str = "e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2";

fn a_run(repo: &str, conclusion: &str, branch: &str, sha: &str, at: &str) -> Value {
    json!({"conclusion": conclusion, "head_branch": branch, "head_sha": sha, "created_at": at,
           "repository": {"full_name": repo}})
}

/// Plant a fix on GitHub: FIX on main, red run 1 (test only), green run 2 at
/// the PR head squashed into FIX, and the bad runs the tests try.
fn plant_fix(g: &G) {
    let mut g = g.lock().unwrap();
    g.on_main.insert(FIX.into());
    g.descends.insert((RED.into(), PRHEAD.into()));
    g.descends.insert((RED.into(), FIX.into()));
    g.runs.insert(
        10,
        a_run(
            REPO,
            "failure",
            "fix/overflow",
            SIDE,
            "2026-12-01T10:00:00Z",
        ),
    );
    g.commits.insert(
        SIDE.into(),
        json!({"files": [{"filename": "tests/overflow.rs"}]}),
    );
    g.runs.insert(
        1,
        a_run(REPO, "failure", "fix/overflow", RED, "2026-12-01T10:00:00Z"),
    );
    g.runs.insert(
        2,
        a_run(
            REPO,
            "success",
            "fix/overflow",
            PRHEAD,
            "2026-12-01T11:00:00Z",
        ),
    );
    g.runs.insert(
        3,
        a_run(
            "example-org/other",
            "failure",
            "fix/overflow",
            RED,
            "2026-12-01T10:00:00Z",
        ),
    );
    g.runs.insert(
        4,
        a_run(
            REPO,
            "success",
            "fix/overflow",
            PRHEAD,
            "2026-12-01T09:00:00Z",
        ),
    );
    g.runs.insert(
        5,
        a_run(
            REPO,
            "failure",
            "fix/overflow",
            NONTEST,
            "2026-12-01T10:00:00Z",
        ),
    );
    g.runs.insert(
        6,
        a_run(
            REPO,
            "success",
            "other-branch",
            PRHEAD,
            "2026-12-01T11:00:00Z",
        ),
    );
    g.runs.insert(
        7,
        a_run(
            REPO,
            "success",
            "fix/overflow",
            UNRELATED,
            "2026-12-01T11:00:00Z",
        ),
    );
    g.runs.insert(
        8,
        a_run(REPO, "success", "fix/overflow", RED, "2026-12-01T10:30:00Z"),
    );
    g.commits.insert(
        RED.into(),
        json!({"files": [{"filename": "tests/overflow.rs"}]}),
    );
    g.commits.insert(
        NONTEST.into(),
        json!({"files": [{"filename": "src/parse.rs"}]}),
    );
    g.pulls_of
        .insert(FIX.into(), json!([{"number": 7, "head": {"sha": PRHEAD}}]));
}

fn fix(id: i64, commit: &str, red: u64, green: u64) -> Value {
    json!({"id": id, "commit": commit, "test": "tests/overflow.rs::repro", "red_run": red, "green_run": green})
}

// rivet: verifies REQ-LANE-004
#[tokio::test]
async fn a_fix_is_marked_only_on_evidence_github_confirms() {
    let s = start(Opts::default()).await;
    plant_fix(&s.gh);
    let runner = s.tok("lane-runner", &["lanes:run"]);
    let v = run_lane(
        &s,
        &runner,
        REPO,
        1,
        report(vec![finding("high", "overflow", false)]),
    )
    .await;
    let fid = v["findings"][0].as_i64().unwrap();
    s.assign("tool-session", &[REPO]).await;
    s.assign("other-session", &["example-org/other"]).await;
    let sess = s.tok("tool-session", &["lanes:findings"]);
    let other = s.tok("other-session", &["lanes:findings"]);
    let plain = s.tok("tool-session", &["agents:data", "github:token"]);
    let p = "/api/agents/tool-session/findings";

    // an open finding cannot be fixed; the wrong right, another agent's path
    // and a repository not assigned are refused
    assert_eq!(
        call(&s, &format!("{p}/fixed"), Some(&sess), fix(fid, FIX, 1, 2))
            .await
            .0,
        409
    );
    assert_eq!(
        call(&s, &format!("{p}/accept"), Some(&plain), json!({"id": fid}))
            .await
            .0,
        403
    );
    assert_eq!(
        call(&s, &format!("{p}/accept"), Some(&other), json!({"id": fid}))
            .await
            .0,
        403
    );
    // rivet: verifies REQ-LANE-004
    // another repository's finding and an unknown id answer the same 404,
    // which names no repository
    let (c, v) = call(
        &s,
        "/api/agents/other-session/findings/accept",
        Some(&other),
        json!({"id": fid}),
    )
    .await;
    let (c2, v2) = call(
        &s,
        "/api/agents/other-session/findings/accept",
        Some(&other),
        json!({"id": 999_999}),
    )
    .await;
    assert_eq!((c, &v), (404, &json!("no such finding")), "{v}");
    assert_eq!((c2, &v2), (c, &v));
    assert!(!v.to_string().contains("example-org"), "{v}");

    // rivet: verifies REQ-LANE-004
    // an --all (every repository of the account, read-only) grant confers no
    // lane rights: no listing, accepting or marking fixed
    let gs = warte::ghtoken::Store::new(s.pool.clone());
    s.assign("all-session", &["example-org/other"]).await;
    gs.set_grant("all-session", warte::ghtoken::Grant::ReadOnly, true)
        .await
        .unwrap();
    gs.set_all("all-session", "example-org", &["example-org".to_string()])
        .await
        .unwrap();
    assert!(gs.get("all-session").await.unwrap().unwrap().covers(REPO));
    let all = s.tok("all-session", &["lanes:findings"]);
    let ap = "/api/agents/all-session/findings";
    let (c, v) = call(&s, ap, Some(&all), json!({})).await;
    assert_eq!(
        (c, v["findings"].as_array().map(Vec::len)),
        (200, Some(0)),
        "{v}"
    );
    for (path, body) in [
        (format!("{ap}/accept"), json!({"id": fid})),
        (format!("{ap}/fixed"), fix(fid, FIX, 1, 2)),
    ] {
        assert_eq!(call(&s, &path, Some(&all), body).await.0, 404, "{path}");
    }
    assert_eq!(
        call(
            &s,
            &format!("{p}/accept"),
            Some(&sess),
            json!({"id": fid, "x": 1})
        )
        .await
        .0,
        422
    );
    let (c, v) = call(&s, &format!("{p}/accept"), Some(&sess), json!({"id": fid})).await;
    assert_eq!((c, v["status"].as_str()), (200, Some("accepted")), "{v}");
    assert_eq!(
        call(&s, &format!("{p}/accept"), Some(&sess), json!({"id": fid}))
            .await
            .0,
        409
    );

    // planted bad evidence, each refused with its reason
    let cases = [
        (fix(fid, &"e".repeat(40), 1, 2), "not on main"),
        (fix(fid, FIX, 3, 2), "red_run 3 is not a run of"),
        (fix(fid, FIX, 99, 2), "red_run 99 is not a run of"),
        (fix(fid, FIX, 5, 2), "changes no test path"),
        (fix(fid, FIX, 1, 4), "did not start after red_run"),
        (fix(fid, FIX, 1, 6), "head branch"),
        (fix(fid, FIX, 1, 7), "neither at"),
        (fix(fid, FIX, 2, 1), "did not conclude failure"),
        (fix(fid, FIX, 10, 2), "does not descend from red_run 10"),
    ];
    for (body, why) in cases {
        let (c, v) = call(&s, &format!("{p}/fixed"), Some(&sess), body).await;
        assert_eq!(c, 422, "{why}: {v}");
        assert!(v.as_str().unwrap().contains(why), "{why}: {v}");
    }
    let mut extra = fix(fid, FIX, 1, 2);
    extra["note"] = json!("trust me");
    assert_eq!(
        call(&s, &format!("{p}/fixed"), Some(&sess), extra).await.0,
        422
    );
    assert_eq!(
        call(
            &s,
            &format!("{p}/fixed"),
            Some(&sess),
            fix(fid, "abc", 1, 2)
        )
        .await
        .0,
        422
    );
    assert_eq!(s.store().finding(fid).await.unwrap().status, "accepted");

    // the squashed PR's head ran green after the red run: fixed
    let (c, v) = call(&s, &format!("{p}/fixed"), Some(&sess), fix(fid, FIX, 1, 2)).await;
    assert_eq!((c, v["status"].as_str()), (200, Some("fixed")), "{v}");
    let ev: Vec<String> = s
        .store()
        .events(fid)
        .await
        .unwrap()
        .into_iter()
        .map(|e| e.2)
        .collect();
    assert_eq!(ev, ["accepted", "fixed"]);
}

// rivet: verifies REQ-LANE-004
#[tokio::test]
async fn a_fixed_finding_found_again_or_not_red_then_green_reopens() {
    let s = start(Opts::default()).await;
    plant_fix(&s.gh);
    s.gh.lock().unwrap().runs.insert(
        9,
        a_run(REPO, "success", "fix/overflow", FIX, "2026-12-01T12:00:00Z"),
    );
    let runner = s.tok("lane-runner", &["lanes:run"]);
    s.assign("tool-session", &[REPO]).await;
    let sess = s.tok("tool-session", &["lanes:findings"]);
    let p = "/api/agents/tool-session/findings";
    let v = run_lane(
        &s,
        &runner,
        REPO,
        1,
        report(vec![
            finding("high", "overflow", false),
            finding("medium", "race", false),
        ]),
    )
    .await;
    let (a, b) = (
        v["findings"][0].as_i64().unwrap(),
        v["findings"][1].as_i64().unwrap(),
    );
    for id in [a, b] {
        call(&s, &format!("{p}/accept"), Some(&sess), json!({"id": id})).await;
    }
    // a green run at the fix itself counts too
    assert_eq!(
        call(&s, &format!("{p}/fixed"), Some(&sess), fix(a, FIX, 1, 9))
            .await
            .0,
        200
    );
    assert_eq!(
        call(&s, &format!("{p}/fixed"), Some(&sess), fix(b, FIX, 1, 2))
            .await
            .0,
        200
    );

    // the next lane is told to probe both again
    let id = s.queue(REPO, 2).await;
    let (_, v) = get_as(&s, "/api/lanes/pending", Some(&runner)).await;
    let rc: Vec<i64> = v["lanes"][0]["recheck"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["finding_id"].as_i64().unwrap())
        .collect();
    assert_eq!(rc, [a, b]);
    call(
        &s,
        &format!("/api/lanes/{id}/start"),
        Some(&runner),
        json!({}),
    )
    .await;
    // it finds `a` again and `b`'s test was not red then green
    let mut r = report(vec![finding("high", "overflow", false)]);
    r["rechecks"] = json!([{"finding_id": b, "red_then_green": false}, {"finding_id": a, "red_then_green": true}]);
    let (c, v) = call(&s, &format!("/api/lanes/{id}/report"), Some(&runner), r).await;
    assert_eq!(c, 200, "{v}");
    assert_eq!(v["findings"], json!([]), "found again is no new finding");
    let mut re: Vec<i64> = v["reopened"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| x.as_i64().unwrap())
        .collect();
    re.sort();
    assert_eq!(re, [a, b]);
    for id in [a, b] {
        let f = s.store().finding(id).await.unwrap();
        assert_eq!((f.status.as_str(), f.reopened), ("accepted", 1));
    }
}

// rivet: verifies REQ-LANE-004
#[tokio::test]
async fn only_the_owner_rejects_or_closes_and_the_owner_may_accept_and_fix() {
    let s = start(Opts {
        auth: true,
        ..Default::default()
    })
    .await;
    plant_fix(&s.gh);
    let runner = s.tok("lane-runner", &["lanes:run"]);
    let v = run_lane(
        &s,
        &runner,
        REPO,
        1,
        report(vec![
            finding("high", "a", false),
            finding("high", "b", false),
            finding("low", "c", false),
        ]),
    )
    .await;
    let ids: Vec<i64> = v["findings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| x.as_i64().unwrap())
        .collect();
    let member = sign_in(&s, "member").await;
    let owner = sign_in(&s, "owner").await;

    // planted: a member, no session, a session without CSRF
    assert_eq!(
        owner_post(
            &s,
            "/api/lanes/findings/reject",
            &member,
            json!({"id": ids[0]})
        )
        .await
        .0,
        403
    );
    assert_eq!(
        owner_post(
            &s,
            "/api/lanes/findings/close",
            &member,
            json!({"id": ids[0]})
        )
        .await
        .0,
        403
    );
    assert_eq!(
        call(
            &s,
            "/api/lanes/findings/reject",
            None,
            json!({"id": ids[0]})
        )
        .await
        .0,
        401
    );
    let no_csrf = (owner.0.clone(), "wrong".to_string());
    assert_eq!(
        owner_post(
            &s,
            "/api/lanes/findings/reject",
            &no_csrf,
            json!({"id": ids[0]})
        )
        .await
        .0,
        403
    );
    // a lane token is no owner
    assert_eq!(
        call(
            &s,
            "/api/lanes/findings/reject",
            Some(&runner),
            json!({"id": ids[0]})
        )
        .await
        .0,
        401
    );

    let (c, v) = owner_post(
        &s,
        "/api/lanes/findings/reject",
        &owner,
        json!({"id": ids[0]}),
    )
    .await;
    assert_eq!((c, v["status"].as_str()), (200, Some("rejected")));
    let (c, v) = owner_post(
        &s,
        "/api/lanes/findings/close",
        &owner,
        json!({"id": ids[2]}),
    )
    .await;
    assert_eq!((c, v["status"].as_str()), (200, Some("closed")));
    assert_eq!(
        owner_post(
            &s,
            "/api/lanes/findings/accept",
            &owner,
            json!({"id": ids[0]})
        )
        .await
        .0,
        409
    );
    let (c, _) = owner_post(
        &s,
        "/api/lanes/findings/accept",
        &owner,
        json!({"id": ids[1]}),
    )
    .await;
    assert_eq!(c, 200);
    let (c, _) = owner_post(
        &s,
        "/api/lanes/findings/fixed",
        &owner,
        fix(ids[1], FIX, 3, 2),
    )
    .await;
    assert_eq!(c, 422);
    let (c, v) = owner_post(
        &s,
        "/api/lanes/findings/fixed",
        &owner,
        fix(ids[1], FIX, 1, 2),
    )
    .await;
    assert_eq!((c, v["status"].as_str()), (200, Some("fixed")), "{v}");
    let ev = s.store().events(ids[0]).await.unwrap();
    assert!(ev[0].3.starts_with("owner "), "{ev:?}");
}

// ---------- blocking and confidentiality ----------

async fn admission(s: &S, repo: &str) -> Value {
    get_as(s, &format!("/api/admission?repo={repo}&kind=release"), None)
        .await
        .1
}

// rivet: verifies REQ-LANE-005
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_accepted_high_finding_past_the_shadow_holds_releases_only() {
    let s = start(Opts::default()).await;
    let runner = s.tok("lane-runner", &["lanes:run"]);
    s.assign("tool-session", &[REPO]).await;
    let sess = s.tok("tool-session", &["lanes:findings"]);
    let accept = |id: i64| {
        call(
            &s,
            "/api/agents/tool-session/findings/accept",
            Some(&sess),
            json!({"id": id}),
        )
    };

    // the first four lanes ending done or capped block nothing (a read-only
    // one among them is no lane of the four)
    let v = run_lane(
        &s,
        &runner,
        REPO,
        1,
        report(vec![finding("high", "shadowed", false)]),
    )
    .await;
    accept(v["findings"][0].as_i64().unwrap()).await;
    let mut ro = report(vec![]);
    ro["executions"] = json!([]);
    run_lane(&s, &runner, REPO, 2, ro).await;
    for pr in 3..=5 {
        run_lane(&s, &runner, REPO, pr, report(vec![])).await;
    }
    assert_eq!(admission(&s, "tool").await["verdict"], "open");

    // the fifth: an accepted high finding holds, a medium one does not
    let v = run_lane(
        &s,
        &runner,
        REPO,
        6,
        report(vec![
            finding("medium", "meh", false),
            finding("high", SECRET, true),
        ]),
    )
    .await;
    let (med, high) = (
        v["findings"][0].as_i64().unwrap(),
        v["findings"][1].as_i64().unwrap(),
    );
    accept(med).await;
    assert_eq!(
        admission(&s, "tool").await["verdict"],
        "open",
        "open until accepted"
    );
    accept(high).await;
    let a = admission(&s, "tool").await;
    assert_eq!(a["verdict"], "hold");
    assert_eq!(a["reason"], "open adversarial finding");
    assert!(!a.to_string().contains(SECRET) && !a.to_string().contains("memory"));
    // another repository and the other kinds are unaffected
    assert_eq!(admission(&s, "other").await["verdict"], "open");
    let (c, _) = get_as(&s, "/api/admission?repo=tool&kind=feature", None).await;
    assert_eq!(c, 503, "feature still asks the ground station");

    // the session sees it in full, through `warte agent findings list`
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_warte"))
        .args([
            "agent", "findings", "list", "--url", &s.base, "--token", &sess,
        ])
        .env_remove("PULSEENGINE_WARTE_TOKEN")
        .env_remove("WARTE_TOKEN_FILE")
        .env_remove("HTTP_PROXY")
        .env_remove("http_proxy")
        .env_remove("ALL_PROXY")
        .env_remove("all_proxy")
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        text.contains(SECRET) && text.contains("blocks releases"),
        "{text}"
    );

    // fixed (or closed) no longer holds
    plant_fix(&s.gh);
    let (c, _) = call(
        &s,
        "/api/agents/tool-session/findings/fixed",
        Some(&sess),
        fix(high, FIX, 1, 2),
    )
    .await;
    assert_eq!(c, 200);
    assert_eq!(admission(&s, "tool").await["verdict"], "open");
}

// rivet: verifies REQ-LANE-005
#[tokio::test]
async fn confidential_findings_reach_only_the_owner_and_the_repos_session() {
    let s = start(Opts {
        auth: true,
        ..Default::default()
    })
    .await;
    let runner = s.tok("lane-runner", &["lanes:run"]);
    run_lane(
        &s,
        &runner,
        REPO,
        1,
        report(vec![
            finding("high", SECRET, true),
            finding("low", "public one", false),
        ]),
    )
    .await;
    // unauthenticated: nothing
    let (c, v) = get_as(&s, "/api/lanes", None).await;
    assert_eq!(c, 401);
    assert!(!v.to_string().contains(SECRET));
    // the runner's token reads no findings list
    let (c, v) = get_as(&s, "/api/lanes", Some(&runner)).await;
    assert_eq!(c, 403);
    assert!(!v.to_string().contains(SECRET));
    // a member reads no list of findings
    let member = sign_in(&s, "member").await;
    let (c, v) = send(
        client()
            .get(format!("{}/api/lanes", s.base))
            .header("Cookie", &member.0),
    )
    .await;
    assert_eq!(c, 403);
    let text = v.to_string();
    assert!(!text.contains(SECRET), "{text}");
    assert!(!text.contains("public one"), "{text}");
    // the owner sees it whole
    let owner = sign_in(&s, "owner").await;
    let (_, v) = send(
        client()
            .get(format!("{}/api/lanes", s.base))
            .header("Cookie", &owner.0),
    )
    .await;
    assert!(v.to_string().contains(SECRET));
    // another repository's session does not list it
    s.assign("other-session", &["example-org/other"]).await;
    let other = s.tok("other-session", &["lanes:findings"]);
    let (_, v) = call(
        &s,
        "/api/agents/other-session/findings",
        Some(&other),
        json!({}),
    )
    .await;
    assert_eq!(v["findings"], json!([]));
    // and the admission answer is the same words whatever the finding says
    let id = s
        .store()
        .findings(None, 10)
        .await
        .unwrap()
        .iter()
        .find(|f| f.confidential)
        .unwrap()
        .id;
    let owner_s = owner.clone();
    owner_post(
        &s,
        "/api/lanes/findings/accept",
        &owner_s,
        json!({"id": id}),
    )
    .await;
    let shadow_off = Store::new(s.pool.clone(), 0);
    assert!(shadow_off.release_blocked("tool").await);
    assert_eq!(
        admission(&s, "tool").await["reason"],
        "no open adversarial finding",
        "still in the shadow"
    );

    // rivet: verifies REQ-LANE-005
    // fixed findings go back to the runner to recheck; a confidential one
    // carries what identifies the fix, never its summary or repro
    sqlx::query(
        "UPDATE lane_findings SET status = 'fixed', fix_commit = ?, fix_test = 'tests/overflow.rs::repro', fixed_at = ?",
    )
    .bind(FIX)
    .bind(now())
    .execute(&s.pool)
    .await
    .unwrap();
    s.queue(REPO, 2).await;
    let (c, v) = get_as(&s, "/api/lanes/pending", Some(&runner)).await;
    assert_eq!(c, 200, "{v}");
    let rc = v["lanes"][0]["recheck"].as_array().unwrap().clone();
    assert_eq!(rc.len(), 2, "{v}");
    let conf = rc.iter().find(|r| r["finding_id"] == id).unwrap();
    let mut keys: Vec<&str> = conf
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    keys.sort();
    assert_eq!(
        keys,
        [
            "class",
            "commit",
            "confidential",
            "finding_id",
            "severity",
            "test"
        ]
    );
    assert!(!v.to_string().contains(SECRET), "{v}");
    let open = rc.iter().find(|r| r["finding_id"] != id).unwrap();
    assert_eq!(open["summary"], "public one");

    // rivet: verifies REQ-LANE-005
    // a database error holds releases (fails closed), with the same words
    sqlx::query("DROP TABLE lane_findings")
        .execute(&s.pool)
        .await
        .unwrap();
    let v = admission(&s, "tool").await;
    assert_eq!(
        (v["verdict"].as_str(), v["reason"].as_str()),
        (Some("hold"), Some("open adversarial finding")),
        "{v}"
    );
}

// rivet: verifies REQ-LANE-001
#[tokio::test]
async fn repository_names_are_lowercased_once_and_a_head_is_recorded_before_its_files_are_read() {
    let s = start(Opts::default()).await;
    {
        let mut g = s.gh.lock().unwrap();
        // GitHub answers in its own case; warte keeps lowercase owner/name
        g.prs = vec![
            pr_node(
                "Example-Org/Tool",
                1,
                "a1",
                "release/1.1",
                "main",
                "example-user",
            ),
            pr_node(
                "Example-Org/Docs-Only",
                6,
                "f1",
                "release/2",
                "main",
                "example-user",
            ),
        ];
        g.files.insert((REPO.into(), 1), bump_files());
        g.files
            .insert(("example-org/docs-only".into(), 6), bump_files());
    }
    // the head cannot be recorded: its files are not read this scan
    sqlx::query(
        "CREATE TRIGGER no_heads BEFORE INSERT ON lane_heads BEGIN SELECT RAISE(ABORT, 'planted'); END",
    )
    .execute(&s.pool)
    .await
    .unwrap();
    let r = s.scan().await;
    assert_eq!((r.file_checks, r.deferred, r.queued), (0, 1, 0), "{r:?}");
    assert_eq!(s.gh.lock().unwrap().file_calls, 0);
    sqlx::query("DROP TRIGGER no_heads")
        .execute(&s.pool)
        .await
        .unwrap();
    let r = s.scan().await;
    assert!(r.errors.is_empty(), "{:?}", r.errors);
    // the skipped repository is matched after lowercasing; the head was
    // recorded (and counted) before the one files call
    assert_eq!((r.file_checks, r.queued), (1, 1), "{r:?}");
    assert_eq!(s.gh.lock().unwrap().file_calls, 1);
    assert!(s.store().head_checked(REPO, "a1").await.unwrap());
    assert_eq!(s.store().checks_last_hour(now()).await, 1);
    let lanes = s.store().lanes(10).await.unwrap();
    assert_eq!(lanes[0].repo, REPO);
}

// rivet: verifies REQ-LANE-004
#[tokio::test]
async fn fix_verifications_are_limited_fleet_wide_before_any_github_call() {
    let s = start(Opts::default()).await;
    plant_fix(&s.gh);
    let runner = s.tok("lane-runner", &["lanes:run"]);
    let v = run_lane(
        &s,
        &runner,
        REPO,
        1,
        report(vec![finding("high", "overflow", false)]),
    )
    .await;
    let fid = v["findings"][0].as_i64().unwrap();
    s.assign("tool-session", &[REPO]).await;
    let sess = s.tok("tool-session", &["lanes:findings"]);
    let p = "/api/agents/tool-session/findings/fixed";
    let st = s.store();
    for _ in 0..warte::lanes::MAX_FIX_CHECKS_PER_HOUR - 1 {
        st.fix_attempt(now()).await.unwrap();
    }
    // a refused attempt (the finding is still open) counts too
    assert_eq!(call(&s, p, Some(&sess), fix(fid, FIX, 1, 2)).await.0, 409);
    call(
        &s,
        "/api/agents/tool-session/findings/accept",
        Some(&sess),
        json!({"id": fid}),
    )
    .await;
    let before = s.gh.lock().unwrap().compares;
    let r = client()
        .post(format!("{}{p}", s.base))
        .bearer_auth(&sess)
        .json(&fix(fid, FIX, 1, 2))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status().as_u16(), 429);
    let wait: i64 = r.headers()["retry-after"]
        .to_str()
        .unwrap()
        .parse()
        .unwrap();
    assert!((1..=3600).contains(&wait), "{wait}");
    let text = r.text().await.unwrap();
    assert!(text.contains("try again in"), "{text}");
    assert_eq!(s.gh.lock().unwrap().compares, before, "no GitHub call");
    assert_eq!(st.finding(fid).await.unwrap().status, "accepted");
}

/// A signed-in page partial as text.
async fn partial(s: &S, path: &str, session: &(String, String)) -> String {
    client()
        .get(format!("{}{path}", s.base))
        .header("Cookie", &session.0)
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap()
}

// rivet: verifies REQ-LANE-006
#[tokio::test]
async fn my_actions_lists_findings_to_decide_and_those_holding_a_release_with_owner_buttons() {
    let s = start(Opts {
        auth: true,
        lanes: Some(LanesConfig {
            shadow_lanes: 0,
            ..lanes_cfg()
        }),
        ..Default::default()
    })
    .await;
    let runner = s.tok("lane-runner", &["lanes:run"]);
    let v = run_lane(
        &s,
        &runner,
        REPO,
        1,
        report(vec![
            finding("high", SECRET, true),
            finding("low", "public one", false),
        ]),
    )
    .await;
    let (conf, open) = (
        v["findings"][0].as_i64().unwrap(),
        v["findings"][1].as_i64().unwrap(),
    );
    let owner = sign_in(&s, "owner").await;
    let member = sign_in(&s, "member").await;
    let p = "/api/dashboard/owner-actions-partial";

    // both open: P2 chores to decide, with Accept and Reject for the owner
    let html = partial(&s, p, &owner).await;
    assert!(
        html.contains(&format!(
            "accept or reject adversarial finding {open} on {REPO}"
        )),
        "{html}"
    );
    assert!(html.contains("P2: a finding to decide"), "{html}");
    assert!(html.contains(&format!(
        r#"data-lane-action="accept" data-finding="{conf}""#
    )));
    assert!(html.contains(&format!(
        r#"data-lane-action="reject" data-finding="{open}""#
    )));
    assert!(html.contains("api/lanes/findings/"), "the owner's script");
    assert!(html.contains("public one"));
    // no confidential text in My actions, even for the owner
    assert!(!html.contains(SECRET), "{html}");
    assert!(html.contains("high confidential finding"));
    // a member sees neither the chores nor the buttons nor the script
    let html = partial(&s, p, &member).await;
    assert!(html.contains("Only the owner sees this."), "{html}");
    assert!(!html.contains("accept or reject adversarial finding"));
    assert!(!html.contains("data-lane-action"), "{html}");
    assert!(!html.contains("api/lanes/findings/"));
    assert!(!html.contains(SECRET));
    let (_, j) = get_as(&s, "/api/owner-actions", None).await;
    assert!(!j.to_string().contains(SECRET));

    // what the buttons post: the owner accepts the high one, which then holds
    // the release as a P1 chore with Close; the open low one is rejected
    let (c, v) = owner_post(
        &s,
        "/api/lanes/findings/accept",
        &owner,
        json!({"id": conf}),
    )
    .await;
    assert_eq!(c, 200, "{v}");
    let (c, v) = owner_post(
        &s,
        "/api/lanes/findings/reject",
        &owner,
        json!({"id": open}),
    )
    .await;
    assert_eq!(c, 200, "{v}");
    let html = partial(&s, p, &owner).await;
    assert!(
        html.contains(&format!(
            "fix or close adversarial finding {conf} on {REPO}"
        )),
        "{html}"
    );
    assert!(
        html.contains("P1: holds releases of example-org/tool"),
        "{html}"
    );
    assert!(html.contains(&format!(
        r#"data-lane-action="close" data-finding="{conf}""#
    )));
    assert!(
        !html.contains(&format!("adversarial finding {open} ")),
        "rejected: gone"
    );
    assert!(!html.contains(SECRET));
    assert_eq!(admission(&s, "tool").await["verdict"], "hold");
    let (c, v) = owner_post(&s, "/api/lanes/findings/close", &owner, json!({"id": conf})).await;
    assert_eq!(c, 200, "{v}");
    assert!(!partial(&s, p, &owner).await.contains("adversarial finding"));
    assert_eq!(admission(&s, "tool").await["verdict"], "open");
}

// rivet: verifies REQ-LANE-006
#[tokio::test]
async fn the_costs_view_shows_each_repositorys_lanes_tokens_and_cadence() {
    let s = start(Opts {
        auth: true,
        ..Default::default()
    })
    .await;
    let runner = s.tok("lane-runner", &["lanes:run"]);
    let owner = sign_in(&s, "owner").await;
    let p = "/api/dashboard/costs-partial";
    assert!(partial(&s, p, &owner).await.contains("No lane has run yet"));
    // three clean lanes of 1,000 tokens each on one repository
    for pr in 1..=3 {
        run_lane(&s, &runner, REPO, pr, report(vec![])).await;
    }
    let html = partial(&s, p, &owner).await;
    for want in [
        "Adversarial lanes",
        REPO,
        "3,000",
        "no accepted finding yet",
        "<td>every 2nd candidate</td>",
    ] {
        assert!(html.contains(want), "{want}: {html}");
    }
    // a fourth lane with a finding the owner accepts: 4,000 tokens per accepted
    // finding, the streak back to 0 and the cadence to every candidate
    let v = run_lane(
        &s,
        &runner,
        REPO,
        4,
        report(vec![finding("medium", "real", false)]),
    )
    .await;
    let id = v["findings"][0].as_i64().unwrap();
    owner_post(&s, "/api/lanes/findings/accept", &owner, json!({"id": id})).await;
    let html = partial(&s, p, &owner).await;
    // the tokens and the tokens per accepted finding
    assert_eq!(
        html.matches(r#"<td class="n">4,000</td>"#).count(),
        2,
        "{html}"
    );
    assert!(html.contains("<td>every candidate</td>"), "{html}");
    // signed in only: without a login the partial says how to sign in
    let anon = client()
        .get(format!("{}{p}", s.base))
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(anon.contains("Sign in") && !anon.contains(REPO), "{anon}");
}

// rivet: verifies REQ-LANE-007
#[tokio::test]
async fn the_kill_criteria_count_a_rolling_four_weeks_and_post_once_per_window_with_numbers_only() {
    let s = start(Opts {
        auth: true,
        ..Default::default()
    })
    .await;
    let runner = s.tok("lane-runner", &["lanes:run"]);
    let store = s.store();
    let count = || async {
        sqlx::query_as::<_, (i64,)>(
            "SELECT COUNT(*) FROM agent_data WHERE data_type = 'notice.v1' AND content LIKE '%warte-lanes-kill-%'",
        )
        .fetch_one(&s.pool)
        .await
        .unwrap()
        .0
    };
    // 12 lanes, one finding accepted; the first is back-dated below, so the
    // rolling 4 weeks hold 11 (1 per 11: fewer than 1 per 10)
    let v = run_lane(
        &s,
        &runner,
        REPO,
        1,
        report(vec![finding("high", SECRET, true)]),
    )
    .await;
    let id = v["findings"][0].as_i64().unwrap();
    for pr in 2..=12 {
        run_lane(&s, &runner, REPO, pr, report(vec![])).await;
    }
    s.store()
        .transition(id, warte::lanes::Action::Accept, "test", None, now())
        .await
        .unwrap();
    // before 4 weeks: nothing
    warte::lanes::kill::check(&s.state, &store, now()).await;
    assert_eq!(count().await, 0);
    // the first lane ended 29 days ago: one decision, once for the window
    sqlx::query("UPDATE lanes SET ended_at = ? WHERE pr = 1")
        .bind(now() - 29 * 86_400)
        .execute(&s.pool)
        .await
        .unwrap();
    warte::lanes::kill::check(&s.state, &store, now()).await;
    warte::lanes::kill::check(&s.state, &store, now()).await;
    assert_eq!(count().await, 1);
    let (content,): (String,) = sqlx::query_as(
        "SELECT content FROM agent_data WHERE data_type = 'notice.v1' AND content LIKE '%warte-lanes-kill-%'",
    )
    .fetch_one(&s.pool)
    .await
    .unwrap();
    assert!(!content.contains(SECRET), "{content}");
    assert!(
        content.contains("1 accepted findings in 11 lanes"),
        "{content}"
    );
    assert!(content.contains("warte-lanes-kill-1"));
    // the owner sees it as a decision in My actions
    let owner = sign_in(&s, "owner").await;
    let html = partial(&s, "/api/dashboard/owner-actions-partial", &owner).await;
    assert!(html.contains("the 4-week kill criteria tripped"), "{html}");
    // the numbers are a rolling 4 weeks: 29 days on, no lane ended in the
    // window, so nothing trips although everything since the first lane would
    warte::lanes::kill::check(&s.state, &store, now() + 29 * 86_400).await;
    assert_eq!(count().await, 1);
    // lanes and the acceptance inside the next window trip it, once
    let later = now() + 50 * 86_400;
    sqlx::query("UPDATE lanes SET ended_at = ? WHERE pr >= 2")
        .bind(later)
        .execute(&s.pool)
        .await
        .unwrap();
    sqlx::query("UPDATE lane_findings SET accepted_at = ?")
        .bind(later)
        .execute(&s.pool)
        .await
        .unwrap();
    warte::lanes::kill::check(&s.state, &store, now() + 57 * 86_400).await;
    warte::lanes::kill::check(&s.state, &store, now() + 57 * 86_400).await;
    assert_eq!(count().await, 2);
}
