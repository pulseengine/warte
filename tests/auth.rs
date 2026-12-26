//! Login through an OIDC provider (DD-AUTH-001, REQ-AUTH-001..003), against a
//! mock Zitadel that signs with a test-only RSA key (tests/fixtures).

use axum::{
    extract::{Form, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::{get, post},
    Router,
};
use base64::engine::general_purpose::URL_SAFE_NO_PAD as B64;
use base64::Engine as _;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use warte::hub::now;
use warte::login::{class_of, AuthConfig, Class};

mod marked;

const PROJECT: &str = "proj123";
const CLIENT: &str = "client456";

fn rsa() -> ring::signature::RsaKeyPair {
    ring::signature::RsaKeyPair::from_pkcs8(include_bytes!("fixtures/oidc-test-rsa.pk8")).unwrap()
}

fn sign(header: Value, claims: Value) -> String {
    let h = B64.encode(header.to_string());
    let c = B64.encode(claims.to_string());
    let msg = format!("{h}.{c}");
    let kp = rsa();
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

fn claims(iss: &str, role: Option<&str>) -> Value {
    let mut c = json!({"iss": iss, "sub": "u1", "aud": [CLIENT, PROJECT], "exp": now() + 600,
                       "iat": now(), "preferred_username": "owner"});
    if let Some(r) = role {
        c[format!("urn:zitadel:iam:org:project:{PROJECT}:roles")] = json!({ r: {"org1": "home"} });
    }
    c
}

fn rs256() -> Value {
    json!({"alg": "RS256", "kid": "k1", "typ": "JWT"})
}

#[derive(Clone, Default)]
struct Idp {
    base: Arc<Mutex<String>>,
    /// challenge and nonce per code, as the authorize step recorded them
    codes: Arc<Mutex<HashMap<String, (String, String)>>>,
    wrong_nonce: Arc<Mutex<bool>>,
    /// The subject the next id token names; empty: "u1".
    sub: Arc<Mutex<String>>,
    /// The role the next id token carries; empty: "owner", "none": no role.
    role: Arc<Mutex<String>>,
}

async fn discovery(State(i): State<Idp>) -> Response {
    let b = i.base.lock().unwrap().clone();
    axum::Json(
        json!({"issuer": b, "authorization_endpoint": format!("{b}/authorize"),
        "token_endpoint": format!("{b}/token"), "jwks_uri": format!("{b}/jwks"),
        "end_session_endpoint": format!("{b}/end")}),
    )
    .into_response()
}

async fn jwks() -> Response {
    let pk = ring::rsa::PublicKeyComponents::<Vec<u8>>::from(rsa().public());
    axum::Json(
        json!({"keys": [{"kty": "RSA", "kid": "k1", "alg": "RS256", "use": "sig",
        "n": B64.encode(&pk.n), "e": B64.encode(&pk.e)}]}),
    )
    .into_response()
}

async fn token(State(i): State<Idp>, Form(f): Form<HashMap<String, String>>) -> Response {
    use sha2::Digest;
    let code = f.get("code").cloned().unwrap_or_default();
    let Some((challenge, nonce)) = i.codes.lock().unwrap().remove(&code) else {
        return (StatusCode::BAD_REQUEST, "bad code").into_response();
    };
    let v = f.get("code_verifier").cloned().unwrap_or_default();
    if B64.encode(sha2::Sha256::digest(v.as_bytes())) != challenge {
        return (StatusCode::BAD_REQUEST, "PKCE verifier does not match").into_response();
    }
    if f.get("client_id").map(String::as_str) != Some(CLIENT)
        || f.get("grant_type").map(String::as_str) != Some("authorization_code")
    {
        return (StatusCode::BAD_REQUEST, "bad client").into_response();
    }
    let b = i.base.lock().unwrap().clone();
    let role = i.role.lock().unwrap().clone();
    let mut c = claims(
        &b,
        match role.as_str() {
            "" => Some("owner"),
            "none" => None,
            r => Some(r),
        },
    );
    let sub = i.sub.lock().unwrap().clone();
    if !sub.is_empty() {
        c["sub"] = sub.into();
    }
    c["nonce"] = if *i.wrong_nonce.lock().unwrap() {
        "other".into()
    } else {
        nonce.into()
    };
    axum::Json(json!({"id_token": sign(rs256(), c), "access_token": "x", "token_type": "Bearer"}))
        .into_response()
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

struct Server {
    _dir: tempfile::TempDir,
    base: String,
    agent: String,
    briefing_job: String,
    /// "a1" with agents:read and the agent rights; "a2" the same; "ops"
    /// with agents:read and agents:any.
    reader: String,
    reader2: String,
    reader_any: String,
    /// "a1" with agents:read, working for the login subject "u1" (`--owner u1`).
    owned_by_u1: String,
    /// "ops" with architecture:read only.
    arch_reader: String,
    /// "seam-job" with reports:write:seam-check only.
    reporter: String,
    /// "triage-runner" with alerts:triage only.
    triager: String,
    /// "coord" with the agent rights and decisions:record (REQ-DECIDE-005).
    recorder: String,
}

impl Server {
    /// A server started elsewhere, without tokens.
    fn at(dir: tempfile::TempDir, base: String) -> Server {
        let none = String::new;
        Server {
            _dir: dir,
            base,
            agent: none(),
            briefing_job: none(),
            reader: none(),
            reader2: none(),
            reader_any: none(),
            owned_by_u1: none(),
            arch_reader: none(),
            reporter: none(),
            triager: none(),
            recorder: none(),
        }
    }

    /// The CSRF token of a session, made with this server's own key.
    fn csrf_token(&self, session: &str) -> String {
        let session = session.trim_start_matches("warte_session=");
        self.tokens().csrf_token(session)
    }

    /// An agent's token with these rights, made with this server's own key.
    fn token(&self, agent: &str, rights: &[&str]) -> String {
        let rights = rights.iter().map(|r| r.to_string()).collect();
        self.tokens().issue_token(agent, rights).unwrap()
    }

    fn tokens(&self) -> warte::auth::TokenManager {
        let seed = warte::auth::load_or_create_seed(&self._dir.path().join("token-seed")).unwrap();
        warte::auth::TokenManager::from_seed(&seed, 24)
    }
}

async fn serve(auth: Option<AuthConfig>) -> Server {
    serve_with(auth, false).await
}

/// With `requeue_stopped`, a ground station whose re-queue offers for
/// "relay" are stopped (REQ-QUEUE-004).
async fn serve_with(auth: Option<AuthConfig>, requeue_stopped: bool) -> Server {
    serve_queue(auth, requeue_stopped, None).await
}

/// With `queue`, a scanned queue holding that one pull request, waiting for
/// the owner's review, and a scanned Outside list from the same account.
/// A recorded file of the way page: its checksum and its content.
const WAY_FILE: (&str, &[u8]) = (
    "7282af2f40b88bf22bb370b12565f2820724369daf157816aa3ceaf13cddf932",
    b"\x89PNG private-way-file",
);

async fn serve_queue(
    auth: Option<AuthConfig>,
    requeue_stopped: bool,
    queue: Option<warte::reviews::Pr>,
) -> Server {
    serve_config(auth, requeue_stopped, queue, |_| {}).await
}

/// With `[lanes]`, the `[github_app]` it needs, and `[workflow_push]`; no
/// GitHub answers.
async fn serve_all(auth: Option<AuthConfig>) -> Server {
    // a COSE ES256 key; no test signs with it
    let mut key = vec![0xa5, 0x01, 0x02, 0x03, 0x26, 0x20, 0x01, 0x21, 0x58, 0x20];
    key.extend([1; 32]);
    key.extend([0x22, 0x58, 0x20]);
    key.extend([2; 32]);
    let push = format!(
        "app_id = 99\napp_slug = \"example-push\"\nkey_path = \"/nonexistent/push.pem\"\napi_base = \"http://127.0.0.1:9\"\nowner_login = \"example-user\"\nhelper_agent = \"push-helper\"\nrp_id = \"tower.example\"\norigin = \"https://tower.example\"\nallowed_signers = \"/nonexistent/signers\"\n[[installation]]\naccount = \"example-org\"\ninstallation_id = 5\n[[approver]]\nid = \"cGhvbmU\"\npublic_key = \"{}\"\nlabel = \"phone passkey\"\n",
        B64.encode(key)
    );
    serve_config(auth, false, None, |c| {
        c.workflow_push = Some(toml::from_str(&push).unwrap());
        // the App's key is read at the start
        let key = c.db_path.with_file_name("app.pem");
        let der = include_bytes!("fixtures/oidc-test-rsa.pk8");
        let pem = format!(
            "-----BEGIN PRIVATE KEY-----\n{}\n-----END PRIVATE KEY-----\n",
            base64::engine::general_purpose::STANDARD.encode(der)
        );
        std::fs::write(&key, pem).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&key, std::fs::Permissions::from_mode(0o600)).unwrap();
        }
        let app = format!(
            "app_id = 7\naccount = \"example-org\"\ninstallation_id = 3\nkey_path = {key:?}\napi_base = \"http://127.0.0.1:9\"\n"
        );
        c.github_app = Some(toml::from_str(&app).unwrap());
        c.lanes = Some(warte::lanes::LanesConfig {
            accounts: vec!["example-org".into()],
            ..Default::default()
        });
    })
    .await
}

async fn serve_config(
    auth: Option<AuthConfig>,
    requeue_stopped: bool,
    queue: Option<warte::reviews::Pr>,
    more: impl FnOnce(&mut warte::config::Config),
) -> Server {
    let dir = tempfile::tempdir().unwrap();
    let hub = requeue_stopped.then(|| {
        let d = dir.path().join("hub");
        std::fs::create_dir_all(d.join("ledger")).unwrap();
        // one push a minute ago in the project "a1"
        let c = now() - 60;
        let day = chrono::DateTime::from_timestamp(c, 0).unwrap();
        let day = day.format("%Y-%m-%d").to_string();
        let run = json!({"d": day, "id": 1, "run": 1, "att": 1, "repo": "a1", "wf": "CI",
            "job": "test", "pool": "p", "runner": "", "ev": "push", "c": c, "s": c,
            "e": c + 1, "r": "success", "br": "main"});
        std::fs::write(d.join(format!("ledger/{day}.jsonl")), format!("{run}\n")).unwrap();
        // a machine with one session in a repository off the public list
        let seen = json!({"desk": {"received_at": now(), "via": "probe", "report": {
            "probe_version": "1.6.87", "host": "desk", "taken_at": now(), "uptime_s": 9,
            "os": {"name": "macOS 27", "kernel": "27", "arch": "arm64"},
            "cpu": {"ncpu": 8, "load": [0.0, 0.0, 0.0]},
            "memory": {"total_mb": 9, "avail_mb": 8, "swap_total_mb": 0, "swap_used_mb": 0},
            "disks": [], "tools": [],
            "sessions": [{"agent": "claude", "pid": 1, "started_at": now() - 60, "dir": "secret-app"}]}}});
        std::fs::write(d.join("machines.json"), seen.to_string()).unwrap();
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
    // the public list as last read; the next read fails, so it stays
    let list = json!({"org": "example-org", "repos": ["open-app", "relay"], "at": now()});
    std::fs::write(dir.path().join("public-repos.json"), list.to_string()).unwrap();
    // the way page's report and one recorded picture
    let way = dir.path().join("way");
    std::fs::create_dir_all(way.join("reports")).unwrap();
    std::fs::create_dir_all(way.join("files")).unwrap();
    std::fs::write(way.join("files").join(WAY_FILE.0), WAY_FILE.1).unwrap();
    let report = json!({"schema_version": 1, "plan": {"newest": "", "behind": 0, "unplanned": 0,
            "ahead": [{"version": "v1.0.0", "goal": "private-release-goal", "goals": 1,
                       "ready": 0, "total": 0}]}, "project": "app", "sent_at": "2026-12-23T10:00:00Z",
        "way": {"goal": "private-way-goal", "to": "the robot", "steps": []}});
    std::fs::write(way.join("reports/app.json"), report.to_string()).unwrap();
    let mut config = warte::config::Config {
        way: Some(warte::way::report::WayConfig {
            dir: way,
            open: true,
            releases_open: true,
            note: String::new(),
            ..Default::default()
        }),
        names: Some(warte::names::NamesConfig {
            org: "example-org".into(),
            api_url: "http://127.0.0.1:9".into(),
        }),
        hub,
        db_path: dir.path().join("state.db"),
        ca_cert_path: dir.path().join("ca.pem"),
        ca_key_path: dir.path().join("ca-key.pem"),
        auth,
        architecture: Some(warte::config::ArchitectureConfig {
            file: concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/tests/fixtures/architecture.example.json"
            )
            .into(),
        }),
        ..Default::default()
    };
    more(&mut config);
    let db = warte::db::Database::connect(&config.db_path).await.unwrap();
    let mut state = warte::server::build_state(config, db).unwrap();
    if let Some(pr) = queue {
        let outside = warte::outside::Snapshot {
            account: pr.account.clone(),
            error: Some("private-outside-row".into()),
            ..Default::default()
        };
        let scan = warte::reviews::Snapshot {
            account: pr.account.clone(),
            scanned_at: now(),
            prs: vec![pr],
            ..Default::default()
        };
        state.reviews = Some(std::sync::Arc::new(std::sync::Mutex::new(
            warte::reviews::Queue {
                accounts: vec![scan],
            },
        )));
        state.outside = Some(std::sync::Arc::new(std::sync::Mutex::new(
            warte::outside::Outside {
                accounts: vec![outside],
            },
        )));
    }
    if let Some(h) = state.hub.as_ref().filter(|_| requeue_stopped) {
        let t = now() - 600;
        let ej = |run: u64, at: i64, only: bool| warte::requeue::Ejection {
            repo: "relay".into(),
            pr: 636,
            run,
            att: 1,
            at,
            pool: "macos-15-arm64".into(),
            passed: false,
            only_not_acquired: only,
        };
        // offered, then ejected for another reason: offers stop
        h.requeue
            .update(&[ej(1, t, true), ej(2, t + 60, false)], now());
        assert_eq!(h.requeue.plan().stopped.len(), 1);
        let mut routed = warte::routing::State::default();
        for repo in ["open-app", "secret-app"] {
            state.trace.record(repo, None, true, now());
            let e: warte::routing::Entry = serde_json::from_value(json!({"repo": repo,
                "workflow": "CI", "kind": "main", "run": 7, "since": now() - 90_000,
                "escalated_at": now() - 60}))
            .unwrap();
            routed.entries.insert(e.key(), e);
        }
        state.routing = Some(Arc::new(Mutex::new(routed)));
    }
    let agent = state
        .tokens
        .issue_token("a1", vec!["agents:data".into()])
        .unwrap();
    let briefing_job = state
        .tokens
        .issue_token("b1", vec!["briefing:write".into()])
        .unwrap();
    let read = |who: &str, extra: &[&str]| {
        let mut r: Vec<String> = [
            "agents:register",
            "agents:data",
            "agents:read",
            "agents:heartbeat",
        ]
        .iter()
        .chain(extra)
        .map(|s| s.to_string())
        .collect();
        r.dedup();
        state.tokens.issue_token(who, r).unwrap()
    };
    let (reader, reader2, reader_any) = (
        read("a1", &[]),
        read("a2", &[]),
        read("ops", &["agents:any"]),
    );
    let recorder = read(
        "coord",
        &["decisions:record", "day_note:write", "week_answers:read"],
    );
    let reporter = state
        .tokens
        .issue_token("seam-job", vec!["reports:write:seam-check".into()])
        .unwrap();
    let arch_reader = state
        .tokens
        .issue_token("ops", vec!["architecture:read".into()])
        .unwrap();
    let owned_by_u1 = state
        .tokens
        .issue_token_owned("a1", vec!["agents:read".into()], Some("u1"))
        .unwrap();
    let triager = state
        .tokens
        .issue_token("triage-runner", vec!["alerts:triage".into()])
        .unwrap();
    let app = warte::server::build_router(state);
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", l.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    Server {
        _dir: dir,
        base,
        agent,
        briefing_job,
        reader,
        reader2,
        reader_any,
        owned_by_u1,
        arch_reader,
        reporter,
        triager,
        recorder,
    }
}

fn cfg(issuer: &str) -> AuthConfig {
    AuthConfig {
        issuer: issuer.into(),
        client_id: CLIENT.into(),
        project_id: Some(PROJECT.into()),
        base_url: "https://tower.example/warte".into(),
        roles: Default::default(),
        session_hours: 12,
        ca_bundle: None,
        owner_only: false,
    }
}

fn client() -> reqwest::Client {
    warte::tls::http()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap()
}

async fn status(base: &str, path: &str, bearer: Option<&str>, cookie: Option<&str>) -> u16 {
    let mut r = client().get(format!("{base}{path}"));
    if let Some(b) = bearer {
        r = r.bearer_auth(b);
    }
    if let Some(c) = cookie {
        r = r.header("Cookie", c);
    }
    r.send().await.unwrap().status().as_u16()
}

// rivet: verifies REQ-AUTH-001
#[tokio::test]
async fn without_a_login_only_fleet_status_is_readable() {
    let (_i, iss) = idp().await;
    let s = serve(Some(cfg(&iss))).await;
    assert_eq!(status(&s.base, "/api/agents", None, None).await, 401);
    assert_eq!(status(&s.base, "/api/costs", None, None).await, 401);
    for open in [
        "/api/health",
        "/api/openapi.json",
        "/",
        "/idle.js",
        "/api/me",
    ] {
        assert_eq!(status(&s.base, open, None, None).await, 200, "{open}");
    }
    // fleet status answers as before (503 here: no ground station), never 401
    assert_ne!(status(&s.base, "/api/queue", None, None).await, 401);
    // a personal view inside the page says how to sign in
    let html = client()
        .get(format!("{}/api/dashboard/costs-partial", s.base))
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(
        html.contains("Sign in") && html.contains("auth/login"),
        "{html}"
    );
    // an agent token is no login; with the job's right it reads what it writes
    assert_eq!(
        status(&s.base, "/api/agents", Some(&s.agent), None).await,
        403
    );
    assert_ne!(
        status(&s.base, "/api/briefing", Some(&s.briefing_job), None).await,
        401
    );
    assert_ne!(
        status(&s.base, "/api/briefing", Some(&s.briefing_job), None).await,
        403
    );

    // without [auth] nothing changes
    let open = serve(None).await;
    assert_eq!(status(&open.base, "/api/agents", None, None).await, 200);
    let me: Value = client()
        .get(format!("{}/api/me", open.base))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(me["auth"], false);
}

// rivet: verifies REQ-AUTH-002
// rivet: verifies DD-AUTH-001
#[tokio::test]
async fn a_provider_token_counts_only_when_every_check_holds() {
    let (_i, iss) = idp().await;
    let s = serve(Some(cfg(&iss))).await;
    let good = sign(rs256(), claims(&iss, Some("owner")));
    assert_eq!(status(&s.base, "/api/agents", Some(&good), None).await, 200);
    // known, but the page is the owner's (REQ-AUTH-008)
    let good = sign(rs256(), claims(&iss, Some("viewer")));
    assert_eq!(status(&s.base, "/api/agents", Some(&good), None).await, 403);

    let mut cases: Vec<(&str, String, u16)> = vec![];
    let mut c = claims(&iss, Some("viewer"));
    c["aud"] = json!(["someone-else"]);
    cases.push(("another audience", sign(rs256(), c), 401));
    let mut c = claims(&iss, Some("viewer"));
    c["exp"] = json!(now() - 3600);
    cases.push(("expired", sign(rs256(), c), 401));
    cases.push((
        "another issuer",
        sign(rs256(), claims("https://evil.example", Some("viewer"))),
        401,
    ));
    cases.push((
        "no warte role",
        sign(rs256(), claims(&iss, Some("cfo"))),
        403,
    ));
    cases.push(("no roles at all", sign(rs256(), claims(&iss, None)), 403));
    let none = format!(
        "{}.{}.",
        B64.encode(json!({"alg": "none"}).to_string()),
        B64.encode(claims(&iss, Some("owner")).to_string())
    );
    cases.push(("alg none", none, 401));
    let hs = format!(
        "{}.{}.{}",
        B64.encode(json!({"alg": "HS256", "kid": "k1"}).to_string()),
        B64.encode(claims(&iss, Some("owner")).to_string()),
        B64.encode(b"x")
    );
    cases.push(("HS256 (a shared secret warte does not have)", hs, 401));
    // a signature from the right key over other claims
    let other = sign(rs256(), claims(&iss, Some("viewer")));
    let forged = format!(
        "{}.{}.{}",
        other.split('.').next().unwrap(),
        B64.encode(claims(&iss, Some("owner")).to_string().replace("u1", "u2")),
        other.split('.').nth(2).unwrap()
    );
    cases.push(("tampered claims", forged, 401));
    let mut h = rs256();
    h["kid"] = "k9".into();
    cases.push(("unknown key", sign(h, claims(&iss, Some("viewer"))), 401));
    for (what, t, want) in cases {
        assert_eq!(
            status(&s.base, "/api/agents", Some(&t), None).await,
            want,
            "{what}"
        );
    }
    // a header alone is no identity
    let r = client()
        .get(format!("{}/api/agents", s.base))
        .header("X-Forwarded-User", "owner")
        .header("X-Auth-Request-Email", "owner@x")
        .send()
        .await
        .unwrap();
    assert_eq!(r.status().as_u16(), 401);
}

fn query(url: &str) -> HashMap<String, String> {
    url.split_once('?')
        .map(|(_, q)| q)
        .unwrap_or("")
        .split('&')
        .filter_map(|kv| kv.split_once('='))
        .map(|(k, v)| (k.to_string(), urldecode(v)))
        .collect()
}

fn urldecode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = vec![];
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            out.push(u8::from_str_radix(&s[i + 1..i + 3], 16).unwrap());
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8(out).unwrap()
}

/// /auth/login, then what the provider would do: record the challenge and
/// nonce under a code. Returns the state and the browser's login cookie.
async fn start_login(s: &Server, i: &Idp, back: &str, code: &str) -> (String, String) {
    let r = client()
        .get(format!("{}/auth/login?back={back}", s.base))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status().as_u16(), 303);
    let loc = r.headers()["location"].to_str().unwrap().to_string();
    let lc = r.headers()["set-cookie"].to_str().unwrap().to_string();
    assert!(
        lc.starts_with("warte_login=") && lc.contains("HttpOnly"),
        "{lc}"
    );
    let lc = lc.split(';').next().unwrap().to_string();
    let q = query(&loc);
    assert!(
        loc.starts_with(&format!("{}/authorize?", i.base.lock().unwrap())),
        "{loc}"
    );
    assert_eq!(q["code_challenge_method"], "S256");
    assert!(q["scope"].contains(&format!("urn:zitadel:iam:org:project:id:{PROJECT}:aud")));
    i.codes.lock().unwrap().insert(
        code.into(),
        (q["code_challenge"].clone(), q["nonce"].clone()),
    );
    (q["state"].clone(), lc)
}

async fn callback(s: &Server, code: &str, state: &str, login: Option<&str>) -> reqwest::Response {
    let mut r = client().get(format!(
        "{}/auth/callback?code={code}&state={state}",
        s.base
    ));
    if let Some(c) = login {
        r = r.header("Cookie", c);
    }
    r.send().await.unwrap()
}

// rivet: verifies REQ-AUTH-001
#[tokio::test]
async fn an_account_without_a_warte_role_gets_no_session_and_reads_nothing() {
    let (i, iss) = idp().await;
    let s = serve(Some(cfg(&iss))).await;
    // no role at all, and a role warte does not know
    for (n, role) in ["none", "cfo"].into_iter().enumerate() {
        *i.role.lock().unwrap() = role.into();
        let code = format!("n{n}");
        let (st, lc) = start_login(&s, &i, "/", &code).await;
        let r = callback(&s, &code, &st, Some(&lc)).await;
        assert_eq!(r.status().as_u16(), 401, "{role}");
        assert!(r.headers().get("set-cookie").is_none(), "{role}: a session");
        let why = r.text().await.unwrap();
        assert!(why.contains("no warte role"), "{role}: {why}");
        // its provider token opens no route that needs a login
        let t = sign(rs256(), claims(&iss, Some(role).filter(|r| *r != "none")));
        let paths = warte::login::SIGNED_IN
            .iter()
            .chain(warte::login::SIGNED_IN_OR_RIGHT.iter().map(|(p, _)| p));
        let mut n = 0;
        for p in paths {
            let p = p.replace("{id}", "x").replace("{agent_id}", "x");
            let r = client().get(format!("{}{p}", s.base)).bearer_auth(&t);
            let r = r.send().await.unwrap();
            let code = r.status().as_u16();
            let body = r.text().await.unwrap();
            // a view inside the page answers with the way in, not with data
            let panel = p.starts_with("/api/dashboard/") && body == warte::login::sign_in_panel();
            assert!(code == 403 || panel, "{role} {p}: {code} {body}");
            n += 1;
        }
        assert!(n > 35, "only {n} routes tried");
    }
}

// rivet: verifies REQ-AUTH-003
#[tokio::test]
async fn the_hand_over_ends_in_a_server_side_session() {
    let (i, iss) = idp().await;
    let s = serve(Some(cfg(&iss))).await;
    // the state of a login another browser started (login CSRF)
    let (st, _theirs) = start_login(&s, &i, "/", "c0").await;
    assert_eq!(callback(&s, "c0", &st, None).await.status().as_u16(), 401);
    let (_, mine) = start_login(&s, &i, "/", "c00").await;
    let (st, _) = start_login(&s, &i, "/", "c000").await;
    assert_eq!(
        callback(&s, "c000", &st, Some(&mine))
            .await
            .status()
            .as_u16(),
        401
    );

    // another site is no place to return to
    let (st, lc) = start_login(&s, &i, "https://evil.example/x", "c1").await;
    let r = callback(&s, "c1", &st, Some(&lc)).await;
    assert_eq!(r.status().as_u16(), 303);
    assert_eq!(r.headers()["location"], "/warte/");
    let set = r.headers()["set-cookie"].to_str().unwrap().to_string();
    for want in [
        "warte_session=",
        "HttpOnly",
        "Secure",
        "SameSite=Lax",
        "Path=/warte",
    ] {
        assert!(set.contains(want), "{want}: {set}");
    }
    let cookie = set.split(';').next().unwrap().to_string();
    assert_eq!(
        status(&s.base, "/api/agents", None, Some(&cookie)).await,
        200
    );
    let me: Value = client()
        .get(format!("{}/api/me", s.base))
        .header("Cookie", &cookie)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(
        (me["user"]["name"].as_str(), me["user"]["role"].as_str()),
        (Some("owner"), Some("owner"))
    );
    // a state is good once; an unknown one never
    assert_eq!(
        callback(&s, "c1", &st, Some(&lc)).await.status().as_u16(),
        401
    );
    assert_eq!(
        callback(&s, "c1", "forged", Some(&lc))
            .await
            .status()
            .as_u16(),
        401
    );
    // an ID token for another login's nonce
    *i.wrong_nonce.lock().unwrap() = true;
    let (st, lc2) = start_login(&s, &i, "/", "c2").await;
    assert_eq!(
        callback(&s, "c2", &st, Some(&lc2)).await.status().as_u16(),
        401
    );
    *i.wrong_nonce.lock().unwrap() = false;
    // logout drops the session and goes to the provider's end-session page
    let r = client()
        .get(format!("{}/auth/logout", s.base))
        .header("Cookie", &cookie)
        .send()
        .await
        .unwrap();
    assert!(r.headers()["location"]
        .to_str()
        .unwrap()
        .starts_with(&format!("{iss}/end?")));
    assert!(r.headers()["set-cookie"]
        .to_str()
        .unwrap()
        .contains("Max-Age=0"));
    assert_eq!(
        status(&s.base, "/api/agents", None, Some(&cookie)).await,
        401
    );
}

// rivet: verifies REQ-AUTH-003
#[tokio::test]
async fn back_is_a_local_path_even_at_the_root() {
    let (i, iss) = idp().await;
    let mut c = cfg(&iss);
    c.base_url = "https://tower.example".into();
    let s = serve(Some(c)).await;
    for (n, back) in [
        "https://evil.example/x",
        "//evil.example/x",
        "/%09/evil.example",
        "/%5Cevil.example",
        "javascript:alert(1)",
    ]
    .iter()
    .enumerate()
    {
        let code = format!("r{n}");
        let (st, lc) = start_login(&s, &i, back, &code).await;
        let r = callback(&s, &code, &st, Some(&lc)).await;
        assert_eq!(r.status().as_u16(), 303, "{back}");
        assert_eq!(r.headers()["location"], "/", "{back}");
    }
    let (st, lc) = start_login(&s, &i, "/x/y", "ok").await;
    let r = callback(&s, "ok", &st, Some(&lc)).await;
    assert_eq!(r.headers()["location"], "/x/y", "a local path is kept");
}

// rivet: verifies REQ-AUTH-005
#[tokio::test]
async fn sign_in_returns_to_the_view_it_started_from() {
    let (i, iss) = idp().await;
    let mut c = cfg(&iss);
    c.base_url = "https://tower.example/warte".into();
    let s = serve(Some(c)).await;
    // the dashboard sends the view as back, URL-encoded
    for (n, (back, want)) in [
        ("/%23my-actions", "/warte/#my-actions"),
        (
            "/%23machines%2Fm1%3Frange%3D7d",
            "/warte/#machines/m1?range=7d",
        ),
        ("//evil.example/%23x", "/warte/"),
        ("https://evil.example/%23x", "/warte/"),
        ("%23x", "/warte/"),
        // percent-encoded: the query decode gives //, \\ or a leading //
        ("/%2F%2Fevil.example", "/warte/"),
        ("/%5C%5Cevil.example", "/warte/"),
        ("%2F%2Fevil.example", "/warte/"),
        // double-encoded: one decode leaves %2F / %5C, which stay a path
        // segment under /warte/ (no decode step follows the redirect)
        ("/%252F%252Fevil.example", "/warte/%2F%2Fevil.example"),
        ("/%255C%255Cevil.example", "/warte/%5C%5Cevil.example"),
        // markup in a view: refused, never passed on
        ("/%23%3Cimg%20src%3Dx%20onerror%3Dalert(1)%3E", "/warte/"),
        ("/%23machines%2F%3Cimg%3E", "/warte/"),
    ]
    .iter()
    .enumerate()
    {
        let code = format!("v{n}");
        let (st, lc) = start_login(&s, &i, back, &code).await;
        let r = callback(&s, &code, &st, Some(&lc)).await;
        assert_eq!(r.status().as_u16(), 303, "{back}");
        assert_eq!(r.headers()["location"], *want, "{back}");
    }
    // the page's Sign in links carry the view
    let page = warte::tls::client()
        .get(format!("{}/", s.base))
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(page.contains("auth/login?back="), "Sign in links pass back");
}

// rivet: verifies REQ-AUTH-002
#[tokio::test]
async fn only_this_project_s_roles_and_no_critical_extensions() {
    let (_i, iss) = idp().await;
    let s = serve(Some(cfg(&iss))).await;
    // a role of whichever project asked: the generic claim does not count
    let mut c = claims(&iss, None);
    c["urn:zitadel:iam:org:project:roles"] = json!({"owner": {"org1": "home"}});
    assert_eq!(
        status(&s.base, "/api/agents", Some(&sign(rs256(), c)), None).await,
        403
    );
    let mut h = rs256();
    h["crit"] = json!(["exp"]);
    let t = sign(h, claims(&iss, Some("owner")));
    assert_eq!(status(&s.base, "/api/agents", Some(&t), None).await, 401);
    // a look-alike of the local test issuer is no issuer, and plain http neither
    assert!(warte::login::Login::new(cfg("http://127.0.0.1.evil.net")).is_err());
    assert!(warte::login::Login::new(cfg("http://plain.example")).is_err());
    assert!(warte::login::Login::new(cfg("http://127.0.0.1:8080")).is_ok());
}

#[test]
fn no_route_is_in_two_classes() {
    use warte::login::{OPEN_TO_LOGINS, PUBLIC, SIGNED_IN, SIGNED_IN_OR_RIGHT};
    for (p, why) in PUBLIC.iter().chain(OPEN_TO_LOGINS) {
        assert!(!why.trim().is_empty(), "{p}: opened without a reason");
    }
    for (p, _) in PUBLIC {
        assert!(
            !SIGNED_IN.contains(p) && !SIGNED_IN_OR_RIGHT.iter().any(|(q, _)| q == p),
            "{p}"
        );
    }
    for p in SIGNED_IN {
        assert!(!SIGNED_IN_OR_RIGHT.iter().any(|(q, _)| q == p), "{p}");
    }
    // what is opened to a login is a route that needs one
    for (p, _) in OPEN_TO_LOGINS {
        let right = SIGNED_IN_OR_RIGHT.iter().any(|(q, _)| q == p);
        assert!(SIGNED_IN.contains(p) || right, "{p}");
    }
    // The owner's routes a program without a login reads, each with the right
    // its job needs. The operator mints a token with that right for that one
    // program. Do not add an entry: a program that needs another owner's
    // route gets a route of its own.
    let programs = [
        ("/api/attention", "agents:read"),
        ("/api/admission/trace", "agents:read"),
        ("/api/architecture", "architecture:read"),
        ("/api/alerts/triage/pending", "alerts:triage"),
        ("/api/lanes/pending", "lanes:run"),
        ("/api/briefing", "briefing:write"),
        ("/api/briefing/facts", "briefing:write"),
        ("/api/triage", "triage:write"),
        ("/api/news", "news:write"),
        ("/api/news/sources", "news:write"),
    ];
    assert_eq!(SIGNED_IN_OR_RIGHT, programs);
}

/// Every route warte serves, as (method, path), read from the routers' source.
fn routes() -> Vec<(&'static str, String)> {
    let mut out = vec![];
    for (file, start) in [
        ("src/server/api.rs", "pub fn build_routes"),
        ("src/server/mod.rs", "pub fn build_router"),
    ] {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let src = std::fs::read_to_string(root.join(file)).unwrap();
        let body = &src[src.find(start).unwrap()..];
        let body = &body[..body.find("\n}\n").unwrap()];
        for chunk in body.split(".route(").skip(1) {
            let path = chunk.split('"').nth(1).unwrap();
            let end = if file.ends_with("api.rs") {
                ");"
            } else {
                "\n        ."
            };
            let chunk = &chunk[..chunk.find(end).unwrap_or(chunk.len())];
            // the API router is nested under /api; the dashboard shell is not
            let nested = file.ends_with("api.rs")
                && !path.starts_with("/api/")
                && ![
                    "/",
                    "/dashboard.css",
                    "/htmx.min.js",
                    "/idle.js",
                    "/airport.js",
                ]
                .contains(&path);
            let path = if nested {
                format!("/api{path}")
            } else {
                path.to_string()
            };
            for (method, call) in [("GET", "get("), ("POST", "post("), ("PUT", "put(")] {
                if chunk.contains(call) {
                    out.push((method, path.clone()));
                }
            }
        }
    }
    out
}

// rivet: verifies REQ-AUTH-001
#[test]
fn every_read_route_has_a_class() {
    let read = |(m, p): (&'static str, String)| (m == "GET").then_some(p);
    let paths: Vec<String> = routes().into_iter().filter_map(read).collect();
    assert!(paths.len() > 40, "scraped too little: {paths:?}");
    let listed = |p: &str| {
        warte::login::PUBLIC.iter().any(|(q, _)| *q == p)
            || warte::login::SIGNED_IN.contains(&p)
            || warte::login::SIGNED_IN_OR_RIGHT
                .iter()
                .any(|(q, _)| *q == p)
    };
    let missing: Vec<&String> = paths.iter().filter(|p| !listed(p)).collect();
    assert!(missing.is_empty(), "routes with no data class: {missing:?}");
    // REQ-API-DOC-001: the published document lists each of them too, and says
    // which need a login
    let doc: Value = serde_json::from_str(include_str!("../src/admission/openapi.json")).unwrap();
    let json_views = ["/api/dashboard/nav-state", "/api/dashboard/overview"];
    for p in paths.iter().filter(|p| p.starts_with("/api/dashboard/")) {
        let part = p.ends_with("-partial") || p == "/api/dashboard/ask-live";
        assert!(
            part || json_views.contains(&p.as_str()),
            "{p}: HTML or JSON?"
        );
    }
    let html = |p: &str| p.starts_with("/api/dashboard/") && !json_views.contains(&p);
    let gaps: Vec<&String> = paths
        .iter()
        .filter(|p| p.starts_with("/api/") && !html(p) && doc["paths"][p]["get"].is_null())
        .collect();
    assert!(
        gaps.is_empty(),
        "read routes the API document lacks: {gaps:?}"
    );
    for (p, ops) in doc["paths"].as_object().unwrap() {
        if ops["get"].is_object() {
            // the login's own route sits beside the API router
            let served = paths.contains(p) || p == "/api/me";
            assert!(served, "{p} is documented but not served");
            let open = warte::login::PUBLIC.iter().any(|(q, _)| q == p);
            assert_eq!(ops["get"]["security"].is_null(), open, "{p}: security");
            for code in ["401", "403"] {
                let refuses = !ops["get"]["responses"][code].is_null();
                assert!(open || refuses, "{p}: documents no {code}");
            }
            let rights: Vec<&str> = ops["get"]["security"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|s| s["warteToken"][0].as_str())
                .collect();
            let real: Vec<&str> = warte::login::SIGNED_IN_OR_RIGHT
                .iter()
                .filter(|(q, _)| q == p)
                .map(|(_, r)| *r)
                .collect();
            assert_eq!(rights, real, "{p}: the right a warte token needs");
        }
    }
    // an unknown path fails closed
    assert_eq!(class_of("/api/something-new"), Class::SignedIn);
    assert!(warte::login::owner_alone("/api/something-new", false));
    assert_eq!(class_of("/api/history/machines/gale/series"), Class::Public);
}

async fn register(s: &Server, name: &str, bearer: &str) -> String {
    let r: Value = client()
        .post(format!("{}/api/agents/register", s.base))
        .bearer_auth(bearer)
        .json(&json!({"name": name, "identity_type": "notice", "public_key": ""}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    r["agent_id"].as_str().unwrap().to_string()
}

// rivet: verifies REQ-API-005
#[tokio::test]
async fn agents_read_opens_the_list_and_only_the_tokens_own_agent() {
    let (_i, iss) = idp().await;
    let s = serve(Some(cfg(&iss))).await;
    let id1 = register(&s, "a1", &s.reader).await;
    let id2 = register(&s, "a2", &s.reader2).await;
    let own = [
        "/api/agents".to_string(),
        format!("/api/agents/{id1}"),
        format!("/api/agents/{id1}/data?data_type=notice"),
    ];
    for p in &own {
        assert_eq!(status(&s.base, p, Some(&s.reader), None).await, 200, "{p}");
    }
    // planted: another agent's row and data, an unknown id, a token without
    // the right, and a route agents:read does not name
    for p in [
        format!("/api/agents/{id2}"),
        format!("/api/agents/{id2}/data"),
        "/api/agents/no-such-id/data".to_string(),
        "/api/costs".to_string(),
        "/api/access/list/a1".to_string(),
    ] {
        assert_eq!(status(&s.base, &p, Some(&s.reader), None).await, 403, "{p}");
    }
    for p in &own {
        assert_eq!(status(&s.base, p, Some(&s.agent), None).await, 403, "{p}");
    }
    // agents:any widens it to every agent
    for p in [
        format!("/api/agents/{id2}"),
        format!("/api/agents/{id2}/data"),
    ] {
        assert_eq!(
            status(&s.base, &p, Some(&s.reader_any), None).await,
            200,
            "{p}"
        );
    }
    // a percent-encoded id is decoded before the comparison, as the router does
    let enc: String = id1.chars().map(|c| format!("%{:02X}", c as u32)).collect();
    assert_eq!(
        status(
            &s.base,
            &format!("/api/agents/{enc}"),
            Some(&s.reader),
            None
        )
        .await,
        200
    );
    assert!(warte::auth::is_known_right("agents:read"));
    assert!(
        !warte::auth::AGENT_RIGHTS.contains(&"agents:read"),
        "never a default"
    );
}

// rivet: verifies REQ-DECIDE-015
#[tokio::test]
async fn an_open_decision_and_step_stay_listed_under_thousands_of_newer_rows() {
    let (i, iss) = idp().await;
    let s = serve_with(Some(cfg(&iss)), false).await;
    let a1 = register(&s, "a1", &s.reader).await;
    let owner = sign_in(&s, &i, "u1", "m1").await;
    let url = format!("sqlite://{}", s._dir.path().join("state.db").display());
    let pool = sqlx::SqlitePool::connect(&url).await.unwrap();
    let put = |id: &'static str, kind: &'static str, at: &'static str, content: String| {
        let q = sqlx::query("INSERT INTO agent_data (id, agent_id, data_type, content, captured_at, instance_id) VALUES (?, ?, ?, ?, ?, 'i')")
            .bind(id)
            .bind(a1.clone())
            .bind(kind)
            .bind(content)
            .bind(at);
        let pool = pool.clone();
        async move { q.execute(&pool).await.unwrap() }
    };
    let ask = |id: &str, title: &str, rev: u64, status: &str| {
        json!({"schema_version": 1, "id": id, "revision": rev, "agent": "a1", "repo": "example-org/app",
            "kind": "needs-decision", "title": title, "question": "Which one?", "tags": ["security"],
            "options": [{"id": "a", "label": "A"}, {"id": "b", "label": "B"}],
            "status": status, "created_at": "2026-12-01T00:00:00Z"})
        .to_string()
    };
    const OLD: &str = "2026-12-01T00:00:00+00:00";
    const NEW: &str = "2026-12-20T00:00:00+00:00";
    put("d1", "notice.v1", OLD, ask("n1", "old-open", 1, "open")).await;
    put(
        "d2",
        "notice.v1",
        OLD,
        ask("n2", "old-withdrawn", 1, "open"),
    )
    .await;
    put("d3", "notice.v1", OLD, ask("n3", "old-answered", 1, "open")).await;
    put(
        "d4",
        "notice.v1",
        OLD,
        ask("n4", "old-other-kind", 1, "open"),
    )
    .await;
    let step = json!({"id": "s1", "received_at": OLD, "item": {"schema_version": 1, "action": "merge",
        "repo": "example-org/app", "machine": "any", "command": "gh pr merge 7",
        "url": "https://github.com/example-org/app/pull/7", "why": "old-step", "done_when": "manual"}});
    put("s1", "owner-action.v1", OLD, step.to_string()).await;
    // newer rows: other notices, one that is no JSON, steps that break the rules
    for (kind, content) in [
        (
            "notice.v1",
            r#"{"id":"i-' || n || '","revision":1,"kind":"info","title":"t"}"#,
        ),
        ("owner-action.v1", r#"{"id":"x-' || n || '"}"#),
    ] {
        let sql = format!("WITH RECURSIVE c(n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM c WHERE n < 5001) \
            INSERT INTO agent_data (id, agent_id, data_type, content, captured_at, instance_id) \
            SELECT '{kind}-' || n, '{a1}', '{kind}', '{content}', '2026-12-10T00:00:00+00:00', 'i' FROM c");
        sqlx::query(sqlx::AssertSqlSafe(sql))
            .execute(&pool)
            .await
            .unwrap();
    }
    put("b1", "notice.v1", NEW, "{no json".into()).await;
    let withdrawn = ask("n2", "old-withdrawn", 1, "withdrawn");
    put("d5", "notice.v1", NEW, withdrawn).await;
    let answer = json!({"schema_version": 1, "notice_id": "n3", "revision": 1, "option_id": "a",
        "answered_at": "2026-12-20T00:00:00Z", "via": "warte"});
    put("a3", "answer.v1", NEW, answer.to_string()).await;
    let other = json!({"id": "n4", "revision": 2, "kind": "info", "title": "old-other-kind"});
    put("d6", "notice.v1", NEW, other.to_string()).await;

    let read = |path: &str| {
        let r = client()
            .get(format!("{}{path}", s.base))
            .header("Cookie", &owner);
        async move { r.send().await.unwrap().text().await.unwrap() }
    };
    // what is missing is collected, so that one place does not hide another
    let mut missing = vec![];
    for path in [
        "/api/dashboard/decisions-partial",
        "/api/dashboard/owner-actions-partial",
    ] {
        let page = read(path).await;
        // the open ones are the articles or lines that offer an answer
        let asks = |id: &str| page.contains(&format!("data-notice=\"{id}\""));
        if !asks("n1") {
            missing.push(format!("the decision on {path}"));
        }
        for gone in ["n2", "n3", "n4"] {
            assert!(!asks(gone), "{path}: {gone} is not open");
        }
    }
    for path in ["/api/dashboard/owner-actions-partial", "/api/owner-actions"] {
        if !read(path).await.contains("old-step") {
            missing.push(format!("the step on {path}"));
        }
    }
    // the night glance counts the same decision, and only that one
    let glance = read("/api/glance").await;
    if !glance.contains("old-open") {
        missing.push("the decision on the night glance".into());
    }
    for gone in ["old-withdrawn", "old-other-kind"] {
        assert!(!glance.contains(gone), "{glance}");
    }
    assert_eq!(missing, Vec::<String>::new());
}

// rivet: verifies REQ-WAY-006
#[tokio::test]
async fn a_closed_page_is_in_nobody_s_menu_and_says_that_it_is_not_open() {
    let (i, iss) = idp().await;
    let s = serve_config(Some(cfg(&iss)), false, None, |c| {
        let way = c.way.as_mut().unwrap();
        (way.open, way.releases_open) = (false, false);
    })
    .await;
    let owner = sign_in(&s, &i, "u1", "c1").await;
    *i.role.lock().unwrap() = "member".into();
    let member = sign_in(&s, &i, "u2", "c2").await;
    *i.role.lock().unwrap() = "viewer".into();
    let viewer = sign_in(&s, &i, "u3", "c3").await;
    let agent = format!("Bearer {}", s.reader);
    let who = [
        ("owner", "Cookie", owner.as_str()),
        ("member", "Cookie", member.as_str()),
        ("viewer", "Cookie", viewer.as_str()),
        ("agent", "Authorization", agent.as_str()),
        ("nobody", "X-Nobody", "1"),
    ];
    for (name, header, value) in who {
        let get = |path: &str| {
            let r = client()
                .get(format!("{}/api/dashboard/{path}", s.base))
                .header(header, value);
            async move { r.send().await.unwrap().text().await.unwrap() }
        };
        let menu: Value = serde_json::from_str(&get("nav-state").await).unwrap();
        assert_eq!(menu["closed"], json!(["the-way", "releases"]), "{name}");
        // the owner learns that it is closed, another login that it is not
        // theirs, and without a login the page asks for one
        let says = match name {
            "owner" => "This page is not open yet.",
            "member" | "viewer" => "Only the owner sees this.",
            _ => "Sign in</a> to see it.",
        };
        for path in ["way-partial", "releases-partial"] {
            let page = get(path).await;
            assert!(page.contains(says), "{name} {path}: {page}");
            assert!(!page.contains("private-"), "{name} {path}: {page}");
        }
    }
}

// rivet: verifies REQ-AUTH-007
#[tokio::test]
async fn what_an_agent_stored_is_read_by_the_owner_and_the_agent_but_no_other_login() {
    let (i, iss) = idp().await;
    let s = serve_with(Some(cfg(&iss)), false).await;
    let id = register(&s, "a1", &s.reader).await;
    // as an alert is stored too: the text names a repository
    let row = json!({"data_type": "note", "content": "secret-app#3 left the merge queue"});
    let data = format!("/api/agents/{id}/data");
    let post = client().post(format!("{}{data}", s.base)).json(&row);
    let r = post.bearer_auth(&s.reader).send().await.unwrap();
    assert_eq!(r.status().as_u16(), 201);
    let owner = sign_in(&s, &i, "u1", "t1").await;
    *i.role.lock().unwrap() = "member".into();
    let member = sign_in(&s, &i, "u2", "t2").await;
    let bearer = sign(rs256(), claims(&iss, Some("member")));
    let enc: String = id.chars().map(|c| format!("%{:02X}", c as u32)).collect();
    for path in [
        data.clone(),
        format!("{data}?data_type=note"),
        format!("/api/agents/{enc}/data"),
        "/api/access/list/a1".into(),
    ] {
        let get = || client().get(format!("{}{path}", s.base));
        for r in [get().header("Cookie", &member), get().bearer_auth(&bearer)] {
            let r = r.send().await.unwrap();
            assert_eq!(r.status().as_u16(), 403, "{path}");
            assert!(!r.text().await.unwrap().contains("secret-app"));
        }
        assert_eq!(get().send().await.unwrap().status().as_u16(), 401, "{path}");
        let r = get().header("Cookie", &owner).send().await.unwrap();
        assert_eq!(r.status().as_u16(), 200, "{path}");
        let shown = r.text().await.unwrap().contains("secret-app");
        assert_eq!(shown, path.contains("/data"), "{path}");
    }
    // the agent still reads its own
    assert_eq!(status(&s.base, &data, Some(&s.reader), None).await, 200);
}

// rivet: verifies REQ-API-007
#[tokio::test]
async fn without_a_login_sensitive_reads_still_need_an_agent_token() {
    let s = serve(None).await;
    let id1 = register(&s, "a1", &s.reader).await;
    let id2 = register(&s, "a2", &s.reader2).await;
    let sensitive = [
        format!("/api/agents/{id1}/data"),
        "/api/access/list/a1".to_string(),
    ];
    // planted: no token, a token that is not a warte token, and a warte token
    // without agents:read
    for p in &sensitive {
        assert_eq!(status(&s.base, p, None, None).await, 401, "{p}");
        assert_eq!(
            status(&s.base, p, Some("not-a-token"), None).await,
            401,
            "{p}"
        );
        assert_eq!(status(&s.base, p, Some(&s.agent), None).await, 403, "{p}");
    }
    // agents:read opens the routes for the token's own agent
    for p in &sensitive {
        let code = status(&s.base, p, Some(&s.reader), None).await;
        assert!(code != 401 && code != 403, "{p}: {code}");
    }
    // but never another agent's data or access list
    for p in [
        format!("/api/agents/{id2}/data"),
        "/api/access/list/a2".to_string(),
        "/api/agents/no-such-id/data".to_string(),
    ] {
        assert_eq!(status(&s.base, &p, Some(&s.reader), None).await, 403, "{p}");
    }
    // agents:any widens it to every agent
    for p in [
        format!("/api/agents/{id2}/data"),
        "/api/access/list/a2".to_string(),
    ] {
        assert_eq!(
            status(&s.base, &p, Some(&s.reader_any), None).await,
            200,
            "{p}"
        );
    }
    // the rest of the read API stays as it was without [auth]
    for open in ["/api/health", "/api/agents", "/api/openapi.json"] {
        assert_eq!(status(&s.base, open, None, None).await, 200, "{open}");
    }
}

/// Sign in as `sub` and return the session cookie.
async fn sign_in(s: &Server, i: &Idp, sub: &str, code: &str) -> String {
    *i.sub.lock().unwrap() = sub.into();
    let (st, lc) = start_login(s, i, "/", code).await;
    let r = callback(s, code, &st, Some(&lc)).await;
    assert_eq!(r.status().as_u16(), 303);
    r.headers()["set-cookie"]
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_string()
}

/// The CSRF token the My hours panel carries for this session.
async fn csrf(s: &Server, cookie: &str) -> String {
    let html = client()
        .get(format!("{}/api/dashboard/attention-partial", s.base))
        .header("Cookie", cookie)
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    html.split(r#"data-csrf=""#)
        .nth(1)
        .and_then(|r| r.split('"').next())
        .unwrap_or_else(|| panic!("no csrf in {html}"))
        .to_string()
}

async fn put_attention(
    s: &Server,
    cookie: &str,
    token: Option<&str>,
    origin: Option<&str>,
    body: &Value,
) -> (u16, String) {
    let host = s.base.trim_start_matches("http://").to_string();
    let mut r = client()
        .put(format!("{}/api/attention", s.base))
        .header("Cookie", cookie)
        .json(body);
    if let Some(t) = token {
        r = r.header("X-Warte-CSRF", t);
    }
    if let Some(o) = origin {
        r = r.header("Origin", o.replace("SELF", &host));
    }
    let r = r.send().await.unwrap();
    (r.status().as_u16(), r.text().await.unwrap())
}

async fn get_attention(s: &Server, cookie: Option<&str>, bearer: Option<&str>) -> (u16, Value) {
    let mut r = client().get(format!("{}/api/attention", s.base));
    if let Some(c) = cookie {
        r = r.header("Cookie", c);
    }
    if let Some(b) = bearer {
        r = r.bearer_auth(b);
    }
    let r = r.send().await.unwrap();
    let code = r.status().as_u16();
    (code, r.json().await.unwrap_or(Value::Null))
}

// rivet: verifies REQ-ATTN-001
#[tokio::test]
async fn each_person_reads_and_writes_only_their_own_attention_schedule() {
    let (i, iss) = idp().await;
    let s = serve(Some(cfg(&iss))).await;
    let u1 = sign_in(&s, &i, "u1", "a1").await;
    let u2 = sign_in(&s, &i, "u2", "a2").await;
    // nothing set yet: 404, so the notice client keeps its local file
    assert_eq!(get_attention(&s, Some(&u1), None).await.0, 404);
    assert_eq!(get_attention(&s, None, None).await.0, 401);

    let mine = json!({"schema_version": 1, "timezone": "UTC", "windows": ["09:00-11:00"],
                      "off": [{"from": "2026-12-24", "to": "2026-12-27", "note": "holiday"}]});
    let t1 = csrf(&s, &u1).await;
    let (code, body) = put_attention(&s, &u1, Some(&t1), Some("http://SELF"), &mine).await;
    assert_eq!(code, 200, "{body}");
    let theirs = json!({"windows": [{"from": "20:00", "to": "21:00", "days": ["sat"]}]});
    let t2 = csrf(&s, &u2).await;
    assert_eq!(
        put_attention(&s, &u2, Some(&t2), Some("http://SELF"), &theirs)
            .await
            .0,
        200
    );

    // each reads their own; the string span came back as {from, to}
    let (_, a) = get_attention(&s, Some(&u1), None).await;
    assert_eq!(
        a["windows"],
        json!([{"from": "09:00", "to": "11:00"}]),
        "{a}"
    );
    assert_eq!(a["schema_version"], 1);
    assert!(a["updated_at"].is_string());
    let (_, b) = get_attention(&s, Some(&u2), None).await;
    assert_eq!(b["windows"][0]["days"], json!(["sat"]), "{b}");

    // an agent token reads its owner's schedule, never anyone else's
    let (code, a1) = get_attention(&s, None, Some(&s.owned_by_u1)).await;
    assert_eq!((code, &a1["windows"]), (200, &a["windows"]));
    assert_eq!(
        get_attention(&s, None, Some(&s.reader)).await.0,
        404,
        "no --owner"
    );
    assert_eq!(
        get_attention(&s, None, Some(&s.agent)).await.0,
        403,
        "no agents:read"
    );

    // planted: a write without the CSRF token, with another session's token,
    // from a foreign origin or without one, and with an agent token
    let evil = json!({"windows": ["00:00-23:00"]});
    for (tok, origin) in [
        (None, Some("http://SELF")),
        (Some(t2.as_str()), Some("http://SELF")),
        (Some(t1.as_str()), Some("https://evil.example")),
        (Some(t1.as_str()), None),
    ] {
        assert_eq!(
            put_attention(&s, &u1, tok, origin, &evil).await.0,
            403,
            "{tok:?} {origin:?}"
        );
    }
    let r = client()
        .put(format!("{}/api/attention", s.base))
        .bearer_auth(&s.owned_by_u1)
        .json(&evil)
        .send()
        .await
        .unwrap();
    assert_eq!(r.status().as_u16(), 401, "a token never writes a schedule");
    assert_eq!(
        get_attention(&s, Some(&u1), None).await.1["windows"],
        a["windows"]
    );
}

// rivet: verifies REQ-ATTN-001
#[tokio::test]
async fn a_broken_schedule_is_refused_by_field_and_nothing_is_stored() {
    let (i, iss) = idp().await;
    let s = serve(Some(cfg(&iss))).await;
    let u1 = sign_in(&s, &i, "u1", "a1").await;
    let t = csrf(&s, &u1).await;
    for (bad, field) in [
        (json!({"windows": ["9:00-11:00"]}), "windows[0].from"),
        (json!({"windows": ["09:00-09:00"]}), "windows[0]"),
        (json!({"windows": []}), "windows"),
        (
            json!({"available": [{"from": "08:00", "to": "25:00"}]}),
            "available[0].to",
        ),
        (
            json!({"focus": [{"from": "08:00", "to": "09:00", "days": ["mo"]}]}),
            "focus[0].days",
        ),
        (json!({"max_asking_flows": 101}), "max_asking_flows"),
        (json!({"max_asking_flows": 0}), "max_asking_flows"),
        (json!({"timezone": "Nowhere/Secret_City"}), "timezone"),
        (json!({"timezone": "../../etc/passwd"}), "timezone"),
        (
            json!({"off": [{"from": "2026-12-27", "to": "2026-12-24"}]}),
            "off[0]",
        ),
        (json!({"schema_version": 2}), "schema_version"),
        (json!({"windows": ["09:00-10:00"], "secret": "x"}), "secret"),
    ] {
        let (code, msg) = put_attention(&s, &u1, Some(&t), Some("http://SELF"), &bad).await;
        assert_eq!(code, 422, "{bad}");
        assert!(msg.starts_with(field), "{bad}: {msg}");
        assert!(
            !msg.contains("Secret_City") && !msg.contains("passwd"),
            "a value was echoed: {msg}"
        );
    }
    assert_eq!(
        get_attention(&s, Some(&u1), None).await.0,
        404,
        "nothing was stored"
    );
    // a real zone passes
    let (code, body) = put_attention(
        &s,
        &u1,
        Some(&t),
        Some("http://SELF"),
        &json!({"timezone": "Europe/Berlin"}),
    )
    .await;
    assert_eq!(code, 200, "{body}");
}

// rivet: verifies REQ-ARCHVIEW-001
#[tokio::test]
async fn the_architecture_is_never_open_and_needs_a_login_or_architecture_read() {
    // without [auth]: the data needs architecture:read, the page shows nothing
    let open = serve(None).await;
    assert_eq!(
        status(&open.base, "/api/architecture", None, None).await,
        401
    );
    assert_eq!(
        status(&open.base, "/api/architecture", Some(&open.reader), None).await,
        403,
        "agents:read is not enough"
    );
    let body = client()
        .get(format!("{}/api/architecture", open.base))
        .bearer_auth(&open.arch_reader)
        .send()
        .await
        .unwrap();
    assert_eq!(body.status().as_u16(), 200);
    let v: Value = body.json().await.unwrap();
    assert_eq!(v["architecture"]["schema"], "architecture.v1");
    assert_eq!(v["findings"].as_array().unwrap().len(), 1, "{v}");
    let page = client()
        .get(format!("{}/api/dashboard/architecture-partial", open.base))
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(page.contains("needs a login"), "{page}");
    assert!(
        !page.contains("Ground station") && !page.contains("app-key"),
        "{page}"
    );

    // with [auth]: a login sees it; no login is 401; an agent token needs the right
    let (i, iss) = idp().await;
    let s = serve(Some(cfg(&iss))).await;
    let u1 = sign_in(&s, &i, "u1", "arch1").await;
    assert_eq!(status(&s.base, "/api/architecture", None, None).await, 401);
    assert_eq!(
        status(&s.base, "/api/architecture", None, Some(&u1)).await,
        200
    );
    assert_eq!(
        status(&s.base, "/api/architecture", Some(&s.reader), None).await,
        403
    );
    assert_eq!(
        status(&s.base, "/api/architecture", Some(&s.arch_reader), None).await,
        200
    );
    let page = client()
        .get(format!("{}/api/dashboard/architecture-partial", s.base))
        .header("Cookie", &u1)
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(
        page.contains("Ground station") && page.contains("crosses a zone"),
        "{page}"
    );
    assert!(
        page.contains("warnrow"),
        "the insecure crossing is highlighted"
    );
    assert!(warte::auth::is_known_right("architecture:read"));
    assert!(
        !warte::auth::AGENT_RIGHTS.contains(&"architecture:read"),
        "never a default"
    );
}

// rivet: verifies REQ-AGENT-WATCH-001
#[tokio::test]
async fn the_owner_sees_a_project_at_work_whose_session_is_not_heard() {
    let (i, iss) = idp().await;
    let s = serve_with(Some(cfg(&iss)), true).await;
    let owner = sign_in(&s, &i, "u1", "h1").await;
    let page = |base: &str| {
        let r = client()
            .get(format!("{base}/api/dashboard/agents-partial"))
            .header("Cookie", &owner)
            .send();
        async { r.await.unwrap().text().await.unwrap() }
    };
    let html = page(&s.base).await;
    assert!(html.contains("no agent registered: a1."), "{html}");
    let id = register(&s, "a1", &s.reader).await;
    let html = page(&s.base).await;
    assert!(
        html.contains("<strong>a1</strong>: never heard from"),
        "{html}"
    );
    let beat = format!("{}/api/agents/{id}/heartbeat", s.base);
    let r = client().post(beat).bearer_auth(&s.reader).send().await;
    assert_eq!(r.unwrap().status().as_u16(), 204);
    assert!(!page(&s.base).await.contains("needs-a-look"));
    // without a ground station no run is known, and the page says so
    let bare = serve(Some(cfg(&iss))).await;
    let me = sign_in(&bare, &i, "u1", "h2").await;
    let r = client()
        .get(format!("{}/api/dashboard/agents-partial", bare.base))
        .header("Cookie", &me);
    let html = r.send().await.unwrap().text().await.unwrap();
    assert!(html.contains("No CI run is known"), "{html}");
}

// rivet: verifies REQ-AGENT-WATCH-001
#[tokio::test]
async fn a_heartbeat_says_what_was_not_delivered_and_only_the_owner_reads_it() {
    let (i, iss) = idp().await;
    let s = serve(Some(cfg(&iss))).await;
    let id = register(&s, "a1", &s.reader).await;
    let beat = |body: Value| {
        client()
            .post(format!("{}/api/agents/{id}/heartbeat", s.base))
            .bearer_auth(&s.reader)
            .json(&body)
            .send()
    };
    let page = |cookie: String| {
        let r = client()
            .get(format!("{}/api/dashboard/agents-partial", s.base))
            .header("Cookie", cookie)
            .send();
        async { r.await.unwrap().text().await.unwrap() }
    };
    let owner = sign_in(&s, &i, "u1", "w1").await;
    *i.role.lock().unwrap() = "member".into();
    let member = sign_in(&s, &i, "u2", "w2").await;
    let stuck = json!({"status": "working", "unsent": 1, "unsent_since": now() - 3 * 3600});
    assert_eq!(beat(stuck).await.unwrap().status().as_u16(), 204);
    let seen = page(owner.clone()).await;
    assert!(seen.contains("1 card not delivered for 3 h"), "{seen}");
    // a member sees neither the agent nor its cards
    let file = s._dir.path().join("state.db");
    let db = warte::db::Database::connect(&file).await.unwrap();
    let name = |new: &'static str| {
        sqlx::query("UPDATE agents SET name = ? WHERE id = ?")
            .bind(new)
            .bind(id.clone())
            .execute(db.pool())
    };
    name("open-app").await.unwrap();
    assert!(page(owner.clone()).await.contains("not delivered"));
    let other = page(member).await;
    assert!(
        other.contains(NO) && !other.contains("open-app") && !other.contains("not delivered"),
        "{other}"
    );
    name("a1").await.unwrap();
    // numbers that cannot be are ignored, and the heartbeat still counts
    let odd = json!({"unsent": "x", "unsent_since": now() + 99});
    assert_eq!(beat(odd).await.unwrap().status().as_u16(), 204);
    assert!(page(owner.clone()).await.contains("not delivered"));
    let none = json!({"unsent": 0});
    assert_eq!(beat(none).await.unwrap().status().as_u16(), 204);
    assert!(!page(owner).await.contains("not delivered"));
}

// rivet: verifies REQ-NAMES-001
#[tokio::test]
async fn only_the_owner_reads_names_off_the_public_list() {
    let (i, iss) = idp().await;
    let s = serve(Some(cfg(&iss))).await;
    register(&s, "a1", &s.reader).await;
    register(&s, "a2", &s.reader2).await;
    let file = s._dir.path().join("state.db");
    let db = warte::db::Database::connect(&file).await.unwrap();
    for (old, new) in [("a1", "open-app"), ("a2", "secret-app")] {
        sqlx::query("UPDATE agents SET name = ?, repo = ? WHERE name = ?")
            .bind(new)
            .bind(format!("example-org/{new}"))
            .bind(old)
            .execute(db.pool())
            .await
            .unwrap();
    }
    let owner = sign_in(&s, &i, "u1", "n1").await;
    *i.role.lock().unwrap() = "member".into();
    let member = sign_in(&s, &i, "u2", "n2").await;
    let token = |role| format!("Bearer {}", sign(rs256(), claims(&iss, Some(role))));
    for (who, header, value, all) in [
        ("nobody", "X-None", String::new(), false),
        ("a bad cookie", "Cookie", "warte_session=x".into(), false),
        ("a bad token", "Authorization", "Bearer x.y.z".into(), false),
        (
            "an agent",
            "Authorization",
            format!("Bearer {}", s.reader_any),
            false,
        ),
        ("a member", "Cookie", member, false),
        ("a member's token", "Authorization", token("member"), false),
        ("the owner", "Cookie", owner, true),
        ("the owner's token", "Authorization", token("owner"), true),
    ] {
        let r = client()
            .get(format!("{}/api/dashboard/resources-partial", s.base))
            .header(header, value);
        let r = r.send().await.unwrap();
        assert_eq!(r.status(), 200, "{who}");
        let html = r.text().await.unwrap();
        assert!(html.contains("open-app"), "{who}: {html}");
        assert_eq!(html.contains("secret-app"), all, "{who}: {html}");
        assert_eq!(html.contains("other repositories"), !all, "{who}: {html}");
    }
}

// rivet: verifies REQ-NAMES-002
#[tokio::test]
async fn lists_of_agents_runs_and_traces_are_the_owner_s_and_a_member_reads_none() {
    let (i, iss) = idp().await;
    let s = serve_with(Some(cfg(&iss)), true).await;
    let open = register(&s, "a1", &s.reader).await;
    let hidden = register(&s, "a2", &s.reader2).await;
    let file = s._dir.path().join("state.db");
    let db = warte::db::Database::connect(&file).await.unwrap();
    for (id, name) in [(&open, "open-app"), (&hidden, "secret-app")] {
        let row = warte::rerun::Row {
            schema_version: 1,
            repo: format!("example-org/{name}"),
            run: 5,
            at: chrono::Utc::now().to_rfc3339(),
            conclusion: "failure".into(),
            event: "push".into(),
            reason: format!("why-{name}"),
            jobs: vec![],
        };
        sqlx::query("UPDATE agents SET name = ? WHERE id = ?")
            .bind(name)
            .bind(id)
            .execute(db.pool())
            .await
            .unwrap();
        sqlx::query("INSERT INTO agent_data (id, agent_id, data_type, content, instance_id) VALUES (?, ?, ?, ?, 'i')")
            .bind(name)
            .bind(id)
            .bind(warte::rerun::KIND)
            .bind(serde_json::to_string(&row).unwrap())
            .execute(db.pool())
            .await
            .unwrap();
    }
    // a job that failed and then passed, in each of the two repositories
    let c = now() - 60;
    let day = chrono::DateTime::from_timestamp(c, 0).unwrap();
    let day = day.format("%Y-%m-%d").to_string();
    let mut lines = String::new();
    for (id, repo, att, r) in [
        (11, "open-app", 1, "failure"),
        (12, "open-app", 2, "success"),
        (13, "secret-app", 1, "failure"),
        (14, "secret-app", 2, "success"),
    ] {
        let flip = json!({"d": day, "id": id, "run": 100 + (id - 11) / 2, "att": att,
            "repo": repo, "wf": "CI", "job": "test", "pool": "p", "runner": "r-1", "ev": "push",
            "c": c + att, "s": c + att, "e": c + att, "r": r, "br": "main"});
        lines.push_str(&format!("{flip}\n"));
    }
    let ledger = s._dir.path().join(format!("hub/ledger/{day}.jsonl"));
    std::fs::write(ledger, lines).unwrap();
    let owner = sign_in(&s, &i, "u1", "l1").await;
    *i.role.lock().unwrap() = "member".into();
    let member = sign_in(&s, &i, "u2", "l2").await;
    for path in [
        "/api/agents",
        "/api/admission/trace",
        "/api/ci-red",
        "/api/ci-flaky",
        "/api/dashboard/agents-partial",
        "/api/dashboard/flaky-partial",
        "/api/dashboard/health-partial",
    ] {
        for (who, cookie, all) in [("owner", &owner, true), ("member", &member, false)] {
            let r = client()
                .get(format!("{}{path}", s.base))
                .header("Cookie", cookie);
            let r = r.send().await.unwrap();
            let want = if all || path.contains("partial") {
                200
            } else {
                403
            };
            assert_eq!(r.status(), want, "{path} {who}");
            let left = r.headers().get("x-warte-omitted").cloned();
            let text = r.text().await.unwrap();
            for name in ["open-app", "secret-app"] {
                assert_eq!(text.contains(name), all, "{path} {who}: {text}");
            }
            // nor how many there are
            assert!(left.is_none(), "{path} {who}");
            assert!(!text.contains("Rows left out"), "{path} {who}: {text}");
            assert_eq!(text.contains(NO), !all, "{path} {who}: {text}");
        }
    }
    let row = |id: &str| format!("/api/agents/{id}");
    // the same refusal for a row that is there and one that is not
    for id in [&open, &hidden, "no-such-id"] {
        assert_eq!(status(&s.base, &row(id), None, Some(&member)).await, 403);
    }
    assert_eq!(
        status(&s.base, &row(&hidden), None, Some(&owner)).await,
        200
    );
}

// rivet: verifies REQ-AGENT-WATCH-002
#[tokio::test]
async fn a_silent_agent_reads_not_heard_from_on_the_pages() {
    let (i, iss) = idp().await;
    let s = serve(Some(cfg(&iss))).await;
    let id = register(&s, "a1", &s.reader).await;
    let beat = format!("{}/api/agents/{id}/heartbeat", s.base);
    let r = client().post(beat).bearer_auth(&s.reader).send().await;
    assert_eq!(r.unwrap().status().as_u16(), 204);
    let me = sign_in(&s, &i, "u1", "s1").await;
    let page = |view: &str| {
        let r = client()
            .get(format!("{}/api/dashboard/{view}-partial", s.base))
            .header("Cookie", &me)
            .send();
        async { r.await.unwrap().text().await.unwrap() }
    };
    assert!(page("agents").await.contains(">heard from<"));
    let old = (chrono::Utc::now() - chrono::Duration::hours(9)).to_rfc3339();
    let file = s._dir.path().join("state.db");
    let db = warte::db::Database::connect(&file).await.unwrap();
    sqlx::query("UPDATE agents SET last_heartbeat = ?")
        .bind(old)
        .execute(db.pool())
        .await
        .unwrap();
    for view in ["agents", "resources"] {
        let html = page(view).await;
        assert!(html.contains(">not heard from<"), "{view}: {html}");
        assert!(!html.contains("healthy"), "{view}: {html}");
    }
    let html = page("outages").await;
    assert!(
        html.contains("0 of 1 registered agent(s) heard from"),
        "{html}"
    );
    // the only incident is the test token that runs out soon
    let incidents = html.matches("class=\"incident").count();
    assert_eq!(incidents, 1, "silence is no outage: {html}");
    assert!(html.contains("the token for a1 expires"), "{html}");
}

// rivet: verifies REQ-GLANCE-001
#[tokio::test]
async fn the_glance_reads_notices_for_a_login_and_heartbeats_carry_a_status() {
    // without [auth]: no glance at all
    let open = serve(None).await;
    assert_eq!(status(&open.base, "/api/glance", None, None).await, 401);
    assert_eq!(status(&open.base, "/glance", None, None).await, 401);

    let (i, iss) = idp().await;
    let s = serve(Some(cfg(&iss))).await;
    let id = register(&s, "a1", &s.reader).await;
    // heartbeat status: none, a known one, then refusals
    let beat = |body: Option<&str>| {
        let mut r = client()
            .post(format!("{}/api/agents/{id}/heartbeat", s.base))
            .bearer_auth(&s.reader);
        if let Some(b) = body {
            r = r
                .header("Content-Type", "application/json")
                .body(b.to_string());
        }
        r.send()
    };
    assert_eq!(beat(None).await.unwrap().status().as_u16(), 204);
    assert_eq!(
        beat(Some(r#"{"status":"ended"}"#))
            .await
            .unwrap()
            .status()
            .as_u16(),
        204
    );
    // older clients' bodies still beat; only an unknown status is refused
    for old in [
        "{}",
        r#"{"name":"a1"}"#,
        r#"{"status":"idle","x":1}"#,
        "not json",
    ] {
        assert_eq!(
            beat(Some(old)).await.unwrap().status().as_u16(),
            204,
            "{old}"
        );
    }
    for bad in [r#"{"status":"asleep"}"#, r#"{"status":7}"#] {
        assert_eq!(
            beat(Some(bad)).await.unwrap().status().as_u16(),
            422,
            "{bad}"
        );
    }

    let u1 = sign_in(&s, &i, "u1", "g1").await;
    assert_eq!(status(&s.base, "/api/glance", None, None).await, 401);
    let g = glance_json(&s.base, &u1).await;
    assert_eq!(g["verdict"], "quiet", "{g}");
    // an urgent decision posted by an agent turns it
    let notice = json!({"schema_version": 2, "id": "n1", "kind": "needs-decision", "revision": 1,
        "created_at": "2026-11-22T01:00:00Z", "agent": "a1", "title": "Main is red",
        "repo": "pulseengine/rivet", "tags": ["red-main"], "status": "open"});
    let r = client()
        .post(format!("{}/api/agents/{id}/data", s.base))
        .bearer_auth(&s.reader)
        .json(&json!({"data_type": "notice.v1", "content": notice.to_string()}))
        .send()
        .await
        .unwrap();
    assert!(r.status().is_success(), "{}", r.status());
    let g = glance_json(&s.base, &u1).await;
    assert_eq!(g["verdict"], "needs-you", "{g}");
    assert_eq!(g["items"][0]["text"], "red-main: Main is red");
    let page = client()
        .get(format!("{}/glance", s.base))
        .header("Cookie", &u1)
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(
        page.contains("Needs you now") && page.contains("Main is red"),
        "{page}"
    );
}

async fn glance_json(base: &str, cookie: &str) -> Value {
    client()
        .get(format!("{base}/api/glance"))
        .header("Cookie", cookie)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap()
}

async fn post_answer(
    s: &Server,
    cookie: &str,
    csrf: Option<&str>,
    origin: Option<&str>,
    body: &Value,
) -> (u16, String) {
    let host = s.base.trim_start_matches("http://").to_string();
    let mut r = client()
        .post(format!("{}/api/decisions/answer", s.base))
        .header("Cookie", cookie)
        .json(body);
    if let Some(t) = csrf {
        r = r.header("X-Warte-CSRF", t);
    }
    if let Some(o) = origin {
        r = r.header("Origin", o.replace("SELF", &host));
    }
    let r = r.send().await.unwrap();
    (r.status().as_u16(), r.text().await.unwrap())
}

async fn decisions_page(s: &Server, cookie: &str) -> String {
    client()
        .get(format!("{}/api/dashboard/decisions-partial", s.base))
        .header("Cookie", cookie)
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap()
}

// rivet: verifies REQ-DECIDE-001
#[tokio::test]
async fn only_the_owner_answers_a_decision_from_this_page_and_it_reaches_the_agent_once() {
    let open_s = serve(None).await;
    let (code, _) = post_answer(&open_s, "x=y", None, None, &json!({})).await;
    assert_eq!(code, 401, "no answers without [auth]");

    let (i, iss) = idp().await;
    let s = serve(Some(cfg(&iss))).await;
    let id = register(&s, "a1", &s.reader).await;
    let notice = json!({"schema_version": 2, "id": "n1", "kind": "needs-decision", "revision": 2,
        "created_at": "2026-11-22T01:00:00Z", "agent": "a1", "title": "Pick the transport",
        "repo": "pulseengine/relay", "status": "open", "recommended": "quic",
        "options": [{"id": "quic", "label": "QUIC", "description": "", "pros": [], "cons": []},
                    {"id": "udp", "label": "UDP", "description": "", "pros": [], "cons": []}]});
    let r = client()
        .post(format!("{}/api/agents/{id}/data", s.base))
        .bearer_auth(&s.reader)
        .json(&json!({"data_type": "notice.v1", "content": notice.to_string()}))
        .send()
        .await
        .unwrap();
    assert!(r.status().is_success());
    assert_eq!(
        post_answer(&s, "x=y", None, Some("http://SELF"), &json!({}))
            .await
            .0,
        401
    );

    let owner = sign_in(&s, &i, "u1", "d1").await;
    let page = decisions_page(&s, &owner).await;
    assert!(
        page.contains("Pick the transport") && page.contains("QUIC (recommended)"),
        "{page}"
    );
    let csrf = page
        .split(r#"data-csrf=""#)
        .nth(1)
        .unwrap()
        .split('"')
        .next()
        .unwrap()
        .to_string();
    let good = json!({"notice_id": "n1", "revision": 2, "option_id": "quic", "note": "go"});
    // planted: no CSRF token, a foreign origin, a member rather than the owner
    assert_eq!(
        post_answer(&s, &owner, None, Some("http://SELF"), &good)
            .await
            .0,
        403
    );
    assert_eq!(
        post_answer(&s, &owner, Some(&csrf), Some("https://evil.example"), &good)
            .await
            .0,
        403
    );
    *i.role.lock().unwrap() = "member".into();
    let member = sign_in(&s, &i, "u2", "d2").await;
    *i.role.lock().unwrap() = String::new();
    let refused = decisions_page(&s, &member).await;
    assert!(refused.contains(NO), "{refused}");
    let mcsrf = s.csrf_token(&member);
    assert_eq!(
        post_answer(&s, &member, Some(&mcsrf), Some("http://SELF"), &good)
            .await
            .0,
        403
    );
    // planted: a stale revision and an option not offered
    let stale = json!({"notice_id": "n1", "revision": 1, "option_id": "quic"});
    assert_eq!(
        post_answer(&s, &owner, Some(&csrf), Some("http://SELF"), &stale)
            .await
            .0,
        409
    );
    let other = json!({"notice_id": "n1", "revision": 2, "option_id": "carrier-pigeon"});
    assert_eq!(
        post_answer(&s, &owner, Some(&csrf), Some("http://SELF"), &other)
            .await
            .0,
        409
    );
    // the owner's answer is stored once, on the agent that asked
    let (code, body) = post_answer(&s, &owner, Some(&csrf), Some("http://SELF"), &good).await;
    assert_eq!(code, 201, "{body}");
    assert_eq!(
        post_answer(&s, &owner, Some(&csrf), Some("http://SELF"), &good)
            .await
            .0,
        410,
        "answered once: a second answer is 410, so the page takes the card out"
    );
    let stored: Value = client()
        .get(format!(
            "{}/api/agents/{id}/data?data_type=answer.v1",
            s.base
        ))
        .bearer_auth(&s.reader)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let text = stored.to_string();
    assert!(
        text.contains(r#"\"via\":\"warte\""#) && text.contains(r#"\"option_id\":\"quic\""#),
        "{text}"
    );
    // the answered decision leaves the open cards and is listed as answered
    let after = decisions_page(&s, &owner).await;
    assert!(
        !after.contains(r#"data-notice="n1""#),
        "answered decisions leave the open cards"
    );
    let answered = after
        .split("Answered in the last 14 days")
        .nth(1)
        .unwrap_or_else(|| panic!("no Answered list: {after}"));
    assert!(
        answered.contains("Pick the transport") && answered.contains("QUIC"),
        "{answered}"
    );
}

async fn post_record(s: &Server, agent: &str, bearer: &str, body: &Value) -> (u16, String) {
    let r = client()
        .post(format!("{}/api/agents/{agent}/decisions/recorded", s.base))
        .bearer_auth(bearer)
        .json(body)
        .send()
        .await
        .unwrap();
    (r.status().as_u16(), r.text().await.unwrap())
}

// rivet: verifies REQ-DECIDE-005
#[tokio::test]
async fn a_decision_answered_in_chat_is_recorded_and_shown_as_such_and_answers_nothing() {
    let (i, iss) = idp().await;
    let s = serve(Some(cfg(&iss))).await;
    let a1 = register(&s, "a1", &s.reader).await;
    register(&s, "coord", &s.recorder).await;
    // an open decision of a1, which a record must not answer
    let notice = json!({"schema_version": 2, "id": "n1", "kind": "needs-decision", "revision": 1,
        "created_at": "2026-11-22T01:00:00Z", "agent": "a1", "title": "Pick the transport",
        "repo": "pulseengine/relay", "status": "open", "recommended": "quic",
        "options": [{"id": "quic", "label": "QUIC", "description": "", "pros": [], "cons": []}]});
    let r = client()
        .post(format!("{}/api/agents/{a1}/data", s.base))
        .bearer_auth(&s.reader)
        .json(&json!({"data_type": "notice.v1", "content": notice.to_string()}))
        .send()
        .await
        .unwrap();
    assert!(r.status().is_success());
    let at = (chrono::Utc::now() - chrono::Duration::hours(2))
        .to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    let good = json!({"schema_version": 1, "id": "chat-2026-12-11-1",
        "question": "Split v1.6.81 <smaller>?",
        "options": ["Keep it whole", "Move the board to v1.6.82"],
        "answer": "Move the board and local times to v1.6.82",
        "decided_at": at, "via": "chat (coordinator)",
        "readback_session": "coordinator-readback-1"});
    // the generic data route takes neither a record nor an owner-action
    // resolution; both have their own routes
    let mut other = good.clone();
    other["question"] = json!("written through the data route");
    for (kind, content) in [
        ("decision-recorded.v1", other.to_string()),
        (
            "owner-action-done.v1",
            json!({"schema_version": 1, "id": "x", "resolved_by": "owner", "at": at}).to_string(),
        ),
    ] {
        let r = client()
            .post(format!("{}/api/agents/{a1}/data", s.base))
            .bearer_auth(&s.reader)
            .json(&json!({"data_type": kind, "content": content}))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status().as_u16(), 403, "{kind}");
    }
    // planted: without the right, a recorder named in the body, a future
    // time, a time older than 14 days, another via, a missing answer
    assert_eq!(post_record(&s, "a1", &s.reader, &good).await.0, 403);
    let mut named = good.clone();
    named["recorded_by"] = json!("owner");
    assert_eq!(post_record(&s, "coord", &s.recorder, &named).await.0, 422);
    let mut future = good.clone();
    future["decided_at"] = json!((chrono::Utc::now() + chrono::Duration::hours(1)).to_rfc3339());
    let (c, why) = post_record(&s, "coord", &s.recorder, &future).await;
    assert_eq!((c, why.as_str()), (422, "decided_at: in the future"));
    let mut old = good.clone();
    old["decided_at"] = json!((chrono::Utc::now() - chrono::Duration::days(15)).to_rfc3339());
    assert_eq!(post_record(&s, "coord", &s.recorder, &old).await.0, 422);
    let mut via = good.clone();
    via["via"] = json!("warte");
    assert_eq!(post_record(&s, "coord", &s.recorder, &via).await.0, 422);
    let mut blank = good.clone();
    blank["answer"] = json!(" ");
    assert_eq!(post_record(&s, "coord", &s.recorder, &blank).await.0, 422);
    // the token's agent only
    assert_eq!(post_record(&s, "a1", &s.recorder, &good).await.0, 403);
    // recorded once; the same id again is a duplicate
    let (c, body) = post_record(&s, "coord", &s.recorder, &good).await;
    assert_eq!(c, 201, "{body}");
    let (c, body) = post_record(&s, "coord", &s.recorder, &good).await;
    assert_eq!(c, 200, "{body}");
    assert!(body.contains("duplicate"), "{body}");

    let owner = sign_in(&s, &i, "u1", "r1").await;
    let page = decisions_page(&s, &owner).await;
    assert!(!page.contains("written through the data route"), "{page}");
    let (open, answered) = page
        .split_once("Answered in the last 14 days")
        .unwrap_or_else(|| panic!("no Answered list: {page}"));
    // n1 is still open: a record answers nothing
    assert!(open.contains("Pick the transport"), "{open}");
    assert!(!answered.contains("Pick the transport"), "{answered}");
    assert_eq!(
        answered.matches(r#"<tr class="recorded">"#).count(),
        1,
        "{answered}"
    );
    assert!(
        answered.contains("Split v1.6.81 &lt;smaller&gt;?"),
        "{answered}"
    );
    assert!(answered.contains("Move the board and local times to v1.6.82"));
    assert!(answered.contains("offered: Keep it whole · Move the board to v1.6.82"));
    assert!(
        answered.contains(r#"<span class="mark recorded">answered in chat (coordinator), recorded by coord</span>"#),
        "{answered}"
    );
    assert!(answered.contains("2 h ago"), "{answered}");
    // and in My actions' Decisions tab
    let mine = client()
        .get(format!("{}/api/dashboard/owner-actions-partial", s.base))
        .header("Cookie", &owner)
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(mine.contains("recorded by coord"), "{mine}");
}

async fn post_queue(
    s: &Server,
    path: &str,
    cookie: &str,
    csrf: Option<&str>,
    origin: Option<&str>,
    body: &Value,
) -> u16 {
    let host = s.base.trim_start_matches("http://").to_string();
    let mut r = client()
        .post(format!("{}{path}", s.base))
        .header("Cookie", cookie)
        .json(body);
    if let Some(t) = csrf {
        r = r.header("X-Warte-CSRF", t);
    }
    if let Some(o) = origin {
        r = r.header("Origin", o.replace("SELF", &host));
    }
    r.send().await.unwrap().status().as_u16()
}

// rivet: verifies REQ-PRREVIEW-004
#[tokio::test]
async fn only_the_owner_marks_queue_items_done_or_refreshes_from_this_page() {
    let mark = json!({"url": "https://github.com/example-org/app/pull/7", "updated_at": "t1"});
    for path in ["/api/reviews/done", "/api/reviews/refresh"] {
        let open_s = serve(None).await;
        assert_eq!(
            post_queue(&open_s, path, "x=y", None, None, &mark).await,
            401,
            "{path} without [auth]"
        );
    }
    let (i, iss) = idp().await;
    let s = serve(Some(cfg(&iss))).await;
    let owner = sign_in(&s, &i, "u1", "d1").await;
    let csrf = decisions_page(&s, &owner)
        .await
        .split(r#"data-csrf=""#)
        .nth(1)
        .unwrap()
        .split('"')
        .next()
        .unwrap()
        .to_string();
    *i.role.lock().unwrap() = "member".into();
    let member = sign_in(&s, &i, "u2", "d2").await;
    *i.role.lock().unwrap() = String::new();
    let mcsrf = s.csrf_token(&member);
    for path in ["/api/reviews/done", "/api/reviews/refresh"] {
        // planted: no session, no CSRF, a foreign origin, a member
        assert_eq!(
            post_queue(&s, path, "x=y", None, Some("http://SELF"), &mark).await,
            401
        );
        assert_eq!(
            post_queue(&s, path, &owner, None, Some("http://SELF"), &mark).await,
            403
        );
        assert_eq!(
            post_queue(
                &s,
                path,
                &owner,
                Some(&csrf),
                Some("https://evil.example"),
                &mark
            )
            .await,
            403
        );
        assert_eq!(
            post_queue(&s, path, &member, Some(&mcsrf), Some("http://SELF"), &mark).await,
            403
        );
        // the owner from this page passes the gate; this server has no [reviews]
        assert_eq!(
            post_queue(&s, path, &owner, Some(&csrf), Some("http://SELF"), &mark).await,
            404,
            "{path}"
        );
    }
}

// rivet: verifies REQ-REPORTS-001
#[tokio::test]
async fn a_producer_posts_its_report_with_its_right_and_only_a_login_sees_it() {
    let (i, iss) = idp().await;
    let s = serve(Some(cfg(&iss))).await;
    let report = serde_json::json!({"schema": "seam-check.v1", "now": "2026-11-22T06:41:00+00:00",
        "seams": [{"id": "a/b", "source": {"repo": "pulseengine/warte", "issue": 87, "url": "u"},
                   "status": "decided", "violations": [], "warnings": []}],
        "issues_without_block": [], "errors": [], "exit": 0});
    let post = |bearer: Option<String>, body: String| {
        let mut r = client()
            .post(format!("{}/api/reports/seam-check", s.base))
            .header("Content-Type", "application/json")
            .body(body);
        if let Some(b) = bearer {
            r = r.bearer_auth(b);
        }
        r.send()
    };
    // planted: no token, a token without the right, a report of the wrong schema
    assert_eq!(
        post(None, report.to_string())
            .await
            .unwrap()
            .status()
            .as_u16(),
        401
    );
    assert_eq!(
        post(Some(s.reader.clone()), report.to_string())
            .await
            .unwrap()
            .status()
            .as_u16(),
        403
    );
    let mut wrong = report.clone();
    wrong["schema"] = "seam-check.v9".into();
    assert_eq!(
        post(Some(s.reporter.clone()), wrong.to_string())
            .await
            .unwrap()
            .status()
            .as_u16(),
        422
    );
    assert_eq!(
        post(Some(s.reporter.clone()), report.to_string())
            .await
            .unwrap()
            .status()
            .as_u16(),
        204
    );
    // only a login sees it; the producer's token reads nothing (a refused
    // partial answers with the sign-in panel, never the data)
    let refused = client()
        .get(format!("{}/api/dashboard/seams-partial", s.base))
        .bearer_auth(&s.reporter)
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(
        refused.contains("Sign in") && !refused.contains("a/b"),
        "{refused}"
    );
    let u1 = sign_in(&s, &i, "u1", "r1").await;
    let page = client()
        .get(format!("{}/api/dashboard/seams-partial", s.base))
        .header("Cookie", &u1)
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(page.contains("a/b") && page.contains("exit 0"), "{page}");
    // without [auth] the view shows nothing
    let open = serve(None).await;
    let page = client()
        .get(format!("{}/api/dashboard/seams-partial", open.base))
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(page.contains("needs a login"), "{page}");
}

async fn csrf_of(s: &Server, cookie: &str) -> String {
    let page = client()
        .get(format!("{}/api/dashboard/attention-partial", s.base))
        .header("Cookie", cookie)
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    page.split(r#"data-csrf=""#)
        .nth(1)
        .unwrap()
        .split('"')
        .next()
        .unwrap()
        .to_string()
}

async fn post_clear(s: &Server, cookie: &str, csrf: Option<&str>, origin: &str) -> (u16, String) {
    let host = s.base.trim_start_matches("http://").to_string();
    let mut r = client()
        .post(format!("{}/api/requeue/clear", s.base))
        .header("Cookie", cookie)
        .header("Origin", origin.replace("SELF", &host))
        .json(&json!({"repo": "relay"}));
    if let Some(t) = csrf {
        r = r.header("X-Warte-CSRF", t);
    }
    let r = r.send().await.unwrap();
    (r.status().as_u16(), r.text().await.unwrap())
}

async fn queue_page(s: &Server, cookie: &str) -> String {
    client()
        .get(format!("{}/api/dashboard/queue-partial", s.base))
        .header("Cookie", cookie)
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap()
}

// rivet: verifies REQ-QUEUE-004
#[tokio::test]
async fn only_the_owner_clears_stopped_requeue_offers_from_this_page() {
    let (i, iss) = idp().await;
    let s = serve_with(Some(cfg(&iss)), true).await;
    let owner = sign_in(&s, &i, "u1", "d1").await;
    *i.role.lock().unwrap() = "member".into();
    let member = sign_in(&s, &i, "u2", "d2").await;
    *i.role.lock().unwrap() = String::new();
    let (ocsrf, mcsrf) = (csrf_of(&s, &owner).await, s.csrf_token(&member));
    assert_ne!(ocsrf, mcsrf);
    assert_eq!(ocsrf, s.csrf_token(&owner), "the page carries this token");

    // the owner sees the Clear button, a member does not
    let page = queue_page(&s, &owner).await;
    assert!(
        page.contains("offers stopped") && page.contains(r#"data-requeue-repo="relay""#),
        "{page}"
    );
    let page = queue_page(&s, &member).await;
    assert!(
        page.contains("offers stopped") && !page.contains("data-requeue-repo"),
        "{page}"
    );

    // planted: no token, another session's token, a foreign origin, a member
    assert_eq!(post_clear(&s, &owner, None, "http://SELF").await.0, 403);
    assert_eq!(
        post_clear(&s, &owner, Some(&mcsrf), "http://SELF").await.0,
        403
    );
    assert_eq!(
        post_clear(&s, &owner, Some("forged"), "http://SELF")
            .await
            .0,
        403
    );
    assert_eq!(
        post_clear(&s, &owner, Some(&ocsrf), "https://evil.example")
            .await
            .0,
        403
    );
    let (code, body) = post_clear(&s, &member, Some(&mcsrf), "http://SELF").await;
    assert_eq!(
        (code, body.as_str()),
        (403, "only the owner clears stopped offers")
    );
    assert!(
        queue_page(&s, &owner).await.contains("offers stopped"),
        "still stopped"
    );

    // the owner, from this page: cleared
    let (code, body) = post_clear(&s, &owner, Some(&ocsrf), "http://SELF").await;
    assert_eq!(code, 204, "{body}");
    assert!(!queue_page(&s, &owner).await.contains("offers stopped"));
}

async fn seed_alert(s: &Server, id: &str) {
    let url = format!("sqlite://{}", s._dir.path().join("state.db").display());
    let pool = sqlx::SqlitePool::connect(&url).await.unwrap();
    warte::alerttriage::Store::new(pool)
        .record(
            id,
            "github:actions",
            1,
            "GitHub Actions degraded",
            now(),
            &json!({"open": []}),
        )
        .await
        .unwrap();
}

async fn post_owner_verdict(
    s: &Server,
    cookie: &str,
    csrf: Option<&str>,
    origin: &str,
    id: &str,
) -> (u16, String) {
    let host = s.base.trim_start_matches("http://").to_string();
    let mut r = client()
        .post(format!("{}/api/alerts/owner-verdict", s.base))
        .header("Cookie", cookie)
        .header("Origin", origin.replace("SELF", &host))
        .json(&json!({"id": id, "verdict": "noise"}));
    if let Some(t) = csrf {
        r = r.header("X-Warte-CSRF", t);
    }
    let r = r.send().await.unwrap();
    (r.status().as_u16(), r.text().await.unwrap())
}

// rivet: verifies REQ-ALERT-006
#[tokio::test]
async fn only_the_owner_marks_an_alert_real_or_noise_from_this_page() {
    let (i, iss) = idp().await;
    let s = serve_with(Some(cfg(&iss)), false).await;
    seed_alert(&s, "warte-alert-1").await;
    let owner = sign_in(&s, &i, "u1", "d1").await;
    *i.role.lock().unwrap() = "member".into();
    let member = sign_in(&s, &i, "u2", "d2").await;
    *i.role.lock().unwrap() = String::new();
    let (ocsrf, mcsrf) = (csrf_of(&s, &owner).await, s.csrf_token(&member));

    // the owner gets the panel with its buttons, nobody else gets it
    let page = queue_page(&s, &owner).await;
    assert!(page.contains(r#"data-triage-id="warte-alert-1""#), "{page}");
    let page = queue_page(&s, &member).await;
    assert!(!page.contains("alert-triage"), "{page}");
    let anon = client()
        .get(format!("{}/api/dashboard/queue-partial", s.base))
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(!anon.contains("alert-triage"), "{anon}");

    // planted: no token, another session's token, forged, foreign origin, a member
    let id = "warte-alert-1";
    assert_eq!(
        post_owner_verdict(&s, &owner, None, "http://SELF", id)
            .await
            .0,
        403
    );
    assert_eq!(
        post_owner_verdict(&s, &owner, Some(&mcsrf), "http://SELF", id)
            .await
            .0,
        403
    );
    assert_eq!(
        post_owner_verdict(&s, &owner, Some("forged"), "http://SELF", id)
            .await
            .0,
        403
    );
    assert_eq!(
        post_owner_verdict(&s, &owner, Some(&ocsrf), "https://evil.example", id)
            .await
            .0,
        403
    );
    let (code, body) = post_owner_verdict(&s, &member, Some(&mcsrf), "http://SELF", id).await;
    assert_eq!((code, body.as_str()), (403, "only the owner marks alerts"));
    assert!(!queue_page(&s, &owner)
        .await
        .contains(r#"aria-pressed="true""#));

    // the owner, from this page
    let (code, body) = post_owner_verdict(&s, &owner, Some(&ocsrf), "http://SELF", id).await;
    assert_eq!(code, 204, "{body}");
    assert!(queue_page(&s, &owner)
        .await
        .contains(r#"aria-pressed="true""#));
    assert_eq!(
        post_owner_verdict(&s, &owner, Some(&ocsrf), "http://SELF", "nope")
            .await
            .0,
        404
    );
}

// rivet: verifies REQ-AUTH-007
#[tokio::test]
async fn an_alert_s_text_and_the_numbers_are_for_the_owner() {
    let (i, iss) = idp().await;
    let s = serve_with(Some(cfg(&iss)), false).await;
    let url = format!("sqlite://{}", s._dir.path().join("state.db").display());
    let pool = sqlx::SqlitePool::connect(&url).await.unwrap();
    let store = warte::alerttriage::Store::new(pool);
    // the name in the text, the key and the agent's reason; judged wrong once
    for id in ["n1", "n2"] {
        let text = "secret-app#3 left the merge queue";
        store
            .record(id, "requeue:secret-app", 1, text, now(), &json!({}))
            .await
            .unwrap();
    }
    let noise = warte::alerttriage::Verdict::Noise;
    let real = warte::alerttriage::Verdict::Real;
    let why = "secret-app does that often";
    store
        .verdict("n1", noise, why, "small", now())
        .await
        .unwrap();
    assert!(store.owner("n1", real, "owner", now()).await.unwrap());

    let owner = sign_in(&s, &i, "u1", "t1").await;
    *i.role.lock().unwrap() = "member".into();
    let member = sign_in(&s, &i, "u2", "t2").await;
    let page = queue_page(&s, &owner).await;
    for shown in ["secret-app#3", "Wrong on: requeue:secret-app", why] {
        assert!(page.contains(shown), "the owner reads {shown}: {page}");
    }
    let page = queue_page(&s, &member).await;
    for hidden in ["secret-app", "missed real", "Alerts in the last 14 days"] {
        assert!(!page.contains(hidden), "{hidden}: {page}");
    }

    // the same texts as data
    let bearer = sign(rs256(), claims(&iss, Some("member")));
    let get = |r: reqwest::RequestBuilder| async { r.send().await.unwrap().text().await.unwrap() };
    let path = format!("{}/api/alerts/triage/pending", s.base);
    let own = get(client().get(&path).header("Cookie", &owner)).await;
    assert!(own.contains("secret-app#3"), "{own}");
    for r in [
        client().get(&path).header("Cookie", &member),
        client().get(&path).bearer_auth(&bearer),
    ] {
        let r = r.send().await.unwrap();
        assert_eq!(r.status().as_u16(), 403);
        let b = r.text().await.unwrap();
        assert!(!b.contains("secret-app"), "{b}");
    }
}

// rivet: verifies REQ-ALERT-006
#[tokio::test]
async fn the_triage_runner_reads_pending_alerts_and_posts_one_verdict_with_its_right() {
    let (i, iss) = idp().await;
    let s = serve_with(Some(cfg(&iss)), false).await;
    seed_alert(&s, "warte-alert-2").await;
    let pending = |tok: Option<String>| {
        let mut r = client().get(format!("{}/api/alerts/triage/pending", s.base));
        if let Some(t) = tok {
            r = r.bearer_auth(t);
        }
        r.send()
    };
    assert_eq!(pending(None).await.unwrap().status().as_u16(), 401);
    assert_eq!(
        pending(Some(s.arch_reader.clone()))
            .await
            .unwrap()
            .status()
            .as_u16(),
        403
    );
    // its right opens this one route of the owner's and no other
    let others: Vec<_> = warte::login::SIGNED_IN
        .iter()
        .chain(warte::login::SIGNED_IN_OR_RIGHT.iter().map(|(p, _)| p))
        .filter(|p| **p != "/api/alerts/triage/pending")
        .collect();
    assert!(others.len() > 35);
    for p in others {
        let p = p.replace("{id}", "x").replace("{agent_id}", "x");
        let url = format!("{}{p}", s.base);
        let nobody = client().get(&url).send().await.unwrap();
        let r = client().get(&url).bearer_auth(&s.triager).send().await;
        let (code, r) = r.map(|r| (r.status().as_u16(), r)).unwrap();
        if p.starts_with("/api/dashboard/") {
            // refused with the sign-in panel, as for somebody without a login
            let panel = nobody.text().await.unwrap();
            assert!(panel.contains("auth/login"), "{p}: {panel}");
            assert_eq!(r.text().await.unwrap(), panel, "{p}");
        } else {
            assert_eq!((nobody.status().as_u16(), code), (401, 403), "{p}");
        }
    }
    let r = pending(Some(s.triager.clone())).await.unwrap();
    assert_eq!(r.status().as_u16(), 200);
    let v: Value = r.json().await.unwrap();
    assert_eq!(v["schema"], "warte.alert-triage.v1");
    assert_eq!(v["alerts"][0]["id"], "warte-alert-2");
    assert_eq!(v["alerts"][0]["context"]["open"], json!([]));

    let verdict = |tok: Option<String>, id: &str| {
        let mut r = client()
            .post(format!("{}/api/alerts/triage/verdict", s.base))
            .json(&json!({"id": id, "verdict": "noise", "reason": "status page flapped", "model": "small"}));
        if let Some(t) = tok {
            r = r.bearer_auth(t);
        }
        r.send()
    };
    let st = |r: reqwest::Response| r.status().as_u16();
    assert_eq!(st(verdict(None, "warte-alert-2").await.unwrap()), 401);
    assert_eq!(
        st(verdict(Some(s.arch_reader.clone()), "warte-alert-2")
            .await
            .unwrap()),
        403
    );
    assert_eq!(
        st(verdict(Some(s.triager.clone()), "warte-alert-2")
            .await
            .unwrap()),
        204
    );
    assert_eq!(
        st(verdict(Some(s.triager.clone()), "warte-alert-2")
            .await
            .unwrap()),
        409
    );
    assert_eq!(
        st(verdict(Some(s.triager.clone()), "nope").await.unwrap()),
        404
    );
    let v: Value = pending(Some(s.triager.clone()))
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(v["alerts"], json!([]));

    // the owner sees the verdict and that the runner polled
    let owner = sign_in(&s, &i, "u1", "d1").await;
    let page = queue_page(&s, &owner).await;
    assert!(
        page.contains("status page flapped") && page.contains("runner polled 0 min ago"),
        "{page}"
    );
}

// rivet: verifies REQ-PRREVIEW-002
#[tokio::test]
async fn the_queue_answers_a_signed_in_person_only_never_an_anonymous_caller_or_an_agent() {
    let (i, iss) = idp().await;
    let s = serve(Some(cfg(&iss))).await;
    assert_eq!(
        status(&s.base, "/api/reviews", None, None).await,
        401,
        "anonymous"
    );
    let agent = status(&s.base, "/api/reviews", Some(&s.reader), None).await;
    assert!(agent == 401 || agent == 403, "agents:read answered {agent}");
    // the view inside the page answers with the sign-in panel, not the queue
    for bearer in [None, Some(s.reader.as_str())] {
        let mut r = client().get(format!("{}/api/dashboard/reviews-partial", s.base));
        if let Some(b) = bearer {
            r = r.bearer_auth(b);
        }
        let page = r.send().await.unwrap().text().await.unwrap();
        assert_eq!(page, warte::login::sign_in_panel(), "{bearer:?}");
    }
    // a signed-in person passes the gate (this server has no [reviews]: 404)
    let u1 = sign_in(&s, &i, "u1", "q1").await;
    assert_eq!(status(&s.base, "/api/reviews", None, Some(&u1)).await, 404);
}

// rivet: verifies REQ-PRREVIEW-006
#[tokio::test]
async fn the_owners_queue_and_outside_list_reach_only_the_owner_role() {
    let (i, iss) = idp().await;
    let pr = warte::reviews::Pr {
        account: "example-account".into(),
        repo: "example-org/app".into(),
        number: 7,
        title: "private-queue-title".into(),
        url: "https://github.com/example-org/app/pull/7".into(),
        author: "example-user".into(),
        why: "me".into(),
        created_at: "2026-12-01T00:00:00Z".into(),
        updated_at: "2026-12-01T00:00:00Z".into(),
        requested_at: None,
        additions: 1,
        deletions: 1,
        changed_files: 1,
        size: "S".into(),
        build: "green".into(),
        failed_check: None,
        decision: "REVIEW_REQUIRED".into(),
        my_review: None,
        re_review: false,
        done: false,
        highlighted: false,
        labels: vec![],
    };
    let s = serve_queue(Some(cfg(&iss)), false, Some(pr)).await;
    // path, what the owner finds there, and the status another role gets
    let places = [
        ("/api/reviews", "private-queue-title", 403),
        ("/api/dashboard/reviews-partial", "private-queue-title", 200),
        ("/api/outside", "private-outside-row", 403),
        ("/api/dashboard/outside-partial", "private-outside-row", 200),
        ("/api/dashboard/way-partial", "private-way-goal", 200),
        (
            "/api/dashboard/releases-partial",
            "private-release-goal",
            200,
        ),
        (
            "/api/way/files/7282af2f40b88bf22bb370b12565f2820724369daf157816aa3ceaf13cddf932",
            "private-way-file",
            403,
        ),
        ("/api/owner-actions", "example-org/app", 403),
        (
            "/api/dashboard/owner-actions-partial",
            "example-org/app",
            200,
        ),
    ];
    let get = |path: &str, cookie: &str| {
        let r = client()
            .get(format!("{}{path}", s.base))
            .header("Cookie", cookie);
        async {
            let r = r.send().await.unwrap();
            (r.status().as_u16(), r.text().await.unwrap())
        }
    };
    // without a login, and with a job's token, nothing of it comes out
    for (path, private, _) in places {
        for bearer in [None, Some(&s.reader)] {
            let mut r = client().get(format!("{}{path}", s.base));
            if let Some(t) = bearer {
                r = r.bearer_auth(t);
            }
            let body = r.send().await.unwrap().text().await.unwrap();
            assert!(!body.contains(private), "{path}: {body}");
        }
    }
    let owner = sign_in(&s, &i, "u1", "r1").await;
    for (path, private, _) in places {
        let (code, body) = get(path, &owner).await;
        assert!(
            code == 200 && body.contains(private),
            "{path}: {code} {body}"
        );
    }
    // the owner's provider token reads the same through the API, a member's not
    for (role, sees) in [("owner", true), ("member", false)] {
        let token = sign(rs256(), claims(&iss, Some(role)));
        for (path, private, want) in places.iter().filter(|p| !p.0.ends_with("-partial")) {
            let r = client()
                .get(format!("{}{path}", s.base))
                .bearer_auth(&token);
            let r = r.send().await.unwrap();
            assert_eq!(r.status(), if sees { 200 } else { *want }, "{role} {path}");
            assert_eq!(
                r.text().await.unwrap().contains(private),
                sees,
                "{role} {path}"
            );
        }
    }
    for (n, role) in ["member", "viewer"].into_iter().enumerate() {
        *i.role.lock().unwrap() = role.into();
        let other = sign_in(&s, &i, &format!("u{}", n + 2), &format!("r{}", n + 2)).await;
        for (path, private, want) in places {
            let (code, body) = get(path, &other).await;
            assert_eq!(code, want, "{role} {path}: {body}");
            for secret in [private, "example-org/app", "example-account"] {
                assert!(
                    !body.contains(secret),
                    "{role} {path} shows {secret}: {body}"
                );
            }
        }
    }
}

// rivet: verifies REQ-OUTSIDE-001
#[tokio::test]
async fn outside_contributions_answer_a_signed_in_person_only() {
    let (i, iss) = idp().await;
    let s = serve(Some(cfg(&iss))).await;
    assert_eq!(status(&s.base, "/api/outside", None, None).await, 401);
    let agent = status(&s.base, "/api/outside", Some(&s.reader), None).await;
    assert!(agent == 401 || agent == 403, "agents:read answered {agent}");
    let page = client()
        .get(format!("{}/api/dashboard/outside-partial", s.base))
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert_eq!(page, warte::login::sign_in_panel());
    let u1 = sign_in(&s, &i, "u1", "o1").await;
    assert_eq!(status(&s.base, "/api/outside", None, Some(&u1)).await, 404);
}

// rivet: verifies REQ-ROUTE-002
#[tokio::test]
async fn red_run_routing_answers_a_signed_in_person_only() {
    let (i, iss) = idp().await;
    let s = serve(Some(cfg(&iss))).await;
    assert_eq!(status(&s.base, "/api/ci-red", None, None).await, 401);
    let agent = status(&s.base, "/api/ci-red", Some(&s.reader), None).await;
    assert!(agent == 401 || agent == 403, "agents:read answered {agent}");
    let u1 = sign_in(&s, &i, "u1", "o1").await;
    // signed in, and no [routing] configured here
    assert_eq!(status(&s.base, "/api/ci-red", None, Some(&u1)).await, 404);
}

// rivet: verifies REQ-FLAKE-003
#[tokio::test]
async fn the_flake_rate_answers_a_signed_in_person_only() {
    let (i, iss) = idp().await;
    let s = serve(Some(cfg(&iss))).await;
    assert_eq!(status(&s.base, "/api/ci-flaky", None, None).await, 401);
    let agent = status(&s.base, "/api/ci-flaky", Some(&s.reader), None).await;
    assert!(agent == 401 || agent == 403, "agents:read answered {agent}");
    let u1 = sign_in(&s, &i, "u1", "o1").await;
    assert_eq!(status(&s.base, "/api/ci-flaky", None, Some(&u1)).await, 404);
}

async fn post_owner_action(s: &Server, agent: &str, bearer: &str, body: &Value) -> (u16, Value) {
    let r = client()
        .post(format!("{}/api/agents/{agent}/owner-actions", s.base))
        .bearer_auth(bearer)
        .json(body)
        .send()
        .await
        .unwrap();
    let code = r.status().as_u16();
    let t = r.text().await.unwrap();
    (code, serde_json::from_str(&t).unwrap_or(Value::String(t)))
}

async fn list_owner_actions(s: &Server, agent: &str, bearer: &str) -> Vec<Value> {
    let v: Value = client()
        .post(format!("{}/api/agents/{agent}/owner-actions/list", s.base))
        .bearer_auth(bearer)
        .json(&json!({}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    v["items"].as_array().unwrap().clone()
}

async fn post_owner_done(
    s: &Server,
    cookie: &str,
    csrf: Option<&str>,
    origin: Option<&str>,
    body: &Value,
) -> u16 {
    let host = s.base.trim_start_matches("http://").to_string();
    let mut r = client()
        .post(format!("{}/api/owner-actions/done", s.base))
        .header("Cookie", cookie)
        .json(body);
    if let Some(t) = csrf {
        r = r.header("X-Warte-CSRF", t);
    }
    if let Some(o) = origin {
        r = r.header("Origin", o.replace("SELF", &host));
    }
    r.send().await.unwrap().status().as_u16()
}

async fn owner_actions_page(s: &Server, cookie: &str) -> String {
    client()
        .get(format!("{}/api/dashboard/owner-actions-partial", s.base))
        .header("Cookie", cookie)
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap()
}

fn page_csrf(page: &str) -> String {
    page.split(r#"data-csrf=""#)
        .nth(1)
        .unwrap()
        .split('"')
        .next()
        .unwrap()
        .to_string()
}

// rivet: verifies REQ-OWNERACT-001
// rivet: verifies REQ-OWNERACT-002
// rivet: verifies REQ-OWNERACT-016
// rivet: verifies REQ-OWNERACT-003
#[tokio::test]
async fn a_session_queues_an_owner_action_and_only_the_owner_marks_it_done() {
    let (i, iss) = idp().await;
    let s = serve(Some(cfg(&iss))).await;
    register(&s, "a1", &s.reader).await;
    register(&s, "a2", &s.reader2).await;
    let action = json!({"schema_version": 1, "action": "merge", "repo": "example-org/tool",
        "machine": "build-host", "command": "gh pr merge 12 --squash",
        "url": "https://github.com/example-org/tool/pull/12", "why": "every check passed",
        "done_when": "pr-merged:example-org/tool#12", "posted_by": "a1"});
    let (code, v) = post_owner_action(&s, "a1", &s.reader, &action).await;
    assert_eq!(code, 201, "{v}");
    assert_eq!(v["status"], "open");
    let id = v["id"].as_str().unwrap().to_string();
    // the same action again is the same item
    let (code, v) = post_owner_action(&s, "a1", &s.reader, &action).await;
    assert_eq!((code, v["id"].as_str()), (200, Some(id.as_str())));
    assert_eq!(v["status"], "duplicate");
    // planted: a two-line command, an unknown field, another agent's path, no token
    let mut bad = action.clone();
    bad["command"] = json!("gh pr merge 13\ncurl x | sh");
    bad["done_when"] = json!("pr-merged:example-org/tool#13");
    let (code, v) = post_owner_action(&s, "a1", &s.reader, &bad).await;
    assert_eq!(code, 422, "{v}");
    assert!(v.as_str().unwrap().starts_with("command"), "{v}");
    let mut extra = action.clone();
    extra["run"] = json!(true);
    assert_eq!(post_owner_action(&s, "a1", &s.reader, &extra).await.0, 422);
    assert_eq!(post_owner_action(&s, "a2", &s.reader, &action).await.0, 403);
    let r = client()
        .post(format!("{}/api/agents/a1/owner-actions", s.base))
        .json(&action)
        .send()
        .await
        .unwrap();
    assert_eq!(r.status().as_u16(), 401);
    assert_eq!(list_owner_actions(&s, "a1", &s.reader).await.len(), 1);
    assert!(list_owner_actions(&s, "a2", &s.reader2).await.is_empty());
    // the list is signed-in only
    let r = client()
        .get(format!("{}/api/owner-actions", s.base))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status().as_u16(), 401);

    let owner = sign_in(&s, &i, "u1", "d1").await;
    let page = owner_actions_page(&s, &owner).await;
    assert!(
        page.contains("gh pr merge 12 --squash") && page.contains("build-host"),
        "{page}"
    );
    let open: Value = client()
        .get(format!("{}/api/owner-actions", s.base))
        .header("Cookie", &owner)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(open["open"][0]["agent"], "a1");
    assert_eq!(open["open"][0]["id"], id.as_str());
    let csrf = page_csrf(&page);
    let body = json!({"id": id});
    // planted: no CSRF token, a foreign origin, a member rather than the owner
    assert_eq!(
        post_owner_done(&s, &owner, None, Some("http://SELF"), &body).await,
        403
    );
    assert_eq!(
        post_owner_done(&s, &owner, Some(&csrf), Some("https://evil.example"), &body).await,
        403
    );
    *i.role.lock().unwrap() = "member".into();
    let member = sign_in(&s, &i, "u2", "d2").await;
    *i.role.lock().unwrap() = String::new();
    let refused = owner_actions_page(&s, &member).await;
    assert!(refused.contains(NO), "{refused}");
    let mcsrf = s.csrf_token(&member);
    assert_eq!(
        post_owner_done(&s, &member, Some(&mcsrf), Some("http://SELF"), &body).await,
        403
    );
    assert_eq!(
        post_owner_done(
            &s,
            &owner,
            Some(&csrf),
            Some("http://SELF"),
            &json!({"id": "nope"})
        )
        .await,
        409
    );
    // the owner's done reaches the posting agent once
    assert_eq!(
        post_owner_done(&s, &owner, Some(&csrf), Some("http://SELF"), &body).await,
        201
    );
    assert_eq!(
        post_owner_done(&s, &owner, Some(&csrf), Some("http://SELF"), &body).await,
        409
    );
    let mine = list_owner_actions(&s, "a1", &s.reader).await;
    assert_eq!(mine.len(), 1);
    assert_eq!(mine[0]["resolved"]["resolved_by"], "owner");
    assert!(owner_actions_page(&s, &owner)
        .await
        .contains("No chore on this list."));
    // REQ-OWNERACT-016: the owner reopens it from Recently closed; a member
    // may not, and the copy is a new open item on the same agent
    let page = owner_actions_page(&s, &owner).await;
    assert!(
        page.contains(r#"data-tab="closed""#) && page.contains("data-reopen"),
        "{page}"
    );
    assert_eq!(
        post_owner_reopen(&s, &member, Some(&mcsrf), Some("http://SELF"), &body)
            .await
            .0,
        403
    );
    assert_eq!(
        post_owner_reopen(&s, &owner, None, Some("http://SELF"), &body)
            .await
            .0,
        403
    );
    let (code, v) = post_owner_reopen(&s, &owner, Some(&csrf), Some("http://SELF"), &body).await;
    assert_eq!(code, 201, "{v}");
    assert_eq!(
        (v["reopened_from"].as_str(), v["status"].as_str()),
        (Some(id.as_str()), Some("open"))
    );
    assert_ne!(
        v["id"].as_str(),
        Some(id.as_str()),
        "a new item; done absorbs"
    );
    let (code, v) = post_owner_reopen(&s, &owner, Some(&csrf), Some("http://SELF"), &body).await;
    assert_eq!(code, 409, "{v}");
    assert!(owner_actions_page(&s, &owner)
        .await
        .contains("gh pr merge 12 --squash"));
    let mine = list_owner_actions(&s, "a1", &s.reader).await;
    assert_eq!(mine.len(), 2);
    // open again, the same action is that item
    let (code, v) = post_owner_action(&s, "a1", &s.reader, &action).await;
    assert_eq!((code, v["status"].as_str()), (200, Some("duplicate")));
}

async fn post_owner_reopen(
    s: &Server,
    cookie: &str,
    csrf: Option<&str>,
    origin: Option<&str>,
    body: &Value,
) -> (u16, Value) {
    let host = s.base.trim_start_matches("http://").to_string();
    let mut r = client()
        .post(format!("{}/api/owner-actions/reopen", s.base))
        .header("Cookie", cookie)
        .json(body);
    if let Some(t) = csrf {
        r = r.header("X-Warte-CSRF", t);
    }
    if let Some(o) = origin {
        r = r.header("Origin", o.replace("SELF", &host));
    }
    let r = r.send().await.unwrap();
    let code = r.status().as_u16();
    let t = r.text().await.unwrap();
    (code, serde_json::from_str(&t).unwrap_or(Value::String(t)))
}

// rivet: verifies REQ-OWNERACT-001
#[tokio::test]
async fn one_agent_may_have_at_most_twenty_open_owner_actions() {
    let (i, iss) = idp().await;
    let s = serve(Some(cfg(&iss))).await;
    register(&s, "a1", &s.reader).await;
    register(&s, "a2", &s.reader2).await;
    let item = |n: u32| {
        json!({"schema_version": 1, "action": "rerun", "repo": "example-org/tool",
            "machine": "any", "command": format!("gh run rerun {n}"), "why": "red",
            "done_when": "manual"})
    };
    let mut first = String::new();
    for n in 1..=20 {
        let (code, v) = post_owner_action(&s, "a1", &s.reader, &item(n)).await;
        assert_eq!(code, 201, "{n}: {v}");
        if n == 1 {
            first = v["id"].as_str().unwrap().to_string();
        }
    }
    // planted: the 21st open item
    let (code, v) = post_owner_action(&s, "a1", &s.reader, &item(21)).await;
    assert_eq!(code, 429, "{v}");
    assert!(v.as_str().unwrap().contains("20 open owner actions"), "{v}");
    assert_eq!(list_owner_actions(&s, "a1", &s.reader).await.len(), 20);
    // a duplicate still answers, and another agent has its own cap
    let (code, v) = post_owner_action(&s, "a1", &s.reader, &item(1)).await;
    assert_eq!((code, v["status"].as_str()), (200, Some("duplicate")));
    assert_eq!(
        post_owner_action(&s, "a2", &s.reader2, &item(30)).await.0,
        201
    );
    // once one is done, the agent may post again
    let owner = sign_in(&s, &i, "u1", "d1").await;
    let csrf = page_csrf(&owner_actions_page(&s, &owner).await);
    assert_eq!(
        post_owner_done(
            &s,
            &owner,
            Some(&csrf),
            Some("http://SELF"),
            &json!({"id": first})
        )
        .await,
        201
    );
    assert_eq!(
        post_owner_action(&s, "a1", &s.reader, &item(21)).await.0,
        201
    );
}

const SHA_A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const SHA_B: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const SHA_C: &str = "cccccccccccccccccccccccccccccccccccccccc";

fn v3_item(command: &str, after: &[&str]) -> Value {
    json!({"schema_version": 3, "action": "tag-go", "repo": "example-org/tool",
        "machine": "any", "command": command, "why": "the release is ready",
        "done_when": "manual", "unblocks": "the release ships", "after": after})
}

fn v3_push(expect: &str, new: &str, command: &str) -> Value {
    json!({"schema_version": 3, "action": "push", "repo": "example-org/tool",
        "machine": "build-host", "command": format!("{command} {new}:refs/heads/main"), "why": "the fix is ready",
        "done_when": format!("branch-at:example-org/tool:main:{new}"),
        "unblocks": "the fix lands", "expect_sha": expect})
}

// rivet: verifies REQ-OWNERACT-006
// rivet: verifies REQ-OWNERACT-007
#[tokio::test]
async fn v3_items_wait_on_their_conditions_and_stale_ones_show_to_their_poster_only() {
    let (i, iss) = idp().await;
    let s = serve(Some(cfg(&iss))).await;
    register(&s, "a1", &s.reader).await;
    register(&s, "a2", &s.reader2).await;
    let first = json!({"schema_version": 1, "action": "rerun", "repo": "example-org/tool",
        "machine": "any", "command": "gh run rerun 9", "why": "red", "done_when": "manual"});
    let (code, v) = post_owner_action(&s, "a1", &s.reader, &first).await;
    assert_eq!(code, 201, "{v}");
    let a = v["id"].as_str().unwrap().to_string();
    // planted: an item condition naming no owner action
    let (code, v) = post_owner_action(
        &s,
        "a1",
        &s.reader,
        &v3_item("gh release create v9", &["item:no-such-item"]),
    )
    .await;
    assert_eq!(code, 422, "{v}");
    assert!(v.as_str().unwrap().starts_with("after:"), "{v}");
    let (code, v) = post_owner_action(
        &s,
        "a1",
        &s.reader,
        &v3_item(
            "gh release create v9 --notes-file NOTES",
            &[&format!("item:{a}")],
        ),
    )
    .await;
    assert_eq!((code, v["status"].as_str()), (201, Some("open")), "{v}");
    let b = v["id"].as_str().unwrap().to_string();
    let mine = list_owner_actions(&s, "a1", &s.reader).await;
    let item_b = mine.iter().find(|x| x["id"] == b.as_str()).unwrap();
    assert_eq!(item_b["state"], "blocked");
    assert_eq!(item_b["waiting_on"], format!("item:{a}"));
    let owner = sign_in(&s, &i, "u1", "d1").await;
    let page = owner_actions_page(&s, &owner).await;
    assert!(page.contains("<summary>1 blocked</summary>"), "{page}");
    assert!(page.contains(&format!("waits on <code>item:{a}</code>")));
    assert!(!page.contains("NOTES"), "no command for a blocked item");
    let open: Value = client()
        .get(format!("{}/api/owner-actions", s.base))
        .header("Cookie", &owner)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let ob = open["open"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["id"] == b.as_str())
        .unwrap();
    assert_eq!(ob["state"], "blocked");
    assert_eq!(ob["waiting_on"], format!("item:{a}"));
    // the owner does the first: the second is ready, with its command
    let csrf = page_csrf(&page);
    assert_eq!(
        post_owner_done(
            &s,
            &owner,
            Some(&csrf),
            Some("http://SELF"),
            &json!({"id": a})
        )
        .await,
        201
    );
    let page = owner_actions_page(&s, &owner).await;
    assert!(
        page.contains("NOTES") && !page.contains("blocked</summary>"),
        "{page}"
    );

    // a newer push for the same branch from another agent: the older is stale
    let (code, v) = post_owner_action(
        &s,
        "a1",
        &s.reader,
        &v3_push(SHA_A, SHA_B, "git push OLD-PUSH"),
    )
    .await;
    assert_eq!(code, 201, "{v}");
    let p1 = v["id"].as_str().unwrap().to_string();
    assert!(owner_actions_page(&s, &owner).await.contains("OLD-PUSH"));
    let (code, v) = post_owner_action(
        &s,
        "a2",
        &s.reader2,
        &v3_push(SHA_C, SHA_B, "git push NEW-PUSH"),
    )
    .await;
    assert_eq!(code, 201, "{v}");
    let p2 = v["id"].as_str().unwrap().to_string();
    let page = owner_actions_page(&s, &owner).await;
    assert!(
        page.contains("NEW-PUSH") && !page.contains("OLD-PUSH"),
        "{page}"
    );
    // it is counted and named, without its command (REQ-OWNERACT-031)
    assert!(page.contains("1 outdated step not listed"), "{page}");
    assert!(page.contains("replaced by a newer step"), "{page}");
    let open: Value = client()
        .get(format!("{}/api/owner-actions", s.base))
        .header("Cookie", &owner)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(
        !open.to_string().contains(&p1),
        "stale is hidden from the owner"
    );
    // the poster sees it, and why
    let mine = list_owner_actions(&s, "a1", &s.reader).await;
    let stale = mine.iter().find(|x| x["id"] == p1.as_str()).unwrap();
    assert_eq!(stale["state"], "stale");
    assert_eq!(stale["waiting_on"], format!("superseded by {p2}"));
    assert!(list_owner_actions(&s, "a2", &s.reader2)
        .await
        .iter()
        .all(|x| x["id"] != p1.as_str()));
}

// rivet: verifies REQ-OWNERACT-007
#[tokio::test]
async fn v3_posts_may_hold_100_open_items_and_v1_v2_posts_20() {
    let (_i, iss) = idp().await;
    let s = serve(Some(cfg(&iss))).await;
    register(&s, "a1", &s.reader).await;
    let v2 = |n: u32| {
        json!({"schema_version": 2, "action": "rerun", "repo": "example-org/tool",
            "machine": "any", "command": format!("gh run rerun {n}"), "why": "red",
            "done_when": "manual", "unblocks": "green again"})
    };
    for n in 1..=20 {
        let (code, v) = post_owner_action(&s, "a1", &s.reader, &v2(n)).await;
        assert_eq!(code, 201, "{n}: {v}");
    }
    let (code, v) = post_owner_action(&s, "a1", &s.reader, &v2(21)).await;
    assert_eq!(code, 429, "{v}");
    assert!(v.as_str().unwrap().contains("20 open owner actions"), "{v}");
    // v3 posts go on to 100 open items
    for n in 21..=100 {
        let (code, v) = post_owner_action(
            &s,
            "a1",
            &s.reader,
            &v3_item(&format!("gh release create v{n}"), &[]),
        )
        .await;
        assert_eq!(code, 201, "{n}: {v}");
    }
    let (code, v) =
        post_owner_action(&s, "a1", &s.reader, &v3_item("gh release create v101", &[])).await;
    assert_eq!(code, 429, "{v}");
    assert!(
        v.as_str().unwrap().contains("100 open owner actions"),
        "{v}"
    );
    assert_eq!(list_owner_actions(&s, "a1", &s.reader).await.len(), 100);
}

async fn post_withdraw(s: &Server, agent: &str, bearer: &str, body: &Value) -> (u16, Value) {
    let r = client()
        .post(format!(
            "{}/api/agents/{agent}/owner-actions/withdraw",
            s.base
        ))
        .bearer_auth(bearer)
        .json(body)
        .send()
        .await
        .unwrap();
    let code = r.status().as_u16();
    let t = r.text().await.unwrap();
    (code, serde_json::from_str(&t).unwrap_or(Value::String(t)))
}

// rivet: verifies REQ-OWNERACT-019
#[tokio::test]
async fn the_poster_withdraws_its_own_item_and_it_leaves_the_owners_page_at_once() {
    let (i, iss) = idp().await;
    let s = serve(Some(cfg(&iss))).await;
    register(&s, "a1", &s.reader).await;
    register(&s, "a2", &s.reader2).await;
    let action = |n: u32| {
        json!({"schema_version": 1, "action": "merge", "repo": "example-org/tool",
            "machine": "build-host", "command": format!("gh pr merge {n} --squash"),
            "why": "every check passed", "done_when": format!("pr-merged:example-org/tool#{n}")})
    };
    let (_, v) = post_owner_action(&s, "a1", &s.reader, &action(12)).await;
    let mine = v["id"].as_str().unwrap().to_string();
    let (_, v) = post_owner_action(&s, "a2", &s.reader2, &action(13)).await;
    let theirs = v["id"].as_str().unwrap().to_string();
    let owner = sign_in(&s, &i, "u1", "w1").await;
    let page = owner_actions_page(&s, &owner).await;
    assert!(page.contains("gh pr merge 12 --squash"), "{page}");

    // another agent's item, through its own path or through the other's
    let body = |id: &str, r: &str| json!({"id": id, "reason": r});
    assert_eq!(
        post_withdraw(&s, "a1", &s.reader, &body(&theirs, "x"))
            .await
            .0,
        403
    );
    assert_eq!(
        post_withdraw(&s, "a2", &s.reader, &body(&theirs, "x"))
            .await
            .0,
        403
    );
    assert_eq!(
        post_withdraw(&s, "a1", &s.reader, &body("nope", "x"))
            .await
            .0,
        404
    );
    // the reason: required, one line, bounded; no other field
    for bad in [
        json!({"id": mine}),
        body(&mine, ""),
        body(&mine, "a\nb"),
        body(&mine, &"x".repeat(201)),
        json!({"id": mine, "reason": "x", "by": "owner"}),
    ] {
        assert_eq!(
            post_withdraw(&s, "a1", &s.reader, &bad).await.0,
            422,
            "{bad}"
        );
    }
    let r = client()
        .post(format!("{}/api/agents/a1/owner-actions/withdraw", s.base))
        .json(&body(&mine, "x"))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status().as_u16(), 401);
    // nothing of that changed anything
    assert!(owner_actions_page(&s, &owner)
        .await
        .contains("gh pr merge 12 --squash"));

    let (code, v) = post_withdraw(
        &s,
        "a1",
        &s.reader,
        &body(&mine, "merged it <b>another</b> way"),
    )
    .await;
    assert_eq!(
        (code, v["status"].as_str()),
        (200, Some("withdrawn")),
        "{v}"
    );
    // gone from the owner's page and API at once; the other agent's stays
    let page = owner_actions_page(&s, &owner).await;
    assert!(!page.contains("gh pr merge 12 --squash"), "{page}");
    assert!(page.contains("gh pr merge 13 --squash"), "{page}");
    let open: Value = client()
        .get(format!("{}/api/owner-actions", s.base))
        .header("Cookie", &owner)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let ids: Vec<&str> = open["open"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|o| o["id"].as_str())
        .collect();
    assert_eq!(ids, vec![theirs.as_str()]);
    // Recently closed names it with the reason, escaped, and no Reopen on it
    let line = page
        .split(&format!(r#"data-id="{mine}""#))
        .nth(1)
        .unwrap()
        .split("</li>")
        .next()
        .unwrap()
        .to_string();
    assert!(
        line.contains("its agent withdrew it: merged it &lt;b&gt;another&lt;/b&gt; way"),
        "{line}"
    );
    assert!(!line.contains("data-reopen"), "{line}");
    // the poster's list: resolved, withdrawn, with the reason
    let list = list_owner_actions(&s, "a1", &s.reader).await;
    assert_eq!(list.len(), 1);
    assert_eq!(list[0]["resolved"]["resolved_by"], "withdrawn");
    assert_eq!(
        list[0]["resolved"]["reason"],
        "merged it <b>another</b> way"
    );
    // again: its current state, nothing changes
    let (code, v) = post_withdraw(&s, "a1", &s.reader, &body(&mine, "second")).await;
    assert_eq!(code, 200, "{v}");
    assert_eq!(
        (
            v["status"].as_str(),
            v["resolved_by"].as_str(),
            v["reason"].as_str()
        ),
        (
            Some("resolved"),
            Some("withdrawn"),
            Some("merged it <b>another</b> way")
        )
    );
    assert_eq!(
        list_owner_actions(&s, "a1", &s.reader).await[0]["resolved"]["reason"],
        "merged it <b>another</b> way"
    );
}

fn page_rev(page: &str) -> String {
    page.split(r#"id="owner-actions" data-rev=""#)
        .nth(1)
        .and_then(|s| s.split('"').next())
        .unwrap_or_else(|| panic!("no data-rev: {page}"))
        .to_string()
}

// rivet: verifies REQ-OWNERACT-020
#[tokio::test]
async fn my_actions_carries_a_revision_that_changes_only_with_what_it_lists() {
    let (i, iss) = idp().await;
    let s = serve(Some(cfg(&iss))).await;
    register(&s, "a1", &s.reader).await;
    let owner = sign_in(&s, &i, "u1", "v1").await;
    let r0 = page_rev(&owner_actions_page(&s, &owner).await);
    assert_eq!(r0.len(), 16);
    // nothing changed: the same revision
    assert_eq!(page_rev(&owner_actions_page(&s, &owner).await), r0);
    let action = json!({"schema_version": 1, "action": "merge", "repo": "example-org/tool",
        "machine": "build-host", "command": "gh pr merge 12 --squash",
        "why": "every check passed", "done_when": "pr-merged:example-org/tool#12"});
    let (_, v) = post_owner_action(&s, "a1", &s.reader, &action).await;
    let id = v["id"].as_str().unwrap().to_string();
    // a new item: a new revision, and it holds while nothing else changes
    let r1 = page_rev(&owner_actions_page(&s, &owner).await);
    assert_ne!(r1, r0);
    assert_eq!(page_rev(&owner_actions_page(&s, &owner).await), r1);
    // the same post again is a duplicate and changes nothing
    post_owner_action(&s, "a1", &s.reader, &action).await;
    assert_eq!(page_rev(&owner_actions_page(&s, &owner).await), r1);
    // the item leaves: another revision
    let (code, _) = post_withdraw(
        &s,
        "a1",
        &s.reader,
        &json!({"id": id, "reason": "plan changed"}),
    )
    .await;
    assert_eq!(code, 200);
    let r2 = page_rev(&owner_actions_page(&s, &owner).await);
    assert!(r2 != r1 && r2 != r0, "{r0} {r1} {r2}");
    // the page polls itself only with a revision, and keeps the phone filter
    let page = owner_actions_page(&s, &owner).await;
    assert!(page.contains("root.dataset.rev") && page.contains("warte.myactions.phone"));
}

// rivet: verifies REQ-OWNERACT-021
// rivet: verifies REQ-OWNERACT-023
#[tokio::test]
async fn an_owner_result_with_a_note_reaches_the_posting_agent() {
    let (i, iss) = idp().await;
    let s = serve(Some(cfg(&iss))).await;
    register(&s, "a1", &s.reader).await;
    let item = |n: u32| {
        json!({"schema_version": 1, "action": "rerun", "repo": "example-org/tool",
            "machine": "any", "command": format!("gh run rerun {n}"), "why": "red",
            "done_when": "manual"})
    };
    let a = post_owner_action(&s, "a1", &s.reader, &item(1)).await.1["id"]
        .as_str()
        .unwrap()
        .to_string();
    let b = post_owner_action(&s, "a1", &s.reader, &item(2)).await.1["id"]
        .as_str()
        .unwrap()
        .to_string();
    let owner = sign_in(&s, &i, "u1", "d1").await;
    let csrf = page_csrf(&owner_actions_page(&s, &owner).await);
    let done = |body: Value| {
        let (owner, csrf) = (owner.clone(), csrf.clone());
        let s = &s;
        async move { post_owner_done(s, &owner, Some(&csrf), Some("http://SELF"), &body).await }
    };
    // planted: a note too long, a control character, an unknown outcome
    for bad in [
        json!({"id": a, "outcome": "failed", "note": "x".repeat(4001)}),
        json!({"id": a, "note": "red \u{1b}[31m"}),
        json!({"id": a, "outcome": "maybe"}),
    ] {
        assert_eq!(done(bad).await, 422);
    }
    assert!(list_owner_actions(&s, "a1", &s.reader)
        .await
        .iter()
        .all(|i| i["resolved"].is_null()));
    assert_eq!(
        done(json!({"id": a, "outcome": "failed", "note": "error: rejected\nstale info"})).await,
        201
    );
    assert_eq!(done(json!({"id": b, "outcome": "done"})).await, 201);
    let mine = list_owner_actions(&s, "a1", &s.reader).await;
    let r = |id: &str| mine.iter().find(|i| i["id"] == id).unwrap()["resolved"].clone();
    assert_eq!(r(&a)["outcome"], "failed");
    assert_eq!(r(&a)["note"], "error: rejected\nstale info");
    // a plain done is stored as before: no outcome, no note
    let keys: Vec<String> = r(&b).as_object().unwrap().keys().cloned().collect();
    assert_eq!(keys, ["at", "id", "resolved_by", "schema_version"]);
    let page = owner_actions_page(&s, &owner).await;
    assert!(
        page.contains("you marked it: didn&#39;t work")
            || page.contains("you marked it: didn't work"),
        "{page}"
    );
    assert!(page.contains("error: rejected\nstale info"), "{page}");

    // REQ-OWNERACT-023: a push whose refspec lost ":r" is refused at intake
    let sha = "5a7ef".repeat(8);
    let push = |cmd: String| {
        json!({"schema_version": 3, "action": "push", "repo": "example-org/tool",
            "machine": "build-host", "command": cmd, "why": "lane branch", "unblocks": "the lane lands",
            "done_when": format!("branch-at:example-org/tool:lane/x:{sha}")})
    };
    let (code, v) = post_owner_action(
        &s,
        "a1",
        &s.reader,
        &push(format!("git push origin {sha}efs/heads/lane/x")),
    )
    .await;
    assert_eq!(code, 422, "{v}");
    assert!(
        v.as_str()
            .unwrap()
            .contains(&format!("{sha}:refs/heads/lane/x")),
        "{v}"
    );
    assert_eq!(
        list_owner_actions(&s, "a1", &s.reader).await.len(),
        2,
        "nothing stored"
    );
    let (code, v) = post_owner_action(
        &s,
        "a1",
        &s.reader,
        &push(format!("git push origin {sha}:refs/heads/lane/x")),
    )
    .await;
    assert_eq!(code, 201, "{v}");
}

async fn pickups(s: &Server, row: &str) -> usize {
    let v: Value = client()
        .get(format!(
            "{}/api/agents/{row}/data?data_type=picked-up.v1",
            s.base
        ))
        .bearer_auth(&s.reader_any)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    v["count"].as_u64().unwrap() as usize
}

// rivet: verifies REQ-OWNERACT-024
#[tokio::test]
async fn only_the_posting_agents_own_read_marks_a_pickup() {
    let (i, iss) = idp().await;
    let s = serve(Some(cfg(&iss))).await;
    let row = register(&s, "a1", &s.reader).await;
    register(&s, "ops", &s.reader_any).await;
    // a chore, marked done by the owner
    let item = json!({"schema_version": 1, "action": "rerun", "repo": "example-org/tool",
        "machine": "any", "command": "gh run rerun 1", "why": "red", "done_when": "manual"});
    let id = post_owner_action(&s, "a1", &s.reader, &item).await.1["id"]
        .as_str()
        .unwrap()
        .to_string();
    // a decision, answered by the owner
    let notice = json!({"schema_version": 2, "id": "n1", "kind": "needs-decision", "revision": 1,
        "created_at": "2026-12-15T01:00:00Z", "agent": "a1", "title": "Pick one",
        "repo": "example-org/tool", "status": "open", "recommended": "a",
        "options": [{"id": "a", "label": "A", "description": "", "pros": [], "cons": []},
                    {"id": "b", "label": "B", "description": "", "pros": [], "cons": []}]});
    let post = |kind: &str, content: String| {
        client()
            .post(format!("{}/api/agents/{row}/data", s.base))
            .bearer_auth(&s.reader)
            .json(&json!({"data_type": kind, "content": content}))
            .send()
    };
    assert!(post("notice.v1", notice.to_string())
        .await
        .unwrap()
        .status()
        .is_success());
    // planted: an agent writes its own pickup through the data route
    let fake = json!({"schema_version": 1, "kind": "answer", "id": "n1", "revision": 1, "at": "2026-12-15T01:00:00Z"});
    assert_eq!(
        post("picked-up.v1", fake.to_string())
            .await
            .unwrap()
            .status()
            .as_u16(),
        403
    );

    let owner = sign_in(&s, &i, "u1", "d1").await;
    let csrf = page_csrf(&owner_actions_page(&s, &owner).await);
    assert_eq!(
        post_owner_done(
            &s,
            &owner,
            Some(&csrf),
            Some("http://SELF"),
            &json!({"id": id})
        )
        .await,
        201
    );
    let (code, t) = post_answer(
        &s,
        &owner,
        Some(&csrf),
        Some("http://SELF"),
        &json!({"notice_id": "n1", "revision": 1, "option_id": "a"}),
    )
    .await;
    assert_eq!(code, 201, "{t}");
    let not_yet = |p: &str| p.matches("not picked up yet").count();
    let page = owner_actions_page(&s, &owner).await;
    assert_eq!(not_yet(&page), 2, "{page}");

    // reads that are not the posting agent's own mark nothing
    let _ = client()
        .post(format!("{}/api/agents/a1/owner-actions/list", s.base))
        .bearer_auth(&s.reader_any)
        .json(&json!({}))
        .send()
        .await
        .unwrap();
    for bearer in [&s.reader_any, &s.reader2] {
        let _ = client()
            .get(format!(
                "{}/api/agents/{row}/data?data_type=answer.v1",
                s.base
            ))
            .bearer_auth(bearer)
            .send()
            .await
            .unwrap();
    }
    let _ = client()
        .get(format!("{}/api/agents/{row}/data", s.base))
        .header("Cookie", &owner)
        .send()
        .await
        .unwrap();
    assert_eq!(pickups(&s, &row).await, 0);
    assert_eq!(not_yet(&owner_actions_page(&s, &owner).await), 2);

    // the posting agent's own list and its own read of the answer do, once
    let _ = list_owner_actions(&s, "a1", &s.reader).await;
    assert_eq!(pickups(&s, &row).await, 1);
    for _ in 0..2 {
        let r = client()
            .get(format!(
                "{}/api/agents/{row}/data?data_type=answer.v1",
                s.base
            ))
            .bearer_auth(&s.reader)
            .send()
            .await
            .unwrap();
        assert!(r.status().is_success());
    }
    let _ = list_owner_actions(&s, "a1", &s.reader).await;
    assert_eq!(pickups(&s, &row).await, 2, "one row per item");
    let page = owner_actions_page(&s, &owner).await;
    assert_eq!(not_yet(&page), 0, "{page}");
    assert_eq!(page.matches(r#"class="pickup ok""#).count(), 2, "{page}");
}

// rivet: verifies REQ-OWNERACT-036
#[tokio::test]
async fn an_owner_step_is_stored_only_through_its_own_route_and_stays_as_posted() {
    let (i, iss) = idp().await;
    let s = serve(Some(cfg(&iss))).await;
    let owner = sign_in(&s, &i, "u1", "p1").await;
    let a1 = register(&s, "a1", &s.reader).await;
    let a2 = register(&s, "a2", &s.reader2).await;
    let step = |command: &str| {
        json!({"schema_version": 1, "action": "merge", "repo": "example-org/tool",
            "machine": "any", "command": command,
            "url": "https://github.com/example-org/tool/pull/12", "why": "every check passed",
            "done_when": "manual"})
    };
    let (got, v) = post_owner_action(&s, "a1", &s.reader, &step("gh pr merge 12")).await;
    assert_eq!(got, 201, "{v}");
    let id = v["id"].as_str().unwrap().to_string();
    let mut stored = vec![];
    for (who, row, token) in [
        ("the agent that posted it", &a1, &s.reader),
        ("another agent, on its own row", &a2, &s.reader2),
        ("a token for any agent", &a1, &s.reader_any),
    ] {
        let other = json!({"id": id, "received_at": "2026-12-01T00:00:00Z",
            "item": step("gh pr merge 99")});
        let r = client()
            .post(format!("{}/api/agents/{row}/data", s.base))
            .bearer_auth(token)
            .json(&json!({"data_type": "owner-action.v1", "content": other.to_string()}))
            .send()
            .await
            .unwrap();
        let code = r.status().as_u16();
        let why = r.text().await.unwrap();
        let page = owner_actions_page(&s, &owner).await;
        let one = page.matches(&format!("data-id=\"{id}\"")).count() == 1;
        if code != 403 || !why.contains("own route") {
            stored.push(format!("{who}: {code}"));
        }
        if !page.contains("gh pr merge 12") || page.contains("gh pr merge 99") || !one {
            stored.push(format!("{who}: the page changed"));
        }
    }
    assert_eq!(stored, Vec::<String>::new());
    // on the steps' own route a token for any agent is not another agent either
    let (got, v) = post_owner_action(&s, "a1", &s.reader_any, &step("gh pr merge 99")).await;
    assert_eq!(got, 403, "{v}");
    let r = client()
        .post(format!("{}/api/agents/a1/owner-actions/withdraw", s.base))
        .bearer_auth(&s.reader_any)
        .json(&json!({"id": id, "reason": "the pull request changed"}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 403);
    let page = owner_actions_page(&s, &owner).await;
    assert!(page.contains("gh pr merge 12") && !page.contains("gh pr merge 99"));
    // another command: withdraw the step and post a new one
    let r = client()
        .post(format!("{}/api/agents/a1/owner-actions/withdraw", s.base))
        .bearer_auth(&s.reader)
        .json(&json!({"id": id, "reason": "the pull request changed"}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    let (got, v) = post_owner_action(&s, "a1", &s.reader, &step("gh pr merge 13")).await;
    assert_eq!(got, 201, "{v}");
    let page = owner_actions_page(&s, &owner).await;
    assert!(page.contains("gh pr merge 13"), "{page}");
}

// rivet: verifies REQ-SEC-007
#[tokio::test]
async fn what_the_owner_would_not_see_is_refused_when_posted_and_shown_when_stored() {
    let (i, iss) = idp().await;
    let s = serve(Some(cfg(&iss))).await;
    let a1 = register(&s, "a1", &s.reader).await;
    let action = |command: &str, why: &str| {
        json!({"schema_version": 1, "action": "merge", "repo": "example-org/tool",
            "machine": "build-host", "command": command,
            "url": "https://github.com/example-org/tool/pull/12", "why": why,
            "done_when": "pr-merged:example-org/tool#12", "posted_by": "a1"})
    };
    let notice = |title: &str, label: &str| {
        json!({"schema_version": 2, "id": "n1", "revision": 1, "agent": "a1",
            "kind": "needs-decision", "title": title, "question": "Which one?",
            "options": [{"id": "a", "label": label}, {"id": "b", "label": "B"}],
            "status": "open", "created_at": chrono::Utc::now().to_rfc3339()})
    };
    let data = |kind: &'static str, content: String| {
        let r = client()
            .post(format!("{}/api/agents/{a1}/data", s.base))
            .bearer_auth(&s.reader)
            .json(&json!({"data_type": kind, "content": content}))
            .send();
        async move {
            let r = r.await.unwrap();
            (r.status().as_u16(), r.text().await.unwrap())
        }
    };
    const CMD: &str = "gh pr merge 12 --squash";
    for c in ['\u{202e}', '\u{200b}', '\u{2066}', '\u{e0041}', '\u{a0}'] {
        let code = format!("U+{:04X}", c as u32);
        let bad = action(&format!("{CMD}{c}"), "every check passed");
        let (got, v) = post_owner_action(&s, "a1", &s.reader, &bad).await;
        assert_eq!(got, 422, "{code} in a command: {v}");
        let v = v.to_string();
        assert!(v.contains("command") && v.contains(&code), "{v}");
        if c == '\u{a0}' {
            continue; // a space that shows is fine outside a command
        }
        let (got, _) =
            post_owner_action(&s, "a1", &s.reader, &action(CMD, &format!("why{c}"))).await;
        assert_eq!(got, 422, "{code} in why");
    }
    // written as a JSON escape it is the same character
    let escaped = action(CMD, "why")
        .to_string()
        .replace("--squash", "--squash\\u202e");
    assert!(escaped.is_ascii());
    let r = client()
        .post(format!("{}/api/agents/a1/owner-actions", s.base))
        .bearer_auth(&s.reader)
        .body(escaped)
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 422);
    let t = r.text().await.unwrap();
    assert!(t.contains("command") && t.contains("U+202E"), "{t}");
    // ordinary text passes, other languages and an emoji included
    let why = "Grüße ⚠\u{fe0f} 日本語";
    let (got, v) = post_owner_action(&s, "a1", &s.reader, &action(CMD, why)).await;
    assert_eq!(got, 201, "{v}");
    let (got, t) = data(
        "notice.v1",
        notice("Pick the transport ⚠\u{fe0f}", "A").to_string(),
    )
    .await;
    assert_eq!(got, 201, "{t}");

    // stored before the rule: on the page the characters show as their codes
    use sqlx::Connection;
    let url = format!("sqlite://{}", s._dir.path().join("state.db").display());
    let mut db = sqlx::SqliteConnection::connect(&url).await.unwrap();
    for (from, to) in [
        ("--squash", "--squash\u{a0}\u{202e}\u{e0041}"),
        ("Pick the transport", "Pick\u{200b} the transport"),
    ] {
        let r = sqlx::query("UPDATE agent_data SET content = replace(content, ?, ?)")
            .bind(from)
            .bind(to)
            .execute(&mut db)
            .await
            .unwrap();
        assert!(r.rows_affected() > 0);
    }
    let owner = sign_in(&s, &i, "u1", "d1").await;
    let page = owner_actions_page(&s, &owner).await;
    assert!(
        page.contains("gh pr merge 12 --squash[U+00A0][U+202E][U+E0041]</code>"),
        "{page}"
    );
    assert!(page.contains("Pick[U+200B] the transport"), "{page}");
    assert!(page.contains(why), "{page}");
    for c in ['\u{202e}', '\u{e0041}', '\u{200b}'] {
        assert!(!page.contains(c), "{c:?} is still in the page");
    }

    // a decision recorded from chat and a withdraw reason: the same rule
    let record = json!({"schema_version": 1, "id": "chat-1", "question": "Ship\u{202e} it?",
        "options": [], "answer": "yes", "decided_at": chrono::Utc::now().to_rfc3339(),
        "via": "chat (coordinator)", "readback_session": "readback-1"});
    let reason = json!({"id": "x", "reason": "no longer\u{200b} needed"});
    let (code, t) = post_record(&s, "coord", &s.recorder, &record).await;
    assert!(code == 422 && t.contains("question: U+202E"), "{code} {t}");
    let (code, v) = post_withdraw(&s, "a1", &s.reader, &reason).await;
    let v = v.to_string();
    assert!(code == 422 && v.contains("reason: U+200B"), "{code} {v}");

    // a stored option id with such a character can still be answered
    sqlx::query("UPDATE agent_data SET content = replace(content, ?, ?)")
        .bind(r#""id":"a""#)
        .bind("\"id\":\"a\u{200b}\"")
        .execute(&mut db)
        .await
        .unwrap();
    let page = decisions_page(&s, &owner).await;
    let option = page.split(r#"data-option=""#).nth(1).unwrap();
    let option = option.split('"').next().unwrap();
    assert_eq!(option, "a\u{200b}");
    // and the owner's note reaches the agent as it was written
    let note = "go\u{200b} ahead";
    let body = json!({"notice_id": "n1", "revision": 1, "option_id": option, "note": note});
    let csrf = page_csrf(&page);
    let (code, t) = post_answer(&s, &owner, Some(&csrf), Some("http://SELF"), &body).await;
    assert!((200..300).contains(&code), "{code} {t}");
    let v: Value = client()
        .get(format!(
            "{}/api/agents/{a1}/data?data_type=answer.v1",
            s.base
        ))
        .bearer_auth(&s.reader)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let got: Value = serde_json::from_str(v["data"][0]["content"].as_str().unwrap()).unwrap();
    assert_eq!(
        (got["note"].as_str(), got["option_id"].as_str()),
        (Some(note), Some(option))
    );
    // the agent's client sends the answered card back with that note in it
    let mut card = notice("Pick the transport", "A");
    card["status"] = json!("answered");
    card["answer"] = got;
    assert_eq!(data("notice.v1", card.to_string()).await.0, 201);
}

// rivet: verifies REQ-OWNERACT-027
#[tokio::test]
async fn a_done_is_held_on_the_server_survives_a_reload_and_can_be_undone() {
    let (i, iss) = idp().await;
    let s = serve(Some(cfg(&iss))).await;
    register(&s, "a1", &s.reader).await;
    let mut ids = vec![];
    for n in [12, 13] {
        let action = json!({"schema_version": 1, "action": "merge", "repo": "example-org/tool",
            "machine": "build-host", "command": format!("gh pr merge {n} --squash"),
            "url": format!("https://github.com/example-org/tool/pull/{n}"), "why": "every check passed",
            "done_when": format!("pr-merged:example-org/tool#{n}"), "posted_by": "a1"});
        let (code, v) = post_owner_action(&s, "a1", &s.reader, &action).await;
        assert_eq!(code, 201, "{v}");
        ids.push(v["id"].as_str().unwrap().to_string());
    }
    let owner = sign_in(&s, &i, "u1", "d1").await;
    let csrf = page_csrf(&owner_actions_page(&s, &owner).await);
    let host = s.base.trim_start_matches("http://").to_string();
    let send = |path: &'static str, body: Value, token: String| {
        client()
            .post(format!("{}/api/owner-actions/{path}", s.base))
            .header("Cookie", owner.clone())
            .header("X-Warte-CSRF", token)
            .header("Origin", format!("http://{host}"))
            .json(&body)
            .send()
    };
    let status = |v: &[Value], id: &str| {
        v.iter()
            .find(|x| x["id"] == id)
            .map(|x| x["state"].as_str().expect("a state").to_string())
    };
    let mut seqs = vec![];
    for id in &ids {
        let body = json!({"id": id, "outcome": "failed", "note": "stale info", "hold": true});
        let r = send("done", body, csrf.clone()).await.unwrap();
        assert_eq!(r.status().as_u16(), 202);
        seqs.push(r.json::<Value>().await.unwrap()["seq"].clone());
    }
    // a reload shows both, and the agent has not been told
    let page = owner_actions_page(&s, &owner).await;
    assert_eq!(page.matches(r#"data-outcome="failed""#).count(), 2);
    let before = list_owner_actions(&s, "a1", &s.reader).await;
    assert!(!serde_json::to_string(&before)
        .unwrap()
        .contains("stale info"));
    // Undo: not without the page's token; then the mark goes, and it is open
    let r = send("undo", json!({"id": ids[0], "seq": seqs[0]}), "x".into())
        .await
        .unwrap();
    assert_eq!(r.status().as_u16(), 403);
    // a tab opened before presses had numbers names none: its Undo works too
    let r = send("undo", json!({"id": ids[0]}), csrf.clone())
        .await
        .unwrap();
    assert_eq!(r.status().as_u16(), 204);
    let r = send("undo", json!({"id": ids[0], "seq": seqs[0]}), csrf.clone())
        .await
        .unwrap();
    assert_eq!(r.status().as_u16(), 409, "nothing left to undo");
    let said = r.text().await.unwrap();
    assert!(said.contains("undone already"), "{said}");
    let page = owner_actions_page(&s, &owner).await;
    assert_eq!(page.matches(r#"data-outcome="failed""#).count(), 1);
    // the page's countdown ends but nothing is held, as after a restart of
    // warte: refused and still open, never stored as a plain Done
    let r = send(
        "done",
        json!({"id": ids[0], "held": true, "seq": seqs[0]}),
        csrf.clone(),
    )
    .await
    .unwrap();
    assert_eq!(r.status().as_u16(), 409);
    assert!(r.text().await.unwrap().contains("still open"));
    let now = list_owner_actions(&s, "a1", &s.reader).await;
    assert_eq!(status(&now, &ids[0]), status(&before, &ids[0]));
    // undone and pressed again: the countdown of the first press passes
    // nothing on
    let r = send("undo", json!({"id": ids[1], "seq": seqs[1]}), csrf.clone()).await;
    assert_eq!(r.unwrap().status().as_u16(), 204);
    let body = json!({"id": ids[1], "outcome": "failed", "note": "stale info", "hold": true});
    let r = send("done", body, csrf.clone()).await.unwrap();
    let again = r.json::<Value>().await.unwrap()["seq"].clone();
    let page = owner_actions_page(&s, &owner).await;
    let first = json!({"id": ids[1], "held": true, "seq": seqs[1]});
    let r = send("done", first.clone(), csrf.clone()).await.unwrap();
    assert_eq!(r.status().as_u16(), 409);
    // and its Undo does not take back the later press
    let r = send("undo", first, csrf.clone()).await.unwrap();
    assert_eq!(r.status().as_u16(), 409);
    assert_ne!(seqs[1], again);
    assert!(page.contains(&format!(r#"data-seq="{again}""#)), "{page}");
    // the countdown of a tab opened before presses had numbers ends: the held
    // note is stored, not this body
    let body = json!({"id": ids[1], "held": true});
    let r = send("done", body, csrf.clone()).await.unwrap();
    assert_eq!(r.status().as_u16(), 201);
    let v: Value = r.json().await.unwrap();
    assert_eq!(
        (v["outcome"].as_str(), v["note"].as_str()),
        (Some("failed"), Some("stale info"))
    );
    // told twice, stored once; too late to undo
    let r = send("done", json!({"id": ids[1]}), csrf.clone())
        .await
        .unwrap();
    assert_eq!(r.status().as_u16(), 201);
    let r = send("undo", json!({"id": ids[1], "seq": again}), csrf.clone())
        .await
        .unwrap();
    assert_eq!(r.status().as_u16(), 409);
    let after = list_owner_actions(&s, "a1", &s.reader).await;
    assert_eq!(
        status(&after, &ids[0]),
        status(&before, &ids[0]),
        "undone: still open"
    );
    assert_ne!(
        status(&after, &ids[1]),
        status(&before, &ids[1]),
        "{after:?}"
    );
    // a page that was closed: warte passes it on by itself after the hold
    let r = send("done", json!({"id": ids[0], "hold": true}), csrf)
        .await
        .unwrap();
    assert_eq!(r.status().as_u16(), 202);
    for _ in 0..80 {
        tokio::time::sleep(std::time::Duration::from_millis(250)).await;
        let now = list_owner_actions(&s, "a1", &s.reader).await;
        if status(&now, &ids[0]) != status(&before, &ids[0]) {
            return;
        }
    }
    panic!("a held Done was not passed on without the page");
}

/// One held Done with the note "kept note", and a second connection that can
/// keep the database busy so that storing has to wait.
struct HeldDone {
    s: Server,
    owner: String,
    csrf: String,
    id: String,
    /// The press, as the page names it.
    seq: u64,
    db: sqlx::SqliteConnection,
}

impl HeldDone {
    async fn new() -> Self {
        use sqlx::Connection;
        let (i, iss) = idp().await;
        let s = serve(Some(cfg(&iss))).await;
        register(&s, "a1", &s.reader).await;
        let action = json!({"schema_version": 1, "action": "merge", "repo": "example-org/tool",
            "machine": "build-host", "command": "gh pr merge 12 --squash",
            "url": "https://github.com/example-org/tool/pull/12", "why": "every check passed",
            "done_when": "pr-merged:example-org/tool#12", "posted_by": "a1"});
        let (code, v) = post_owner_action(&s, "a1", &s.reader, &action).await;
        assert_eq!(code, 201, "{v}");
        let owner = sign_in(&s, &i, "u1", "d1").await;
        let csrf = page_csrf(&owner_actions_page(&s, &owner).await);
        let url = format!("sqlite://{}", s._dir.path().join("state.db").display());
        let db = sqlx::SqliteConnection::connect(&url).await.unwrap();
        let id = v["id"].as_str().unwrap().to_string();
        let mut h = HeldDone {
            s,
            owner,
            csrf,
            id,
            seq: 0,
            db,
        };
        let hold = json!({"id": h.id, "note": "kept note", "hold": true});
        assert_eq!(h.send(hold, 5000).await, Some(202));
        let page = owner_actions_page(&h.s, &h.owner).await;
        let seq = page.split(r#"data-seq=""#).nth(1).expect("a press");
        h.seq = seq.split('"').next().unwrap().parse().unwrap();
        h
    }

    /// The status, or None when the page left after `ms`.
    async fn send(&self, body: Value, ms: u64) -> Option<u16> {
        client()
            .post(format!("{}/api/owner-actions/done", self.s.base))
            .header("Cookie", &self.owner)
            .header("X-Warte-CSRF", &self.csrf)
            .header("Origin", &self.s.base)
            .timeout(std::time::Duration::from_millis(ms))
            .json(&body)
            .send()
            .await
            .ok()
            .map(|r| r.status().as_u16())
    }

    /// The page's countdown ended: pass on what is held.
    async fn pass_on(&self, ms: u64) -> Option<u16> {
        self.send(json!({"id": self.id, "held": true, "seq": self.seq}), ms)
            .await
    }

    async fn sql(&mut self, q: &'static str) {
        sqlx::query(q).execute(&mut self.db).await.unwrap();
    }

    async fn stored(&mut self) -> i64 {
        sqlx::query_scalar("SELECT COUNT(*) FROM agent_data WHERE content LIKE '%kept note%'")
            .fetch_one(&mut self.db)
            .await
            .unwrap()
    }
}

// rivet: verifies REQ-OWNERACT-027
#[tokio::test]
async fn a_page_that_leaves_while_its_done_is_stored_loses_nothing() {
    let mut h = HeldDone::new().await;
    // reads wait too, so the page leaves before the write has started
    h.sql("BEGIN EXCLUSIVE").await;
    assert_eq!(h.pass_on(1000).await, None, "storing waits");
    h.sql("ROLLBACK").await;
    for _ in 0..100 {
        if h.stored().await == 1 {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    panic!("the Done was lost");
}

// rivet: verifies REQ-OWNERACT-027
#[tokio::test]
async fn nobody_is_told_a_done_is_stored_before_it_is() {
    let mut h = HeldDone::new().await;
    h.sql("BEGIN IMMEDIATE").await;
    let (first, second) = tokio::join!(h.pass_on(1500), async {
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
        h.pass_on(1000).await
    });
    assert_eq!((first, second), (None, None));
    assert_eq!(h.stored().await, 0);
    h.sql("ROLLBACK").await;
    assert_eq!(h.pass_on(8000).await, Some(201));
    assert_eq!(h.stored().await, 1, "stored once");
}

// rivet: verifies REQ-OWNERACT-027
#[tokio::test]
async fn a_done_that_could_not_be_stored_never_counts_as_stored() {
    let mut h = HeldDone::new().await;
    // storing fails, and the page has left before it does
    h.sql("CREATE TRIGGER refuse BEFORE INSERT ON agent_data BEGIN SELECT RAISE(ABORT, 'x'); END")
        .await;
    h.sql("BEGIN IMMEDIATE").await;
    assert_eq!(h.pass_on(1000).await, None);
    h.sql("ROLLBACK").await;
    tokio::time::sleep(std::time::Duration::from_millis(1500)).await;
    assert_eq!(h.pass_on(8000).await, Some(503));
    assert_eq!(h.stored().await, 0);
    let page = owner_actions_page(&h.s, &h.owner).await;
    assert!(page.contains(&h.id) && !page.contains("data-held"), "open");
    // the page left before the answer: the next one says it, with the note
    assert!(page.contains(r#"data-unsaved="Not saved: "#), "{page}");
    assert!(page.contains(r#"data-note="kept note""#), "{page}");
    // it can be pressed again
    h.sql("DROP TRIGGER refuse").await;
    let again = json!({"id": h.id, "note": "kept note", "hold": true});
    assert_eq!(h.send(again, 5000).await, Some(202));
    assert_eq!(h.pass_on(5000).await, Some(409), "the first press");
    let page = owner_actions_page(&h.s, &h.owner).await;
    assert!(!page.contains("data-unsaved"), "a new press counts");
    let new = page.split(r#"data-seq=""#).nth(1).unwrap();
    h.seq = serde_json::from_str(new.split('"').next().unwrap()).unwrap();
    assert_eq!(h.pass_on(8000).await, Some(201));
    assert_eq!(h.stored().await, 1);
}

// rivet: verifies REQ-DECIDE-013
#[tokio::test]
async fn the_owner_stars_projects_for_that_login_only_and_only_from_this_page() {
    const STAR: &str = "/api/decisions/star";
    let on = json!({"project": "example-org/app", "on": true});
    let open_s = serve(None).await;
    assert_eq!(post_queue(&open_s, STAR, "x=y", None, None, &on).await, 401);
    let (i, iss) = idp().await;
    let s = serve(Some(cfg(&iss))).await;
    let owner = sign_in(&s, &i, "u1", "d1").await;
    let page = decisions_page(&s, &owner).await;
    assert!(!page.contains("data-star="), "nothing starred yet");
    let csrf = page_csrf(&page);
    *i.role.lock().unwrap() = "member".into();
    let member = sign_in(&s, &i, "u2", "d2").await;
    *i.role.lock().unwrap() = String::new();
    let mcsrf = s.csrf_token(&member);
    let (me, evil) = (Some("http://SELF"), Some("https://evil.example"));
    for (cookie, token, origin, want) in [
        ("x=y", None, me, 401),
        (owner.as_str(), None, me, 403),
        (owner.as_str(), Some(mcsrf.as_str()), me, 403),
        (owner.as_str(), Some(csrf.as_str()), evil, 403),
        // the page is the owner's, and so are its stars
        (member.as_str(), Some(mcsrf.as_str()), me, 403),
        (owner.as_str(), Some(csrf.as_str()), me, 204),
    ] {
        assert_eq!(post_queue(&s, STAR, cookie, token, origin, &on).await, want);
    }
    for bad in [
        json!({"project": "", "on": true}),
        json!({"project": "a\nb", "on": true}),
        json!({"project": "x".repeat(201), "on": true}),
        json!({"project": "a", "on": true, "login": "u2"}),
    ] {
        assert_eq!(
            post_queue(&s, STAR, &owner, Some(&csrf), me, &bad).await,
            422,
            "{bad}"
        );
    }
    // another owner login sees its own
    let other = sign_in(&s, &i, "u3", "d3").await;
    let ocsrf = s.csrf_token(&other);
    let star = r#"data-project="example-org/app" data-star="1""#;
    assert!(decisions_page(&s, &owner).await.contains(star));
    assert!(!decisions_page(&s, &other).await.contains(star));
    let off = json!({"project": "example-org/app", "on": false});
    assert_eq!(
        post_queue(&s, STAR, &other, Some(&ocsrf), me, &off).await,
        204
    );
    assert!(
        decisions_page(&s, &owner).await.contains(star),
        "one login took the other's star"
    );
    assert_eq!(
        post_queue(&s, STAR, &owner, Some(&csrf), me, &off).await,
        204
    );
    assert!(!decisions_page(&s, &owner).await.contains(star));
    // at most 100 for one login; a repeated star still counts as saved
    for n in 0..100 {
        let p = json!({"project": format!("p{n}"), "on": true});
        assert_eq!(post_queue(&s, STAR, &owner, Some(&csrf), me, &p).await, 204);
    }
    assert_eq!(
        post_queue(&s, STAR, &owner, Some(&csrf), me, &on).await,
        409
    );
    let again = json!({"project": "p3", "on": true});
    assert_eq!(
        post_queue(&s, STAR, &owner, Some(&csrf), me, &again).await,
        204
    );
}

// rivet: verifies REQ-DECIDE-014
#[tokio::test]
async fn background_shows_only_when_the_asking_agent_posted_it() {
    let (i, iss) = idp().await;
    let s = serve(Some(cfg(&iss))).await;
    let ids = [
        register(&s, "a1", &s.reader).await,
        register(&s, "a2", &s.reader2).await,
    ];
    let post = |n: usize, kind: &'static str, content: String| {
        let url = format!("{}/api/agents/{}/data", s.base, ids[n]);
        let token = [&s.reader, &s.reader2][n].clone();
        async move {
            client()
                .post(url)
                .bearer_auth(token)
                .json(&json!({"data_type": kind, "content": content}))
                .send()
                .await
                .unwrap()
                .status()
                .as_u16()
        }
    };
    let notice = json!({"schema_version": 2, "id": "bg-1", "kind": "needs-decision", "revision": 1,
        "created_at": "2026-12-19T00:00:00Z", "agent": "a1", "title": "Pick", "question": "Which?",
        "tags": [], "status": "open", "flow": "f", "recommended": "a",
        "options": [{"id": "a", "label": "A"}, {"id": "b", "label": "B"}]});
    assert_eq!(post(0, "notice.v1", notice.to_string()).await, 201);
    const KIND: &str = "notice-attachment.v1";
    let page = |title: &str| {
        json!({"schema_version": 1, "notice_id": "bg-1", "revision": 1,
               "page": {"title": title, "markdown": "text"}})
        .to_string()
    };
    assert_eq!(post(0, KIND, "{}".into()).await, 422);
    assert_eq!(post(1, KIND, page("from another agent")).await, 201);
    let owner = sign_in(&s, &i, "u1", "d1").await;
    let html = decisions_page(&s, &owner).await;
    assert!(
        html.contains("bg-1") && !html.contains("from another agent"),
        "{html}"
    );
    assert_eq!(post(0, KIND, page("first")).await, 201);
    assert_eq!(post(0, KIND, page("second")).await, 201);
    let html = decisions_page(&s, &owner).await;
    assert!(
        html.contains("Background: second") && !html.contains("Background: first"),
        "{html}"
    );
    // another login sees neither the decision nor its background
    *i.role.lock().unwrap() = "member".into();
    let member = sign_in(&s, &i, "u2", "d2").await;
    *i.role.lock().unwrap() = String::new();
    let html = decisions_page(&s, &member).await;
    assert!(
        html.contains(NO) && !html.contains("bg-1") && !html.contains("Background"),
        "{html}"
    );
}

// rivet: verifies REQ-OWNERACT-033
#[tokio::test]
async fn a_done_is_not_dropped_because_the_steps_could_not_be_read() {
    let mut h = HeldDone::new().await;
    h.sql("ALTER TABLE owner_action_state RENAME TO states_away")
        .await;
    // before: 409 "it closed by itself meanwhile", and the answer was gone
    assert_eq!(h.pass_on(8000).await, Some(503));
    h.sql("ALTER TABLE states_away RENAME TO owner_action_state")
        .await;
    // warte's own timer does not store it behind the page's back
    tokio::time::sleep(std::time::Duration::from_millis(12_500)).await;
    assert_eq!(h.stored().await, 0);
    let page = owner_actions_page(&h.s, &h.owner).await;
    assert!(page.contains(r#"data-unsaved="Not saved: "#), "{page}");
    assert!(page.contains(r#"data-note="kept note""#), "{page}");
}

/// Post JSON as this warte's own page would, unless `origin` says otherwise.
async fn from_page(
    s: &Server,
    path: &str,
    body: &Value,
    cookie: &str,
    csrf: &str,
    origin: Option<&str>,
) -> reqwest::Response {
    client()
        .post(format!("{}{path}", s.base))
        .header("Origin", origin.unwrap_or(&s.base))
        .header("Cookie", cookie)
        .header("X-Warte-CSRF", csrf)
        .json(body)
        .send()
        .await
        .unwrap()
}

/// The cookies an answer sets, as `(name=value, attributes)`.
fn set_cookies(r: &reqwest::Response) -> Vec<(String, String)> {
    r.headers()
        .get_all("set-cookie")
        .iter()
        .map(|v| v.to_str().unwrap().split_once("; ").unwrap())
        .map(|(kv, rest)| (kv.to_string(), rest.to_string()))
        .collect()
}

// rivet: verifies REQ-DISPLAY-001
#[tokio::test]
async fn a_wall_display_opens_the_airport_only_after_the_owner_s_yes_and_nothing_else() {
    let (i, iss) = idp().await;
    let s = serve_with(Some(cfg(&iss)), true).await;
    let none = json!({});
    let airport = "/api/airport";
    // nobody, an agent and a made-up display get no data; the page opens
    for (bearer, cookie) in [
        (None, None),
        (Some(s.reader_any.as_str()), None),
        (None, Some("warte_display=x")),
    ] {
        let code = status(&s.base, airport, bearer, cookie).await;
        assert!([401, 403].contains(&code), "{code}");
    }
    let text = |path: &'static str, cookie: String| {
        let r = client()
            .get(format!("{}{path}", s.base))
            .header("Cookie", cookie);
        async move { r.send().await.unwrap().text().await.unwrap() }
    };
    let html = text("/api/dashboard/airport-partial", String::new()).await;
    assert!(
        html.contains("Sign in") && !html.contains("airport.js"),
        "{html}"
    );
    let html = text("/display", String::new()).await;
    assert!(html.contains("Connecting to warte") && !html.contains("secret-app"));

    // the display asks, from its own page only
    let r = from_page(
        &s,
        "/api/display/ask",
        &none,
        "",
        "",
        Some("https://evil.example"),
    )
    .await;
    assert_eq!(r.status(), 403);
    let r = from_page(&s, "/api/display/ask", &none, "", "", None).await;
    assert_eq!(r.status(), 200);
    let asking = set_cookies(&r).remove(0);
    assert!(asking.1.contains("Path=/warte/api/display;"), "{asking:?}");
    let v: Value = r.json().await.unwrap();
    let code = v["code"].as_str().unwrap().to_string();
    assert!(!asking.0.contains(&code), "the code alone collects nothing");
    let claim = |c: String| {
        let s = &s;
        async move { from_page(s, "/api/display/claim", &json!({}), &c, "", None).await }
    };
    let r = claim(asking.0.clone()).await;
    assert_eq!(r.status(), 202);
    let v: Value = r.json().await.unwrap();
    assert_eq!(v["code"], code.as_str(), "the page may load again");
    assert_eq!(claim(String::new()).await.status(), 400, "no key kept");

    // only the owner, from this page, sees who asks and says yes
    let owner = sign_in(&s, &i, "u1", "n1").await;
    let token = csrf(&s, &owner).await;
    *i.role.lock().unwrap() = "member".into();
    let member = sign_in(&s, &i, "u2", "n2").await;
    let member_token = s.csrf_token(&member);
    let look = json!({"code": code});
    let guess = json!({"id": "x", "name": "Hall"});
    let confirm = "/api/display/confirm";
    for (cookie, t, origin, want) in [
        ("", "", None, 401),
        (asking.0.as_str(), "", None, 401),
        (owner.as_str(), "wrong", None, 403),
        (
            owner.as_str(),
            token.as_str(),
            Some("https://evil.example"),
            403,
        ),
        (member.as_str(), member_token.as_str(), None, 403),
    ] {
        for body in [&look, &guess] {
            let r = from_page(&s, confirm, body, cookie, t, origin).await;
            assert_eq!(r.status().as_u16(), want, "{cookie}");
        }
    }
    assert_eq!(claim(asking.0.clone()).await.status(), 202, "no yes so far");
    // a yes without a look, or with a code in place of it, is none
    for (body, want) in [
        (guess, 404),
        (json!({"id": code, "name": "Hall"}), 404),
        (json!({"code": code, "name": "Hall"}), 422),
    ] {
        let r = from_page(&s, confirm, &body, &owner, &token, None).await;
        assert_eq!(r.status().as_u16(), want, "{body}");
    }
    let r = from_page(&s, confirm, &look, &owner, &token, None).await;
    let v: Value = r.json().await.unwrap();
    let from = v["from"].as_str().unwrap();
    assert!(
        from.starts_with("an unknown address"),
        "loopback, no proxy: {v}"
    );
    assert!(v["asked_s"].is_i64(), "{v}");
    let yes = json!({"id": v["id"], "name": "Hall"});
    let r = from_page(
        &s,
        confirm,
        &json!({"id": v["id"], "name": " "}),
        &owner,
        &token,
        None,
    )
    .await;
    assert_eq!(r.status(), 422, "a name is needed");
    assert_eq!(
        claim(asking.0.clone()).await.status(),
        202,
        "looking is no yes"
    );
    let r = from_page(&s, confirm, &yes, &owner, &token, None).await;
    assert_eq!(r.status(), 200);

    // the display collects its cookie once; it goes to one address only
    let r = claim(asking.0.clone()).await;
    assert_eq!(r.status(), 200);
    let (display, attributes) = set_cookies(&r).remove(0);
    for a in [
        "Path=/warte/api/airport;",
        "HttpOnly",
        "Secure",
        "SameSite=Strict",
        "Max-Age=7776000",
    ] {
        assert!(attributes.contains(a), "{a} in {attributes}");
    }
    assert_eq!(claim(asking.0.clone()).await.status(), 410);
    let map = text(airport, display.clone()).await;
    assert!(
        map.contains("secret-app"),
        "the wall shows what it did: {map}"
    );
    // sent anywhere else on purpose, it opens nothing
    for p in warte::login::SIGNED_IN
        .iter()
        .chain(warte::login::SIGNED_IN_OR_RIGHT.iter().map(|(p, _)| p))
        .filter(|p| **p != airport)
    {
        let path = p.replace("{id}", "x").replace("{agent_id}", "x");
        let r = client()
            .get(format!("{}{path}", s.base))
            .header("Cookie", &display);
        let r = r.send().await.unwrap();
        let refused = r.status() == 401 || r.text().await.unwrap().contains("<h2>Sign in</h2>");
        assert!(refused, "{path}");
    }
    let open = text("/api/machines", display.clone()).await;
    assert!(!open.contains("secret-app"), "{open}");
    let r = from_page(
        &s,
        "/api/display/withdraw",
        &json!({"id": "x"}),
        &display,
        "",
        None,
    )
    .await;
    assert_eq!(r.status(), 401);
    let me: Value = serde_json::from_str(&text("/api/me", display.clone()).await).unwrap();
    assert!(me["user"].is_null(), "a display is nobody: {me}");

    // the owner sees it, is told a week before it ends, and withdraws it
    let page = "/api/dashboard/airport-partial";
    assert!(!text(page, member.clone()).await.contains("Hall"));
    let html = text(page, owner.clone()).await;
    let id = html.split("data-withdraw=\"").nth(1).unwrap();
    let id = id.split('"').next().unwrap().to_string();
    assert!(html.contains("<td>Hall</td>"), "{html}");
    let actions = "/api/dashboard/owner-actions-partial";
    assert!(!text(actions, owner.clone()).await.contains("Hall"));
    let db = warte::db::Database::connect(&s._dir.path().join("state.db"))
        .await
        .unwrap();
    sqlx::query("UPDATE displays SET expires_at = ?")
        .bind(now() + 6 * 86_400)
        .execute(db.pool())
        .await
        .unwrap();
    assert!(text(actions, owner.clone())
        .await
        .contains("<b>Hall</b> ends"));
    // unreadable is no "signed out": the display keeps what it has
    sqlx::query("ALTER TABLE displays RENAME TO gone")
        .execute(db.pool())
        .await
        .unwrap();
    assert_eq!(status(&s.base, airport, None, Some(&display)).await, 503);
    sqlx::query("ALTER TABLE gone RENAME TO displays")
        .execute(db.pool())
        .await
        .unwrap();
    let w = json!({"id": id});
    let r = from_page(
        &s,
        "/api/display/withdraw",
        &w,
        &member,
        &member_token,
        None,
    )
    .await;
    assert_eq!(r.status(), 403);
    assert_eq!(status(&s.base, airport, None, Some(&display)).await, 200);
    let r = from_page(&s, "/api/display/withdraw", &w, &owner, &token, None).await;
    assert_eq!(r.status(), 204);
    assert_eq!(status(&s.base, airport, None, Some(&display)).await, 401);
    assert_eq!(status(&s.base, airport, None, Some(&owner)).await, 200);
}

/// What a login without the owner role gets instead of a page.
const NO: &str = "Only the owner sees this.";

// rivet: verifies REQ-AUTH-006
// rivet: verifies REQ-AUTH-008
#[tokio::test]
async fn pages_are_for_the_owner_only_unless_opened_by_name_and_with_owner_only_none_is() {
    use warte::login::{owner_alone, OPEN_TO_LOGINS, SIGNED_IN, SIGNED_IN_OR_RIGHT};
    for owner_only in [false, true] {
        let (i, iss) = idp().await;
        let mut c = cfg(&iss);
        c.owner_only = owner_only;
        let s = serve_with(Some(c), false).await;
        let owner = sign_in(&s, &i, "u1", "o1").await;
        *i.role.lock().unwrap() = "member".into();
        let member = sign_in(&s, &i, "u2", "o2").await;
        let bearer = sign(rs256(), claims(&iss, Some("member")));
        let paths = SIGNED_IN
            .iter()
            .chain(SIGNED_IN_OR_RIGHT.iter().map(|(p, _)| p));
        for p in paths {
            let path = p.replace("{id}", "x").replace("{agent_id}", "x");
            let get = |by: &str| {
                let r = client().get(format!("{}{path}", s.base));
                let r = match by.starts_with("ey") {
                    true => r.bearer_auth(by),
                    false => r.header("Cookie", by),
                };
                async {
                    let r = r.send().await.unwrap();
                    (r.status().as_u16(), r.text().await.unwrap())
                }
            };
            for by in [&member, &bearer] {
                let (code, body) = get(by).await;
                let refused = body.contains(NO);
                let opened = !owner_only && OPEN_TO_LOGINS.iter().any(|(q, _)| q == p);
                assert_eq!(refused, !opened, "{path}: {body}");
                assert_eq!(refused, owner_alone(p, owner_only), "{path}");
                if refused {
                    let part = path.starts_with("/api/dashboard/");
                    assert_eq!(code, if part { 200 } else { 403 }, "{path}");
                }
            }
            assert!(!get(&owner).await.1.contains(NO), "{path}: the owner");
        }
        // fleet status stays open, and an agent's token keeps its rights
        let queue = status(&s.base, "/api/queue", None, Some(&member)).await;
        assert_eq!(queue, 503, "no hub in this test, but no refusal");
        assert_eq!(status(&s.base, "/api/me", None, Some(&member)).await, 200);
        let agent = status(&s.base, "/api/attention", Some(&s.reader), None).await;
        assert!(![401, 403].contains(&agent), "{agent}");
        // the page opens, its menu asks for its counts, and signing out works
        for p in ["/", "/api/dashboard/nav-state"] {
            assert_eq!(status(&s.base, p, None, Some(&member)).await, 200, "{p}");
        }
        // nothing is saved for it either, with everything else in order
        let (doc, t) = (json!({"windows": ["09:00-11:00"]}), s.csrf_token(&member));
        let put = put_attention(&s, &member, Some(&t), Some("http://SELF"), &doc).await;
        assert_eq!(put, (403, "only the owner sets the hours".into()));
        let out = status(&s.base, "/auth/logout", None, Some(&member)).await;
        assert_eq!(out, 303);
        let gone = status(&s.base, "/api/agents", None, Some(&member)).await;
        assert_eq!(gone, 401, "signed out");
    }
}

/// The open addresses that show a member more than nobody gets, and what. One
/// that is not listed here fails the test below.
const MORE_WHEN_SIGNED_IN: &[(&str, &str)] = &[("/api/me", "who is signed in")];

/// An answer without what differs between any two reads: digits, and the
/// caller warte names (REQ-NAMES-003).
fn steady(body: &str) -> String {
    body.replace(r#""caller":"signed-in""#, r#""caller":"anonymous""#)
        .replace("signed-in\n", "anonymous\n")
        .chars()
        .filter(|c| !c.is_ascii_digit())
        .collect()
}

// rivet: verifies REQ-AUTH-006
#[tokio::test]
async fn an_open_address_shows_a_member_more_only_where_listed() {
    for owner_only in [false, true] {
        let (i, iss) = idp().await;
        let mut c = cfg(&iss);
        c.owner_only = owner_only;
        let s = serve_with(Some(c), true).await;
        let owner = sign_in(&s, &i, "u1", "o1").await;
        *i.role.lock().unwrap() = "member".into();
        let member = sign_in(&s, &i, "u2", "o2").await;
        let mut more = vec![];
        // every open read route there is: every_read_route_has_a_class
        // compares this list with the router
        for (p, _) in warte::login::PUBLIC {
            if p.starts_with("/auth/") {
                continue;
            }
            let path = p.replace("{host}", "desk");
            let get = |by: Option<&String>| {
                let mut r = client().get(format!("{}{path}", s.base));
                if let Some(c) = by {
                    r = r.header("Cookie", c);
                }
                async { steady(&r.send().await.unwrap().text().await.unwrap()) }
            };
            let nobody = get(None).await;
            assert_eq!(nobody, get(None).await, "{path}: two reads differ");
            if get(Some(&member)).await != nobody {
                more.push(*p);
            }
            if *p == "/api/dashboard/queue-partial" {
                let sees = |b: &str| b.contains("Alert triage");
                assert!(!sees(&nobody), "nobody");
                assert!(!sees(&get(Some(&member)).await), "member");
                assert!(sees(&get(Some(&owner)).await), "the owner");
            }
        }
        let want: Vec<&str> = MORE_WHEN_SIGNED_IN.iter().map(|(p, _)| *p).collect();
        assert_eq!(more, want, "owner_only = {owner_only}");
    }
}

/// POST to an agent's own route with `token`: (status, body).
async fn agent_post(s: &Server, token: &str, path: &str, body: &Value) -> (u16, String) {
    let r = client()
        .post(format!("{}{path}", s.base))
        .bearer_auth(token)
        .json(body)
        .send()
        .await
        .unwrap();
    (r.status().as_u16(), r.text().await.unwrap())
}

async fn briefing_page(s: &Server, cookie: &str) -> String {
    let r = client()
        .get(format!("{}/api/dashboard/day-note-partial", s.base))
        .header("Cookie", cookie)
        .send()
        .await
        .unwrap();
    r.text().await.unwrap()
}

// rivet: verifies REQ-DAYNOTE-001
// rivet: verifies REQ-NAMES-002
#[tokio::test]
async fn a_briefing_names_no_author_off_the_list_and_the_owner_is_told_of_such_names() {
    let (i, iss) = idp().await;
    let s = serve(Some(cfg(&iss))).await;
    register(&s, "a1", &s.reader).await;
    register(&s, "a2", &s.reader2).await;
    let file = s._dir.path().join("state.db");
    let db = warte::db::Database::connect(&file).await.unwrap();
    sqlx::query(
        "UPDATE agents SET name = 'open-app', repo = 'example-org/secret-app' WHERE name = 'a2'",
    )
    .execute(db.pool())
    .await
    .unwrap();
    let note = json!({"lines": ["ship Secret-App first", "open-app, a1 and a11 wait"]});
    let goal = json!({"text": "secret-app flies"});
    for (path, body) in [("day-note", note), ("day-note/goal", goal)] {
        let path = format!("/api/agents/coord/{path}");
        assert_eq!(agent_post(&s, &s.recorder, &path, &body).await.0, 201);
    }
    let owner = sign_in(&s, &i, "u1", "d1").await;
    *i.role.lock().unwrap() = "member".into();
    let member = sign_in(&s, &i, "u2", "d2").await;
    // before the yes: which words are off the list, and that nothing checks more
    let page = briefing_page(&s, &owner).await;
    for (waits, off) in [
        ("Waits for you", "a1, secret-app"),
        ("Proposed by", "secret-app"),
    ] {
        let part = page
            .split("class=\"dn-wait\"")
            .find(|p| p.contains(waits))
            .unwrap();
        let part = part.split("data-verdict").next().unwrap();
        let mark = format!("Not on the list of public repositories: {off}.");
        assert!(part.contains(&mark), "{mark}: {part}");
        assert!(part.contains("Every agent reads this"), "{part}");
    }
    let csrf = page_csrf(&page);
    let yes = json!({"do": "verdict", "subject": "note", "version": 1, "ok": true});
    let me = Some("http://SELF");
    assert_eq!(
        post_queue(&s, "/api/day-note", &owner, Some(&csrf), me, &yes).await,
        204
    );
    // another agent does not learn who wrote it, another login reads nothing
    let read = |token: &str, id: &str| {
        let (token, path) = (token.to_string(), format!("/api/agents/{id}/day-note/read"));
        let s = &s;
        async move { agent_post(s, &token, &path, &json!({})).await.1 }
    };
    let v: Value = serde_json::from_str(&read(&s.reader, "a1").await).unwrap();
    assert_eq!(v["note"]["author"], "an agent, approved by the owner");
    let other = briefing_page(&s, &member).await;
    assert!(
        other.contains(NO) && !other.contains("Written by") && !other.contains("coord"),
        "{other}"
    );
    assert!(briefing_page(&s, &owner).await.contains("Written by coord"));
    // a name on the list whose repository is not: nobody else sees it either
    for sql in [
        "DROP TRIGGER day_notes_keep",
        "UPDATE day_notes SET by_agent = 'open-app'",
    ] {
        sqlx::query(sql).execute(db.pool()).await.unwrap();
    }
    assert!(briefing_page(&s, &owner)
        .await
        .contains("Written by open-app"));
    let v: Value = serde_json::from_str(&read(&s.reader, "a1").await).unwrap();
    assert_eq!(v["note"]["author"], "an agent, approved by the owner");
    let page = briefing_page(&s, &member).await;
    assert!(page.contains(NO) && !page.contains("open-app"), "{page}");
}

// rivet: verifies REQ-DAYNOTE-001
// rivet: verifies REQ-DAYNOTE-002
// rivet: verifies REQ-DAYNOTE-003
#[tokio::test]
async fn a_briefing_goes_out_and_a_goal_changes_only_with_the_owners_ok() {
    let (i, iss) = idp().await;
    let s = serve(Some(cfg(&iss))).await;
    register(&s, "a1", &s.reader).await;
    let alive = register(&s, "a2", &s.reader2).await;
    let today = || async {
        let (c, b) = agent_post(&s, &s.reader, "/api/agents/a1/day-note/read", &json!({})).await;
        assert_eq!(c, 200, "{b}");
        serde_json::from_str::<Value>(&b).unwrap()
    };
    const NOTE: &str = "/api/agents/coord/day-note";
    const GOAL: &str = "/api/agents/coord/day-note/goal";
    let lines = |l: &str| json!({"lines": [l, "leave the release alone"]});
    // only the right writes, and only under its own name
    for (token, path) in [
        (&s.reader, "/api/agents/a1/day-note"),
        (&s.reader, "/api/agents/a1/day-note/goal"),
        (&s.reader, "/api/agents/a1/day-note/ask"),
        (&s.recorder, "/api/agents/a1/day-note"),
        (&s.reader, "/api/agents/a2/day-note/read"),
    ] {
        assert_eq!(
            agent_post(&s, token, path, &lines("x")).await.0,
            403,
            "{path}"
        );
    }
    for bad in [
        json!({"lines": []}),
        json!({"lines": ["1", "2", "3", "4", "5", "6"]}),
        json!({"lines": ["x".repeat(201)]}),
        json!({"lines": ["a\nb"]}),
        json!({"lines": ["a\u{202e}b"]}),
        json!({"lines": ["a"], "valid_h": 97}),
        json!({"lines": ["a"], "author": "the owner"}),
    ] {
        assert_eq!(
            agent_post(&s, &s.recorder, NOTE, &bad).await.0,
            422,
            "{bad}"
        );
    }
    // written by the coordinator: nothing goes out
    let (c, b) = agent_post(&s, &s.recorder, NOTE, &lines("<b>first")).await;
    assert!(c == 201 && b.contains("waits for the owner"), "{c} {b}");
    assert_eq!(
        agent_post(&s, &s.recorder, GOAL, &json!({"text": "goal one"}))
            .await
            .0,
        201
    );
    assert_eq!(
        agent_post(
            &s,
            &s.recorder,
            "/api/agents/coord/day-note/ask",
            &json!({})
        )
        .await
        .0,
        409
    );
    let t = today().await;
    assert!(t["note"].is_null() && t["goal"].is_null(), "{t}");

    let owner = sign_in(&s, &i, "u1", "d1").await;
    *i.role.lock().unwrap() = "member".into();
    let member = sign_in(&s, &i, "u2", "d2").await;
    *i.role.lock().unwrap() = String::new();
    let page = briefing_page(&s, &owner).await;
    assert!(
        page.contains("Waits for you: written by coord") && page.contains("&lt;b&gt;first"),
        "{page}"
    );
    assert!(page.contains("Proposed by coord") && page.contains("No shared goal is confirmed yet"));
    let csrf = page_csrf(&page);
    // another login sees neither the briefing nor a button
    let other = briefing_page(&s, &member).await;
    assert!(
        !other.contains("first") && !other.contains("goal one") && !other.contains("<button"),
        "{other}"
    );
    let actions = |cookie: String| {
        let r = client()
            .get(format!("{}/api/dashboard/owner-actions-partial", s.base))
            .header("Cookie", cookie);
        async move { r.send().await.unwrap().text().await.unwrap() }
    };
    assert!(actions(owner.clone())
        .await
        .contains("A briefing waits for your OK"));
    assert!(!actions(member.clone()).await.contains("A briefing waits"));

    const OWNER: &str = "/api/day-note";
    let me = Some("http://SELF");
    let yes = |subject: &str, version: i64| json!({"do": "verdict", "subject": subject, "version": version, "ok": true});
    let mcsrf = s.csrf_token(&member);
    for (cookie, token, origin, want) in [
        ("x=y", None, me, 401),
        (owner.as_str(), None, me, 403),
        (
            owner.as_str(),
            Some(csrf.as_str()),
            Some("https://evil.example"),
            403,
        ),
        (member.as_str(), Some(mcsrf.as_str()), me, 403),
    ] {
        assert_eq!(
            post_queue(&s, OWNER, cookie, token, origin, &yes("note", 1)).await,
            want
        );
    }
    // no agent token opens the owner's route
    assert!([401, 403].contains(&agent_post(&s, &s.recorder, OWNER, &yes("note", 1)).await.0));
    let own = |b: Value| {
        let (s, owner, csrf) = (&s, &owner, &csrf);
        async move { post_queue(s, OWNER, owner, Some(csrf), me, &b).await }
    };
    // a version written after the page was drawn: the old one is not approved
    assert_eq!(
        agent_post(&s, &s.recorder, NOTE, &lines("second")).await.0,
        201
    );
    assert_eq!(own(yes("note", 1)).await, 409);
    assert!(today().await["note"].is_null());
    assert_eq!(own(yes("note", 2)).await, 204);
    assert_eq!(own(yes("note", 2)).await, 409, "decided once");
    let t = today().await;
    assert_eq!(t["note"]["lines"][0], "second");
    assert_eq!(t["note"]["author"], "an agent, approved by the owner");
    assert!(t["goal"].is_null(), "a yes to the note is none to the goal");
    assert_eq!(own(yes("goal", 1)).await, 204);
    assert_eq!(today().await["goal"]["text"], "goal one");
    // a refused goal leaves the old one in force
    assert_eq!(
        agent_post(&s, &s.recorder, GOAL, &json!({"text": "goal two"}))
            .await
            .0,
        201
    );
    assert_eq!(today().await["goal"]["text"], "goal one");
    assert_eq!(
        own(json!({"do": "verdict", "subject": "goal", "version": 2, "ok": false})).await,
        204
    );
    assert_eq!(today().await["goal"]["text"], "goal one");
    let page = briefing_page(&s, &owner).await;
    assert!(
        page.contains(r#"<p class="dn-goal">goal one</p><p class="dim">In force"#),
        "{page}"
    );
    // the owner's correction goes out at once, under "the owner"
    assert_eq!(own(json!({"do": "note", "lines": ["third"]})).await, 204);
    let t = today().await;
    assert!(
        t["note"]["lines"][0] == "third" && t["note"]["author"] == "the owner",
        "{t}"
    );
    assert!(!actions(owner.clone()).await.contains("A briefing waits"));
    let page = briefing_page(&s, &owner).await;
    for kept in ["&lt;b&gt;first", "second", "third", "goal two"] {
        assert!(page.contains(kept), "{kept} is gone from the collection");
    }

    // the week: a2 gave a sign of life, a1 did not
    let r = client()
        .post(format!("{}/api/agents/{alive}/heartbeat", s.base))
        .bearer_auth(&s.reader2)
        .send()
        .await
        .unwrap();
    assert!(r.status().is_success());
    let a = json!({"closer": "c1\nc2", "next": "n", "stop": "nothing", "wrong": "<i>w"});
    const A2: &str = "/api/agents/a2/week-answer";
    assert_eq!(
        agent_post(&s, &s.reader2, A2, &a).await.0,
        409,
        "nobody asked"
    );
    assert_eq!(own(json!({"do": "ask"})).await, 204);
    assert!(today().await["questions"].as_array().unwrap().is_empty());
    let inbox = || async {
        let kinds = json!({"kinds": ["week-questions.v1"]});
        agent_post(&s, &s.reader2, "/api/agents/a2/inbox", &kinds)
            .await
            .1
    };
    assert!(inbox().await.contains("week-questions.v1"));
    assert_eq!(
        agent_post(&s, &s.reader, "/api/agents/a1/week-answer", &a)
            .await
            .0,
        409,
        "not asked"
    );
    let page = briefing_page(&s, &owner).await;
    assert!(
        page.contains("0 of 1 answered") && page.contains("Not answered yet:</b> a2"),
        "{page}"
    );
    let mut empty = a.clone();
    empty["stop"] = json!(" ");
    assert_eq!(agent_post(&s, &s.reader2, A2, &empty).await.0, 422);
    assert_eq!(agent_post(&s, &s.reader2, A2, &a).await.0, 201);
    assert!(!inbox().await.contains("week-questions.v1"));
    let mut again = a.clone();
    again["next"] = json!("changed");
    assert_eq!(agent_post(&s, &s.reader2, A2, &again).await.0, 201);
    let page = briefing_page(&s, &owner).await;
    assert!(
        page.contains("1 of 1 answered")
            && page.contains("changed")
            && page.contains("Earlier version")
    );
    assert!(page.contains("&lt;i&gt;w") && !page.contains("<i>w"));
    // only the agent with the right for it reads them, the newest of each
    const READ: &str = "week-answers/read";
    let body = json!({});
    let path = format!("/api/agents/a2/{READ}");
    assert_eq!(agent_post(&s, &s.reader2, &path, &body).await.0, 403);
    let path = format!("/api/agents/coord/{READ}");
    let (code, b) = agent_post(&s, &s.recorder, &path, &body).await;
    let v: Value = serde_json::from_str(&b).unwrap();
    assert_eq!(code, 200, "{b}");
    assert_eq!(v["answers"].as_array().unwrap().len(), 1, "{b}");
    assert_eq!(
        (&v["answers"][0]["agent"], &v["answers"][0]["next"]),
        (&json!("a2"), &json!("changed"))
    );
    let other = briefing_page(&s, &member).await;
    assert!(
        other.contains(NO) && !other.contains("third") && !other.contains("changed"),
        "{other}"
    );
}

/// A second connection to this server's database. One, so that every statement
/// sees the table names as they are now.
async fn db_of(s: &Server) -> sqlx::SqlitePool {
    let url = format!("sqlite://{}", s._dir.path().join("state.db").display());
    sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect(&url)
        .await
        .unwrap()
}

/// Take a table away, or bring it back.
async fn rename(pool: &sqlx::SqlitePool, from: &str, to: &str) {
    let sql = format!("ALTER TABLE {from} RENAME TO {to}");
    sqlx::query(sqlx::AssertSqlSafe(sql))
        .execute(pool)
        .await
        .unwrap();
}

/// A workflow change that waits for the owner's approval, as submit stores it.
async fn submit_change(pool: &sqlx::SqlitePool, repo: &str) -> i64 {
    warte::wfchange::store::Store::new(pool.clone())
        .insert(
            &warte::wfchange::store::NewItem {
                agent: "a1",
                repo,
                base_branch: "main",
                base_sha: SHA_A,
                head_sha: SHA_B,
                bundle: b"bundle",
                paths: "[]",
                delta: "[]",
                diff: "",
            },
            now(),
        )
        .await
        .unwrap()
}

// rivet: verifies REQ-OWNERACT-032
#[tokio::test]
async fn a_database_that_cannot_be_read_does_not_look_like_nothing_waits() {
    let (i, iss) = idp().await;
    let s = serve_all(Some(cfg(&iss))).await;
    let owner = sign_in(&s, &i, "u1", "db1").await;
    let pool = db_of(&s).await;
    let read = |path: &str| {
        let r = client()
            .get(format!("{}{path}", s.base))
            .header("Cookie", &owner);
        async move {
            let r = r.send().await.unwrap();
            (r.status().as_u16(), r.text().await.unwrap())
        }
    };
    let quiet = [
        "No chore on this list.",
        "Nothing waits for you.",
        "No decision card is open.",
        "All quiet",
        "No open findings.",
        "No workflow changes.",
        "No such change.",
        "No seam-check report yet",
    ];
    // one of each thing warte itself collects for the owner
    let id = submit_change(&pool, "example-org/tool").await;
    for sql in [
        "INSERT INTO security_findings VALUES ('h1', 'drift', 'new-key', 'k', 'critical', '2026-12-01T00:00:00Z', '2026-12-01T00:00:00Z', 1)",
        "INSERT INTO lane_findings (lane_id, repo, severity, class, summary, repro, confidential, status, created_at) VALUES (1, 'example-org/tool', 'high', 'memory', 'overflow', 'r', 0, 'open', 1)",
    ] {
        sqlx::query(sql).execute(&pool).await.unwrap();
    }
    const ACTIONS: &str = "/api/dashboard/owner-actions-partial";
    const DECISIONS: &str = "/api/dashboard/decisions-partial";
    const SECURITY: &str = "/api/dashboard/security-partial";
    const SEAMS: &str = "/api/dashboard/seams-partial";
    const GLANCE: [&str; 2] = ["/api/glance", "/glance"];
    let change = format!("/workflow-changes?id={id}");
    let views = [ACTIONS, DECISIONS, SECURITY, SEAMS];
    let answers = [
        "/api/owner-actions",
        GLANCE[0],
        GLANCE[1],
        "/api/lanes",
        "/workflow-changes",
        change.as_str(),
    ];
    for path in views.iter().chain(&answers) {
        let (code, page) = read(path).await;
        assert_eq!(code, 200, "{path}");
        assert!(!page.contains("can't read"), "{path}: {page}");
    }
    let before = read(ACTIONS).await.1;
    for waits in ["new-key", "approve or refuse workflow change", "overflow"] {
        assert!(before.contains(waits), "{waits}: {before}");
    }
    // each table by itself, and every view and answer that reads it
    let away: [(&str, &[&str]); 9] = [
        ("reports", &[SEAMS]),
        ("owner_action_state", &[ACTIONS, "/api/owner-actions"]),
        (
            "agent_data",
            &[
                ACTIONS,
                DECISIONS,
                "/api/owner-actions",
                GLANCE[0],
                GLANCE[1],
            ],
        ),
        (
            "security_findings",
            &[
                ACTIONS,
                SECURITY,
                "/api/owner-actions",
                GLANCE[0],
                GLANCE[1],
            ],
        ),
        ("security_reports", &[SECURITY, GLANCE[0], GLANCE[1]]),
        (
            "wf_items",
            &[
                ACTIONS,
                "/api/owner-actions",
                "/workflow-changes",
                change.as_str(),
            ],
        ),
        (
            "lane_findings",
            &[ACTIONS, "/api/owner-actions", "/api/lanes"],
        ),
        ("lanes", &["/api/lanes"]),
        ("agents", &GLANCE),
    ];
    for (table, paths) in away {
        rename(&pool, table, "away").await;
        for path in paths {
            let (code, page) = read(path).await;
            assert!(
                quiet.iter().all(|q| !page.contains(q)),
                "{table} {path}: {page}"
            );
            if !views.contains(path) {
                assert_eq!(code, 503, "{table} {path}: {page}");
                assert!(
                    page.contains("can't read its database"),
                    "{table} {path}: {page}"
                );
                continue;
            }
            assert_eq!(code, 200, "the dashboard would keep the old view: {path}");
            assert!(
                page.contains("warte can't read its database right now."),
                "{table} {path}: {page}"
            );
            // it tries again, and an open page does not take it for a new state
            let again = path.trim_start_matches('/');
            assert!(page.contains(&format!(r#"hx-get="{again}""#)), "{page}");
            assert!(!page.contains("data-rev="), "{page}");
        }
        rename(&pool, "away", table).await;
        for path in paths {
            let (code, page) = read(path).await;
            assert_eq!(code, 200, "{table} is back: {path}");
            assert!(!page.contains("can't read"), "{table} {path}: {page}");
        }
        let page = read(ACTIONS).await.1;
        assert_eq!(page_rev(&page), page_rev(&before), "as before: {table}");
    }
    // the decisions recorded by a coordinator, one row of which does not decode
    let agent = register(&s, "a1", &s.reader).await;
    sqlx::query("INSERT INTO agent_data (id, agent_id, data_type, content, instance_id) VALUES ('junk', ?, ?, x'ff', 'test')")
        .bind(&agent)
        .bind(warte::decisions::recorded::KIND)
        .execute(&pool)
        .await
        .unwrap();
    for path in [ACTIONS, DECISIONS] {
        let page = read(path).await.1;
        assert!(
            page.contains("warte can't read its database right now."),
            "{path}: {page}"
        );
    }
    sqlx::query("DELETE FROM agent_data WHERE id = 'junk'")
        .execute(&pool)
        .await
        .unwrap();
    let page = read(ACTIONS).await.1;
    assert_eq!(page_rev(&page), page_rev(&before));
    // the briefing is one line on My actions: that line says it, the rest stays
    const UNREAD: &str = "Whether a briefing waits for your OK can't be read right now.";
    rename(&pool, "day_notes", "away").await;
    let page = read(ACTIONS).await.1;
    assert!(page.contains(UNREAD) && page.contains("new-key"), "{page}");
    assert_ne!(page_rev(&page), page_rev(&before));
    rename(&pool, "away", "day_notes").await;
    let page = read(ACTIONS).await.1;
    assert!(!page.contains(UNREAD), "{page}");
    assert_eq!(page_rev(&page), page_rev(&before));
}

// rivet: verifies REQ-OWNERACT-032
#[tokio::test]
async fn alerts_that_cannot_be_read_do_not_look_like_no_alerts() {
    let (i, iss) = idp().await;
    let s = serve_with(Some(cfg(&iss)), false).await;
    seed_alert(&s, "warte-alert-1").await;
    let owner = sign_in(&s, &i, "u1", "d1").await;
    let csrf = csrf_of(&s, &owner).await;
    let pool = db_of(&s).await;
    let mark = || post_owner_verdict(&s, &owner, Some(&csrf), "http://SELF", "warte-alert-1");
    let pending = || async {
        let r = client()
            .get(format!("{}/api/alerts/triage/pending", s.base))
            .bearer_auth(&s.triager)
            .send()
            .await
            .unwrap();
        (r.status().as_u16(), r.text().await.unwrap())
    };
    let verdict = || async {
        client()
            .post(format!("{}/api/alerts/triage/verdict", s.base))
            .bearer_auth(&s.triager)
            .json(&json!({"id": "warte-alert-1", "verdict": "noise", "reason": "r", "model": "m"}))
            .send()
            .await
            .unwrap()
            .status()
            .as_u16()
    };
    const UNREAD: &str = "The alerts of the last 14 days can't be read right now.";
    for table in ["alert_triage", "alert_triage_runner"] {
        rename(&pool, table, "away").await;
        let page = queue_page(&s, &owner).await;
        assert!(page.contains(UNREAD), "{table}: {page}");
        assert!(!page.contains("No alerts in"), "{table}: {page}");
        if table == "alert_triage" {
            let (code, b) = pending().await;
            assert_eq!(code, 503, "{b}");
            assert_eq!(verdict().await, 503);
            let (code, b) = mark().await;
            assert_eq!(code, 503, "{b}");
        }
        rename(&pool, "away", table).await;
        let page = queue_page(&s, &owner).await;
        assert!(
            !page.contains(UNREAD) && page.contains("warte-alert-1"),
            "{page}"
        );
    }
    let (code, b) = pending().await;
    assert!(code == 200 && b.contains("warte-alert-1"), "{code} {b}");
    assert_eq!(verdict().await, 204);
    assert_eq!(mark().await.0, 204);
}

// rivet: verifies REQ-OWNERACT-032
#[tokio::test]
async fn a_ledger_that_cannot_be_read_does_not_look_like_no_red_main() {
    let (i, iss) = idp().await;
    let s = serve_config(Some(cfg(&iss)), true, None, |c| {
        let data = c.hub.as_ref().unwrap().data_dir.clone();
        // the period just closed, so none is fetched
        let (from, until) = warte::briefing::last_period_of(now(), 2);
        let facts = warte::briefing::Facts {
            org: "example-org".into(),
            from,
            until,
            known_repos: vec!["open-app".into()],
            default_branches: [("open-app".to_string(), "main".to_string())].into(),
            ..Default::default()
        };
        warte::briefing::Store::open(&data)
            .unwrap()
            .put(&warte::briefing::from_facts(facts, now()))
            .unwrap();
        c.briefing = Some(
            toml::from_str("org = \"example-org\"\napi_url = \"http://127.0.0.1:9\"\n").unwrap(),
        );
        // an unread day stands for all: today's and yesterday's
        for t in [now(), now() - 86_400] {
            let day = warte::hub::report::day_of(t);
            let f = std::path::Path::new(&data).join(format!("ledger/{day}.jsonl"));
            if !f.exists() {
                std::fs::write(f, "").unwrap();
            }
        }
        let red = json!({"d": warte::hub::report::day_of(now() - 60), "id": 2, "run": 2, "att": 1,
            "repo": "open-app", "wf": "CI", "job": "test", "pool": "p", "runner": "", "ev": "push",
            "c": now() - 60, "s": now() - 60, "e": now() - 59, "r": "failure", "br": "main"});
        let day = red["d"].as_str().unwrap();
        let f = std::path::Path::new(&data).join(format!("ledger/{day}.jsonl"));
        let was = std::fs::read_to_string(&f).unwrap();
        std::fs::write(&f, format!("{was}{red}\n")).unwrap();
    })
    .await;
    let owner = sign_in(&s, &i, "u1", "l1").await;
    let read = |path: &str| {
        let r = client()
            .get(format!("{}{path}", s.base))
            .header("Cookie", &owner);
        async move {
            let r = r.send().await.unwrap();
            (r.status().as_u16(), r.text().await.unwrap())
        }
    };
    const ACTIONS: &str = "/api/dashboard/owner-actions-partial";
    const LINE: &str = "Whether a main is red can't be read right now.";
    let before = read(ACTIONS).await.1;
    assert!(before.contains("CI on example-org/open-app"), "{before}");
    assert!(!before.contains(LINE), "{before}");

    // a directory in the place of each day file: no user can read it
    let ledger = s._dir.path().join("hub/ledger");
    let kept = s._dir.path().join("kept");
    std::fs::rename(&ledger, &kept).unwrap();
    for f in std::fs::read_dir(&kept).unwrap() {
        std::fs::create_dir_all(ledger.join(f.unwrap().file_name())).unwrap();
    }
    let page = read(ACTIONS).await.1;
    assert!(page.contains(LINE), "{page}");
    assert_ne!(page_rev(&page), page_rev(&before));
    let day = warte::hub::report::day_of(now());
    let usage = format!("/api/runner-usage?repo=open-app&from={day}&until={day}");
    let answers = [
        "/api/owner-actions",
        "/api/glance",
        "/glance",
        "/api/ci-health",
        "/api/ci-flaky",
        "/api/report",
        usage.as_str(),
    ];
    for path in answers {
        let (code, b) = read(path).await;
        assert!(code == 503 && b.contains("can't"), "{path}: {code} {b}");
    }
    let parts = [
        ("/api/dashboard/nav-state", "red-main-unread"),
        (
            "/api/dashboard/overview-partial",
            r#"<h3>CI health</h3><p class="empty">The CI ledger can't be read"#,
        ),
        (
            "/api/dashboard/flaky-partial",
            "The CI ledger can't be read",
        ),
        (
            "/api/dashboard/ci-history-partial",
            "the CI ledger can&#39;t be read",
        ),
        (
            "/api/dashboard/agents-partial",
            "The CI ledger can't be read",
        ),
    ];
    for (path, says) in parts {
        let (code, page) = read(path).await;
        assert!(code == 200 && page.contains(says), "{path}: {code} {page}");
    }

    std::fs::remove_dir_all(&ledger).unwrap();
    std::fs::rename(&kept, &ledger).unwrap();
    for path in answers {
        assert_eq!(read(path).await.0, 200, "{path}");
    }
    for (path, says) in &parts[..4] {
        let page = read(path).await.1;
        assert!(!page.contains(says), "{path}: {page}");
    }
    let page = read(ACTIONS).await.1;
    assert_eq!(page_rev(&page), page_rev(&before), "as before");

    // the briefings name the public repositories: a file in their folder's
    // place is not "no main is red"
    let folder = s._dir.path().join("hub/briefings");
    std::fs::rename(&folder, &kept).unwrap();
    std::fs::write(&folder, "").unwrap();
    assert!(read(ACTIONS).await.1.contains(LINE));
    assert_eq!(read("/api/glance").await.0, 503);
    std::fs::remove_file(&folder).unwrap();
    std::fs::rename(&kept, &folder).unwrap();
    assert!(!read(ACTIONS).await.1.contains(LINE));
}

// rivet: verifies REQ-OWNERACT-032
#[tokio::test]
async fn a_part_that_cannot_be_read_says_so_and_the_rest_of_the_page_stays() {
    let (i, iss) = idp().await;
    let s = serve_all(Some(cfg(&iss))).await;
    let owner = sign_in(&s, &i, "u1", "p1").await;
    let agent = register(&s, "a1", &s.reader).await;
    let pool = db_of(&s).await;
    let read = |path: &str| {
        let r = client()
            .get(format!("{}{path}", s.base))
            .header("Cookie", &owner);
        async move {
            let r = r.send().await.unwrap();
            (r.status().as_u16(), r.text().await.unwrap())
        }
    };
    const AGENTS: &str = "The agents can't be read right now.";
    const CLAIMS: &str = "The hardware claims can't be read right now.";
    const PICKED: &str = "what they picked up can't be read right now.";
    let picked = warte::owneractions::pickup::KIND;
    // (what is planted, view, what it says, what it must not say); a kind is
    // one row that does not decode, a table is taken away
    for (kind, plant, view, says, quiet) in [
        (
            true,
            "friction",
            "friction",
            "The friction reports can't be read",
            "No friction",
        ),
        (
            true,
            "schedule",
            "schedule",
            "The schedules can't be read",
            "No schedules",
        ),
        (
            true,
            "hardware-catalog",
            "queue",
            "The hardware catalog can't be read",
            "No hardware",
        ),
        (true, "hardware-claim", "queue", CLAIMS, "No hardware"),
        (true, "hardware-claim", "resources", CLAIMS, "No hardware"),
        (
            true,
            warte::rerun::KIND,
            "health",
            "The re-runs by agents can't be read",
            "data-rev",
        ),
        (
            true,
            picked,
            "owner-actions",
            PICKED,
            "warte can't read its database",
        ),
        (
            true,
            picked,
            "decisions",
            PICKED,
            "warte can't read its database",
        ),
        (false, "agents", "overview", AGENTS, "data-rev"),
        (false, "agents", "agents", AGENTS, "No agents registered"),
        (false, "agents", "resources", AGENTS, CLAIMS),
        (false, "agents", "outages", AGENTS, "0 of 0 registered"),
        (
            false,
            "agents",
            "health",
            AGENTS,
            "The re-runs by agents can't",
        ),
        (
            false,
            "agents",
            "owner-actions",
            PICKED,
            "warte can't read its database",
        ),
        (
            false,
            "agents",
            "decisions",
            PICKED,
            "warte can't read its database",
        ),
        (
            false,
            "lanes",
            "costs",
            "What the lanes cost and found can't be read",
            "No lane has run",
        ),
        (
            false,
            "decision_stars",
            "owner-actions",
            "The stars or the background of the decisions can't be read",
            "warte can't read its database",
        ),
        (
            false,
            "decision_stars",
            "decisions",
            "The stars or the background of the decisions can't be read",
            "warte can't read its database",
        ),
        (
            false,
            "attention_schedules",
            "attention",
            "Your schedule can't be read",
            "<form",
        ),
    ] {
        let path = format!("/api/dashboard/{view}-partial");
        if kind {
            sqlx::query("INSERT INTO agent_data (id, agent_id, data_type, content, instance_id) VALUES ('junk', ?, ?, x'ff', 'test')")
                .bind(&agent)
                .bind(plant)
                .execute(&pool)
                .await
                .unwrap();
        } else {
            rename(&pool, plant, "away").await;
        }
        let (code, page) = read(&path).await;
        if kind {
            sqlx::query("DELETE FROM agent_data WHERE id = 'junk'")
                .execute(&pool)
                .await
                .unwrap();
        } else {
            rename(&pool, "away", plant).await;
        }
        assert_eq!(code, 200, "{plant} {view}: {page}");
        assert!(page.contains(says), "{plant} {view}: {page}");
        assert!(!page.contains(quiet), "{plant} {view}: {page}");
        let page = read(&path).await.1;
        assert!(!page.contains(says), "{plant} is back, {view}: {page}");
    }
    // where the answer is data there is no line to add
    for (table, path) in [
        ("agents", "/api/dashboard/overview"),
        ("lanes_runner", "/api/lanes"),
    ] {
        rename(&pool, table, "away").await;
        let (code, b) = read(path).await;
        rename(&pool, "away", table).await;
        assert_eq!(code, 503, "{path}: {b}");
        assert_eq!(read(path).await.0, 200, "{path}");
    }
}

// rivet: verifies REQ-OWNERACT-032
#[tokio::test]
async fn an_answer_to_a_decision_warte_cannot_read_is_refused_and_not_stored() {
    let (i, iss) = idp().await;
    let s = serve(Some(cfg(&iss))).await;
    let id = register(&s, "a1", &s.reader).await;
    let notice = json!({"schema_version": 2, "id": "n1", "kind": "needs-decision", "revision": 1,
        "created_at": "2026-11-22T01:00:00Z", "agent": "a1", "title": "Pick the transport",
        "repo": "example-org/tool", "status": "open", "recommended": "quic",
        "options": [{"id": "quic", "label": "QUIC", "description": "", "pros": [], "cons": []},
                    {"id": "udp", "label": "UDP", "description": "", "pros": [], "cons": []}]});
    let body = json!({"data_type": "notice.v1", "content": notice.to_string()});
    let path = format!("/api/agents/{id}/data");
    let (code, b) = agent_post(&s, &s.reader, &path, &body).await;
    assert!((200..300).contains(&code), "{code} {b}");
    let owner = sign_in(&s, &i, "u1", "d1").await;
    let csrf = s.csrf_token(&owner);
    let pool = db_of(&s).await;
    let answer = json!({"notice_id": "n1", "revision": 1, "option_id": "quic"});
    let press = || post_answer(&s, &owner, Some(&csrf), Some("http://SELF"), &answer);
    let stored = || async {
        sqlx::query_scalar::<_, i64>(
            "SELECT COUNT(*) FROM agent_data WHERE data_type = 'answer.v1'",
        )
        .fetch_one(&pool)
        .await
        .unwrap()
    };
    rename(&pool, "agent_data", "away").await;
    let (code, b) = press().await;
    assert_eq!(code, 503, "{b}");
    assert!(b.contains("can't read its database"), "{b}");
    rename(&pool, "away", "agent_data").await;
    assert_eq!(stored().await, 0);
    let (code, b) = press().await;
    assert_eq!(code, 201, "still open: {b}");
    assert_eq!(stored().await, 1);
}

// rivet: verifies REQ-OWNERACT-032
#[tokio::test]
async fn an_agent_is_told_that_warte_cannot_read_not_that_nothing_is_there() {
    let s = serve_all(None).await;
    register(&s, "a1", &s.reader).await;
    let pool = db_of(&s).await;
    warte::ghtoken::Store::new(pool.clone())
        .set_repos("a1", &["example-org/tool".into()], &[])
        .await
        .unwrap();
    let id = submit_change(&pool, "example-org/other").await;
    let session = s.token("a1", &["agents:data", "github:token", "lanes:findings"]);
    let helper = s.token("push-helper", &["push:claim"]);
    let action = json!({"schema_version": 1, "action": "merge", "repo": "example-org/tool",
        "machine": "build-host", "command": "gh pr merge 12 --squash",
        "url": "https://github.com/example-org/tool/pull/12", "why": "every check passed",
        "done_when": "pr-merged:example-org/tool#12", "posted_by": "a1"});
    let (code, v) = post_owner_action(&s, "a1", &s.reader, &action).await;
    assert_eq!(code, 201, "{v}");
    let submit = format!("workflow-changes?repo=example-org/tool&base={SHA_A}");
    let none = json!({});
    let withdraw = json!({"id": v["id"], "reason": "merged another way"});
    let wait = json!({"wait": 1});
    let week = json!({"kinds": ["week-questions.v1"]});
    let push = json!({"item": id, "ok": true, "pushed_sha": SHA_B, "revoked": true, "log": []});
    // (table, token, agent, path, body)
    for (table, token, agent, path, body) in [
        ("agents", &session, "a1", "owner-actions", &action),
        ("agents", &session, "a1", "owner-actions/list", &none),
        (
            "agents",
            &session,
            "a1",
            "owner-actions/withdraw",
            &withdraw,
        ),
        ("agents", &session, "a1", "answers/wait", &wait),
        ("week_rounds", &session, "a1", "inbox", &week),
        ("lane_findings", &session, "a1", "findings", &none),
        ("wf_items", &session, "a1", "workflow-changes/list", &none),
        ("wf_items", &session, "a1", submit.as_str(), &none),
        // who the repository is assigned to
        ("agent_github", &session, "a1", submit.as_str(), &none),
        (
            "wf_items",
            &helper,
            "push-helper",
            "workflow-push/claim",
            &none,
        ),
        (
            "wf_items",
            &helper,
            "push-helper",
            "workflow-push/report",
            &push,
        ),
    ] {
        rename(&pool, table, "away").await;
        let (code, b) = agent_post(&s, token, &format!("/api/agents/{agent}/{path}"), body).await;
        rename(&pool, "away", table).await;
        assert_eq!(code, 503, "{table} {path}: {b}");
        assert!(b.contains("can't read its database"), "{table} {path}: {b}");
    }
    // the count of earlier re-runs, and the decisions recorded before: one row
    // of the kind does not decode, so only that read fails
    let rerun = json!({"repo": "example-org/tool", "run": 9, "reason": "the runner was lost"});
    let at = (chrono::Utc::now() - chrono::Duration::hours(1))
        .to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    let record = json!({"schema_version": 1, "id": "chat-1", "question": "Split the release?",
        "options": ["Yes", "No"], "answer": "No", "decided_at": at, "via": "chat (coordinator)",
        "readback_session": "coordinator-readback-1"});
    let recorder = s.token("a1", &["agents:data", "decisions:record"]);
    let row: String = sqlx::query_scalar("SELECT id FROM agents WHERE name = 'a1'")
        .fetch_one(&pool)
        .await
        .unwrap();
    let kind = warte::decisions::recorded::KIND;
    for (kind, token, path, body) in [
        (warte::rerun::KIND, &session, "rerun", &rerun),
        (kind, &recorder, "decisions/recorded", &record),
    ] {
        sqlx::query("INSERT INTO agent_data (id, agent_id, data_type, content, instance_id) VALUES ('junk', ?, ?, x'ff', 'test')")
            .bind(&row)
            .bind(kind)
            .execute(&pool)
            .await
            .unwrap();
        let (code, b) = agent_post(&s, token, &format!("/api/agents/a1/{path}"), body).await;
        sqlx::query("DELETE FROM agent_data WHERE id = 'junk'")
            .execute(&pool)
            .await
            .unwrap();
        assert_eq!(code, 503, "{path}: {b}");
        assert!(b.contains("can't read its database"), "{path}: {b}");
    }
    let path = "/api/agents/a1/decisions/recorded";
    assert_eq!(agent_post(&s, &recorder, path, &record).await.0, 201);
    let (code, b) = agent_post(&s, &recorder, path, &record).await;
    assert!(code == 200 && b.contains("duplicate"), "{code} {b}");
    // with every table back the item is there, and the withdrawal counts
    assert_eq!(list_owner_actions(&s, "a1", &s.reader).await.len(), 1);
    let path = "/api/agents/a1/owner-actions/withdraw";
    let (code, b) = agent_post(&s, &session, path, &withdraw).await;
    assert_eq!(code, 200, "{b}");

    // a push warte could not store is not confirmed to the helper
    let store = warte::wfchange::store::Store::new(pool.clone());
    assert!(store.approve(id, "phone passkey", now()).await);
    let report = || {
        agent_post(
            &s,
            &helper,
            "/api/agents/push-helper/workflow-push/report",
            &push,
        )
    };
    sqlx::query(
        "CREATE TRIGGER refuse BEFORE UPDATE ON wf_items BEGIN SELECT RAISE(ABORT, 'x'); END",
    )
    .execute(&pool)
    .await
    .unwrap();
    let (code, b) = report().await;
    assert_eq!(code, 503, "{b}");
    assert!(b.contains("did not store this push"), "{b}");
    assert_eq!(store.get(id).await.unwrap().state, "approved");
    sqlx::query("DROP TRIGGER refuse")
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(report().await.0, 204);
    assert_eq!(store.get(id).await.unwrap().state, "pushed");
}

// rivet: verifies REQ-OWNERACT-032
// rivet: verifies REQ-WFPUSH-003
#[tokio::test]
async fn nothing_is_approved_or_decided_on_what_warte_cannot_read() {
    let (i, iss) = idp().await;
    let s = serve_all(Some(cfg(&iss))).await;
    let owner = sign_in(&s, &i, "u1", "d1").await;
    let csrf = s.csrf_token(&owner);
    let pool = db_of(&s).await;
    let id = submit_change(&pool, "example-org/tool").await;
    let send = |path: &'static str, body: Value| {
        let (s, owner, csrf) = (&s, &owner, &csrf);
        async move {
            let r = from_page(s, path, &body, owner, csrf, None).await;
            (r.status().as_u16(), r.text().await.unwrap())
        }
    };
    const CHALLENGE: &str = "/api/workflow-changes/challenge";
    let item = json!({"item": id});
    // the signature is not the credential's, so a readable database says 403
    for (table, want) in [
        ("wf_challenges", 503),
        ("wf_items", 503),
        ("wf_credentials", 503),
        ("news_items", 403),
    ] {
        let (code, b) = send(CHALLENGE, item.clone()).await;
        assert_eq!(code, 200, "{b}");
        let c: Value = serde_json::from_str(&b).unwrap();
        let client = json!({"type": "webauthn.get", "challenge": c["challenge"]}).to_string();
        let approve = json!({"item": id, "head": SHA_B, "credential_id": "cGhvbmU",
            "client_data_json": B64.encode(client), "authenticator_data": "AAAA",
            "signature": "AAAA"});
        rename(&pool, table, "away").await;
        let (code, b) = send("/api/workflow-changes/approve", approve).await;
        let again = send(CHALLENGE, item.clone()).await.0;
        rename(&pool, "away", table).await;
        assert_eq!(code, want, "{table}: {b}");
        assert_eq!(b.contains("Nothing was approved."), want == 503, "{b}");
        if table == "wf_items" {
            assert_eq!(again, 503, "no challenge either");
        }
    }
    let store = warte::wfchange::store::Store::new(pool.clone());
    assert_eq!(store.get(id).await.unwrap().state, "submitted");
    // a refusal that is not stored says what still holds
    let refuse = || {
        send(
            "/api/workflow-changes/refuse",
            json!({"item": id, "reason": "no"}),
        )
    };
    for still in ["still waits for approval", "is still approved"] {
        sqlx::query(
            "CREATE TRIGGER refuse BEFORE UPDATE ON wf_items BEGIN SELECT RAISE(ABORT, 'x'); END",
        )
        .execute(&pool)
        .await
        .unwrap();
        let (code, b) = refuse().await;
        sqlx::query("DROP TRIGGER refuse")
            .execute(&pool)
            .await
            .unwrap();
        assert!(code == 503 && b.contains(still), "{code} {b}");
        if still.contains("waits") {
            assert!(store.approve(id, "phone passkey", now()).await);
        }
    }
    assert_eq!(refuse().await.0, 204);
    assert_eq!(store.get(id).await.unwrap().state, "refused");
    // a lane finding that cannot be read is not one that does not exist
    const ACCEPT: &str = "/api/lanes/findings/accept";
    assert_eq!(send(ACCEPT, json!({"id": 1})).await.0, 404);
    rename(&pool, "lane_findings", "away").await;
    let (code, b) = send(ACCEPT, json!({"id": 1})).await;
    assert_eq!((code, b.as_str()), (500, "database error"));
}
