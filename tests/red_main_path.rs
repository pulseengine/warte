//! A red main from the ledger to the inbox (REQ-ROUTE-008..011), through
//! warte's real pass, database and router, with GitHub's API faked locally.
//! The ledger's records carry no branch, so each has to be looked up.

use axum::{
    extract::{Path, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use base64::engine::general_purpose::STANDARD;
use base64::Engine as _;
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};
use warte::hub::model::JobRecord;

const PK8: &[u8] = include_bytes!("fixtures/oidc-test-rsa.pk8");
const H: i64 = 3600;

#[derive(Default)]
struct Gh {
    /// Runs whose branch was asked for.
    asked: Vec<u64>,
    /// GitHub answers 500 for every run.
    down: bool,
    /// GitHub answers 500 for these runs only.
    refused: Vec<u64>,
    /// GitHub answers 404 for every run.
    gone: bool,
}
type Mock = Arc<Mutex<Gh>>;

async fn mint(Json(body): Json<Value>) -> Response {
    let exp = chrono::Utc::now() + chrono::Duration::hours(1);
    (
        StatusCode::CREATED,
        Json(
            json!({"token": "ghs_planted", "permissions": body["permissions"],
            "expires_at": exp.to_rfc3339_opts(chrono::SecondsFormat::Secs, true)}),
        ),
    )
        .into_response()
}

async fn a_run(
    State(m): State<Mock>,
    Path((_o, _r, run)): Path<(String, String, u64)>,
) -> Response {
    let mut g = m.lock().unwrap();
    g.asked.push(run);
    if g.down || g.refused.contains(&run) {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    }
    if g.gone {
        return StatusCode::NOT_FOUND.into_response();
    }
    let feature = run == 301 || (400..500).contains(&run);
    let branch = if feature { "feat/x" } else { "main" };
    Json(json!({"id": run, "head_branch": branch})).into_response()
}

async fn jobs(Path((_o, _r, run)): Path<(String, String, u64)>) -> Json<Value> {
    Json(
        json!({"jobs": [{"id": run * 10, "name": "test", "conclusion": "failure",
        "head_sha": "a".repeat(40), "steps": [{"name": "fetch", "conclusion": "failure"}]}]}),
    )
}

async fn annotations(Path((_o, _r, check)): Path<(String, String, u64)>) -> Json<Value> {
    Json(json!([{"annotation_level": "failure",
        "message": format!("Failed to connect to the download host after {check} ms")}]))
}

/// The key as GitHub hands it out, PKCS#1.
fn pem(pk8: &[u8]) -> String {
    fn header(b: &[u8], i: usize) -> (usize, usize) {
        let l = b[i + 1] as usize;
        if l < 0x80 {
            return (i + 2, l);
        }
        let n = l & 0x7f;
        let len = b[i + 2..i + 2 + n]
            .iter()
            .fold(0usize, |a, x| (a << 8) | *x as usize);
        (i + 2 + n, len)
    }
    let (mut i, _) = header(pk8, 0);
    for _ in 0..2 {
        let (s, l) = header(pk8, i);
        i = s + l;
    }
    let (s, l) = header(pk8, i);
    let b = STANDARD.encode(&pk8[s..s + l]);
    let lines: Vec<&str> = b
        .as_bytes()
        .chunks(64)
        .map(|c| std::str::from_utf8(c).unwrap())
        .collect();
    format!(
        "-----BEGIN RSA PRIVATE KEY-----\n{}\n-----END RSA PRIVATE KEY-----\n",
        lines.join("\n")
    )
}

fn rec(repo: &str, wf: &str, run: u64, at: i64, result: &str) -> JobRecord {
    JobRecord {
        d: warte::hub::report::day_of(at),
        id: run * 10,
        run,
        att: 1,
        repo: repo.into(),
        wf: wf.into(),
        job: "test".into(),
        pool: "p".into(),
        runner: "r".into(),
        ev: "push".into(),
        c: at - 60,
        s: Some(at - 50),
        e: Some(at),
        r: result.into(),
        sig: None,
        br: None,
    }
}

struct T {
    dir: tempfile::TempDir,
    gh: Mock,
    state: warte::server::AppState,
}

async fn world(down: bool) -> T {
    let now = warte::hub::now();
    world_of(
        down,
        vec![
            rec("jig", "CI", 101, now - 3 * H, "success"),
            rec("jig", "CI", 102, now - 2 * H, "failure"),
            rec("kiln", "CI", 201, now - 2 * H + 300, "failure"),
            rec("jig", "Docs", 301, now - 2 * H, "failure"),
        ],
    )
    .await
}

async fn world_of(down: bool, recs: Vec<JobRecord>) -> T {
    let gh: Mock = Arc::new(Mutex::new(Gh {
        down,
        ..Default::default()
    }));
    let api = Router::new()
        .route("/app/installations/{i}/access_tokens", post(mint))
        .route("/repos/{o}/{r}/actions/runs/{run}", get(a_run))
        .route("/repos/{o}/{r}/actions/runs/{run}/jobs", get(jobs))
        .route(
            "/repos/{o}/{r}/check-runs/{c}/annotations",
            get(annotations),
        )
        .route(
            "/search/issues",
            get(|| async { Json(json!({"items": []})) }),
        )
        .with_state(gh.clone());
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let api_base = format!("http://{}", l.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(l, api).await.unwrap() });

    let dir = tempfile::tempdir().unwrap();
    let key = dir.path().join("app.pem");
    std::fs::write(&key, pem(PK8)).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&key, std::fs::Permissions::from_mode(0o600)).unwrap();
    }
    let config = warte::Config {
        db_path: dir.path().join("state.db"),
        ca_cert_path: dir.path().join("ca.pem"),
        ca_key_path: dir.path().join("ca-key.pem"),
        ..Default::default()
    };
    let db = warte::db::Database::connect(&config.db_path).await.unwrap();
    for name in ["jig", "kiln", "tower"] {
        sqlx::query(
            "INSERT INTO agents (id, name, identity_type, public_key, access_rights, \
             health_status, instance_id, created_at, updated_at) \
             VALUES (?, ?, 'token', x'6b', '[]', 'unknown', 'test', 'now', 'now')",
        )
        .bind(format!("row-{name}"))
        .bind(name)
        .execute(db.pool())
        .await
        .unwrap();
    }
    let mut state = warte::server::build_state(config, db).unwrap();
    let data = dir.path().display().to_string();
    state.config.hub = Some(
        toml::from_str(&format!(
            "udp = \"127.0.0.1:0\"\nallow = []\norg = \"example-org\"\ndata_dir = {data:?}\n"
        ))
        .unwrap(),
    );
    state.config.github_app = Some(
        toml::from_str(&format!(
            "app_id = 1\ninstallation_id = 2\naccount = \"example-org\"\nkey_path = {:?}\napi_base = {api_base:?}\n",
            key.display().to_string()
        ))
        .unwrap(),
    );
    state.config.routing =
        Some(toml::from_str("coordinator = \"tower\"\naccount = \"example-org\"\n").unwrap());

    let now = warte::hub::now();
    let hub = warte::hub::Hub::open(&data, "example-org").unwrap();
    hub.ingest_ledger(recs, vec![]);
    state.hub = Some(hub);
    let store = warte::briefing::Store::open(&data).unwrap();
    let today = warte::hub::report::day_of(now);
    let facts = warte::briefing::Facts {
        org: "example-org".into(),
        from: today.clone(),
        until: today,
        known_repos: vec!["jig".into(), "kiln".into()],
        default_branches: [
            ("jig".to_string(), "main".to_string()),
            ("kiln".to_string(), "main".to_string()),
        ]
        .into(),
        ..Default::default()
    };
    store.put(&warte::briefing::from_facts(facts, now)).unwrap();
    state.briefing = Some(Arc::new(store));
    T { dir, gh, state }
}

/// Run one pass from the state on disk, and serve warte with its result.
async fn pass(t: &mut T) -> (warte::routing::Shared, String) {
    let path = t.dir.path().join("routing.json");
    let before = std::fs::metadata(&path).and_then(|m| m.modified()).ok();
    let shared: warte::routing::Shared = Default::default();
    t.state.routing = Some(shared.clone());
    warte::routing::run::spawn(t.state.clone(), shared.clone());
    let mut written = false;
    for _ in 0..400 {
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
        // the pass's last step: the state file, then the shared state
        if std::fs::metadata(&path).and_then(|m| m.modified()).ok() != before {
            written = true;
            break;
        }
    }
    assert!(written, "the pass did not finish");
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    let app = warte::server::build_router(t.state.clone());
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", l.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    (shared, base)
}

async fn inbox(t: &T, base: &str, agent: &str) -> Vec<Value> {
    let token = warte::auth::mint_agent_token_with(&t.state.config, agent, 1, &[]).unwrap();
    let v: Value = warte::tls::client()
        .post(format!("{base}/api/agents/{agent}/inbox"))
        .bearer_auth(token)
        .json(&json!({}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    v["items"].as_array().unwrap().clone()
}

async fn strip(base: &str) -> String {
    warte::tls::client()
        .get(format!("{base}/api/dashboard/nav-state"))
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap()
}

/// The ledger's day files cannot be read: a directory is in their place.
fn ledger_away(dir: &std::path::Path) {
    let (ledger, kept) = (dir.join("ledger"), dir.join("kept"));
    std::fs::rename(&ledger, &kept).unwrap();
    for f in std::fs::read_dir(&kept).unwrap() {
        std::fs::create_dir_all(ledger.join(f.unwrap().file_name())).unwrap();
    }
}

fn ledger_back(dir: &std::path::Path) {
    std::fs::remove_dir_all(dir.join("ledger")).unwrap();
    std::fs::rename(dir.join("kept"), dir.join("ledger")).unwrap();
}

/// A table taken away gets a name of its own: another connection may still
/// know the last one and refuses to use its name again.
async fn run(t: &T, sql: &'static str) {
    sqlx::query(sql).execute(t.state.db.pool()).await.unwrap();
}

/// A pass that must change nothing: the state file stays as it is.
async fn skipped_pass(t: &T, what: &str) {
    let path = t.dir.path().join("routing.json");
    let before = std::fs::read(&path).unwrap();
    let shared: warte::routing::Shared = Default::default();
    warte::routing::run::spawn(t.state.clone(), shared.clone());
    tokio::time::sleep(std::time::Duration::from_secs(2)).await;
    assert_eq!(std::fs::read(&path).unwrap(), before, "{what}");
    assert!(!shared.lock().unwrap().entries.is_empty(), "{what}");
}

/// A red main of jig whose record names its branch.
fn red(run: u64, at: i64) -> JobRecord {
    JobRecord {
        br: Some("main".into()),
        ..rec("jig", "CI", run, at, "failure")
    }
}

// rivet: verifies REQ-OWNERACT-032
#[tokio::test(flavor = "multi_thread")]
async fn a_pass_that_cannot_read_takes_no_main_as_fixed() {
    let mut t = world_of(false, vec![red(102, warte::hub::now() - 2 * H)]).await;
    let (shared, base) = pass(&mut t).await;
    assert_eq!(shared.lock().unwrap().entries.len(), 1);
    assert!(!strip(&base).await.contains("red-main-unread"));
    ledger_away(t.dir.path());
    let s = strip(&base).await;
    assert!(s.contains("red-main-unread"), "{s}");
    skipped_pass(&t, "the ledger is unread").await;
    ledger_back(t.dir.path());
    let s = strip(&base).await;
    assert!(!s.contains("red-main-unread"), "{s}");
    // nor is anybody told that a red main has no owner or no answer
    run(&t, "ALTER TABLE agents RENAME TO away_agents").await;
    skipped_pass(&t, "the agents are unread").await;
    run(&t, "ALTER TABLE away_agents RENAME TO agents").await;
    run(&t, "ALTER TABLE agent_data RENAME TO away_agent_data").await;
    skipped_pass(&t, "the answers are unread").await;
    run(&t, "ALTER TABLE away_agent_data RENAME TO agent_data").await;
    // the inbox: a row of its red mains that does not decode
    run(&t, "INSERT INTO agent_data (id, agent_id, data_type, content, instance_id) VALUES ('junk', 'row-jig', 'ci-red.v1', x'ff', 'test')").await;
    let token = warte::auth::mint_agent_token_with(&t.state.config, "jig", 1, &[]).unwrap();
    let r = warte::tls::client()
        .post(format!("{base}/api/agents/jig/inbox"))
        .bearer_auth(token)
        .json(&json!({}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status().as_u16(), 503);
    run(&t, "DELETE FROM agent_data WHERE id = 'junk'").await;
    assert_eq!(inbox(&t, &base, "jig").await.len(), 1);
}

/// warte with `[notify]` to a server that counts what it gets, and one ready
/// step that waits for jig's red main.
async fn notified() -> (T, Arc<Mutex<Vec<String>>>) {
    let mut t = world_of(false, vec![red(102, warte::hub::now() - 2 * H)]).await;
    let got: Arc<Mutex<Vec<String>>> = Default::default();
    let to = got.clone();
    let ntfy = Router::new().route(
        "/",
        post(move |b: String| async move {
            to.lock().unwrap().push(b);
        }),
    );
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/", l.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(l, ntfy).await.unwrap() });
    t.state.config.notify =
        Some(toml::from_str(&format!("ntfy_url = {url:?}\ntopic = \"steps\"\n")).unwrap());
    let item = json!({"id": "x1", "received_at": "2026-12-03T10:00:00Z", "item": {"schema_version": 1,
        "action": "rerun", "repo": "example-org/jig", "machine": "build-host",
        "command": "gh run rerun 102", "why": "main is red",
        "done_when": "run-success:example-org/jig:102"}});
    let kind = warte::owneractions::KIND;
    assert!(warte::owneractions::resolve::put(&t.state, "row-jig", kind, &item).await);
    run(
        &t,
        "INSERT INTO owner_action_state VALUES ('x1', 'ready', NULL, 1, 100)",
    )
    .await;
    (t, got)
}

async fn notices(t: &T) -> i64 {
    sqlx::query_scalar("SELECT COUNT(*) FROM owner_action_notices")
        .fetch_one(t.state.db.pool())
        .await
        .unwrap()
}

// rivet: verifies REQ-OWNERACT-032
#[tokio::test(flavor = "multi_thread")]
async fn a_notice_for_a_red_main_is_kept_until_the_ledger_can_be_read() {
    let (t, got) = notified().await;
    // no window is ever open: only a red main may send
    run(
        &t,
        "INSERT INTO attention_schedules VALUES ('u1', '{\"timezone\":\"UTC\",\"windows\":[]}', 'now')",
    )
    .await;
    ledger_away(t.dir.path());
    warte::owneractions::notice::send(&t.state, warte::hub::now()).await;
    assert_eq!(notices(&t).await, 0, "nothing recorded as sent");
    assert!(got.lock().unwrap().is_empty());
    ledger_back(t.dir.path());
    for n in 0..2 {
        warte::owneractions::notice::send(&t.state, warte::hub::now() + n).await;
        assert_eq!(notices(&t).await, 1);
        assert_eq!(got.lock().unwrap().len(), 1, "once");
    }
    // when the last one was sent cannot be read: not again
    run(&t, "INSERT INTO owner_action_notices VALUES (1, 1, 'x')").await;
    warte::owneractions::notice::send(&t.state, warte::hub::now() + 60).await;
    assert_eq!(got.lock().unwrap().len(), 1, "not twice");
}

// rivet: verifies REQ-OWNERACT-032
#[tokio::test(flavor = "multi_thread")]
async fn a_notice_that_could_not_be_checked_is_sent_once_by_a_later_pass() {
    let (t, got) = notified().await;
    // a window is always open
    run(
        &t,
        "INSERT INTO attention_schedules VALUES ('u1', '{\"timezone\":\"UTC\",\"windows\":[{\"from\":\"00:00\",\"to\":\"12:00\"},{\"from\":\"12:00\",\"to\":\"00:00\"}]}', 'now')",
    )
    .await;
    let now = warte::hub::now();
    let send = || warte::owneractions::notice::send(&t.state, now);
    for (away, back) in [
        (
            "ALTER TABLE attention_schedules RENAME TO away_attention_schedules",
            "ALTER TABLE away_attention_schedules RENAME TO attention_schedules",
        ),
        (
            "ALTER TABLE owner_action_notices RENAME TO away_owner_action_notices",
            "ALTER TABLE away_owner_action_notices RENAME TO owner_action_notices",
        ),
        (
            "ALTER TABLE owner_action_state RENAME TO away_owner_action_state",
            "ALTER TABLE away_owner_action_state RENAME TO owner_action_state",
        ),
        (
            "ALTER TABLE agent_data RENAME TO away_agent_data",
            "ALTER TABLE away_agent_data RENAME TO agent_data",
        ),
    ] {
        run(&t, away).await;
        send().await;
        run(&t, back).await;
        assert!(got.lock().unwrap().is_empty(), "{away}");
        assert_eq!(notices(&t).await, 0, "{away}: nothing recorded as sent");
    }
    for _ in 0..2 {
        send().await;
        assert_eq!((notices(&t).await, got.lock().unwrap().len()), (1, 1));
    }
}

// rivet: verifies REQ-ROUTE-008
// rivet: verifies REQ-ROUTE-010
// rivet: verifies REQ-ROUTE-011
#[tokio::test(flavor = "multi_thread")]
async fn a_red_main_without_a_branch_reaches_its_agent_then_the_coordinator_as_one_notice() {
    let mut t = world(false).await;
    let (shared, base) = pass(&mut t).await;
    let st = shared.lock().unwrap().clone();
    let mut red: Vec<(String, u64)> = st
        .entries
        .values()
        .map(|e| (e.repo.clone(), e.run))
        .collect();
    red.sort();
    assert_eq!(
        red,
        [("jig".to_string(), 102), ("kiln".to_string(), 201)],
        "a feature branch's failure is no red main"
    );
    // each needed run was read once, the older green one only for the self-test
    let mut asked = t.gh.lock().unwrap().asked.clone();
    asked.sort();
    assert_eq!(asked, [101, 102, 201, 301]);
    // the agents are told first; the coordinator not yet
    assert_eq!(inbox(&t, &base, "jig").await[0]["id"], "ci-red-102");
    assert!(inbox(&t, &base, "tower").await.is_empty());
    let s = strip(&base).await;
    assert!(s.contains("jig is red on main: CI"), "{s}");
    assert!(!s.contains("red-main-check"), "{s}");
    // the planted red run arrived as a notice marked as a test, and shows
    // nowhere else
    assert!(st.check.ok_at.is_some(), "{:?}", st.check.why);
    let rows: Vec<(String,)> =
        sqlx::query_as("SELECT content FROM agent_data WHERE agent_id = 'row-tower'")
            .fetch_all(t.state.db.pool())
            .await
            .unwrap();
    assert_eq!(rows.len(), 1);
    let row: Value = serde_json::from_str(&rows[0].0).unwrap();
    assert_eq!(
        (&row["repo"], &row["test"]),
        (&json!("warte-self-test"), &json!(true))
    );
    assert!(!s.contains("warte-self-test"));

    // an hour after their agents were told, unanswered: one notice for both
    let path = t.dir.path().join("routing.json");
    let mut f: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    for e in f["entries"].as_object_mut().unwrap().values_mut() {
        e["notified_at"] = json!(e["notified_at"].as_i64().unwrap() - H);
    }
    std::fs::write(&path, f.to_string()).unwrap();
    let (_, base) = pass(&mut t).await;
    let v = inbox(&t, &base, "tower").await;
    assert_eq!(v.len(), 1, "{v:?}");
    assert_eq!(v[0]["also"].as_array().unwrap().len(), 1);
    let text = warte::routing::client::text(&v);
    assert!(
        text.contains("same cause: ") && text.contains("red "),
        "{text}"
    );
    let rows: (i64,) =
        sqlx::query_as("SELECT COUNT(*) FROM agent_data WHERE agent_id = 'row-tower'")
            .fetch_one(t.state.db.pool())
            .await
            .unwrap();
    assert_eq!(rows.0, 2, "the test notice and one escalation");
}

// rivet: verifies REQ-ROUTE-009
// rivet: verifies REQ-ROUTE-011
#[tokio::test(flavor = "multi_thread")]
async fn when_the_branches_cannot_be_read_the_coordinator_is_told_instead_of_silence() {
    let mut t = world(true).await;
    let (shared, base) = pass(&mut t).await;
    let st = shared.lock().unwrap().clone();
    assert!(st.entries.is_empty(), "never guessed as red");
    assert_eq!(st.gap.since.len(), 3);
    let ids = |v: &[Value]| -> Vec<String> {
        v.iter()
            .map(|i| i["id"].as_str().unwrap().to_string())
            .collect()
    };
    let v = inbox(&t, &base, "tower").await;
    assert_eq!(ids(&v), ["ci-red-self-test"], "{v:?}");
    assert!(strip(&base).await.contains("red-main-check"));
    // it lasts longer than an hour: the gap itself is an item too
    let path = t.dir.path().join("routing.json");
    let mut f: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    for s in f["gap"]["since"].as_object_mut().unwrap().values_mut() {
        *s = json!(s.as_i64().unwrap() - H);
    }
    std::fs::write(&path, f.to_string()).unwrap();
    let (_, base) = pass(&mut t).await;
    let v = inbox(&t, &base, "tower").await;
    assert_eq!(ids(&v), ["ci-red-unplaced", "ci-red-self-test"], "{v:?}");
    // what waits is named
    let what = v[0]["workflow"].as_str().unwrap();
    assert!(what.contains("jig: CI"), "{what}");
    assert!(inbox(&t, &base, "jig").await.is_empty());
}

/// A passing push whose record came with its branch.
fn green(run: u64, at: i64, br: &str) -> JobRecord {
    JobRecord {
        br: Some(br.into()),
        ..rec("jig", "CI", run, at, "success")
    }
}

// rivet: verifies REQ-ROUTE-011
#[tokio::test(flavor = "multi_thread")]
async fn the_daily_test_passes_only_when_github_answered() {
    let now = warte::hub::now();
    // every branch is known, so nothing but the test asks GitHub
    let mut t = world_of(true, vec![green(101, now - 3 * H, "main")]).await;
    let (shared, base) = pass(&mut t).await;
    let check = shared.lock().unwrap().check.clone();
    assert_eq!(check.ok_at, None, "GitHub answers nothing");
    assert_eq!(inbox(&t, &base, "tower").await[0]["id"], "ci-red-self-test");
    // the same with GitHub answering passes
    let mut t = world_of(false, vec![green(101, now - 3 * H, "main")]).await;
    let (shared, base) = pass(&mut t).await;
    let check = shared.lock().unwrap().check.clone();
    assert!(check.ok_at.is_some(), "{:?}", check.why);
    assert!(inbox(&t, &base, "tower").await.is_empty());
}

// rivet: verifies REQ-ROUTE-011
#[tokio::test(flavor = "multi_thread")]
async fn newer_pushes_to_other_branches_neither_hide_the_test_run_nor_count_as_a_fault() {
    let now = warte::hub::now();
    let other = |n: u64| green(400 + n, now - 2 * H, "feat/x");
    let mut recs: Vec<JobRecord> = (0..12).map(other).collect();
    recs.push(green(101, now - 3 * H, "main"));
    let mut t = world_of(false, recs).await;
    let (shared, _) = pass(&mut t).await;
    let check = shared.lock().unwrap().check.clone();
    assert!(check.ok_at.is_some(), "{:?}", check.why);
    // none on the default branch: nothing was checked, and no fault reported
    let mut t = world_of(false, (0..12).map(other).collect()).await;
    let (shared, base) = pass(&mut t).await;
    let check = shared.lock().unwrap().check.clone();
    assert_eq!((check.ok_at, check.why), (None, None));
    assert!(inbox(&t, &base, "tower").await.is_empty());
}

// rivet: verifies REQ-ROUTE-011
#[tokio::test(flavor = "multi_thread")]
async fn after_a_refused_read_the_next_run_is_tested_and_a_github_that_knows_no_run_is_a_fault() {
    let now = warte::hub::now();
    let recs = || {
        vec![
            green(101, now - 3 * H, "main"),
            green(102, now - 2 * H, "main"),
        ]
    };
    // the newest run's read fails once: the next run is tested
    let mut t = world_of(false, recs()).await;
    t.gh.lock().unwrap().refused = vec![102];
    let (shared, base) = pass(&mut t).await;
    let check = shared.lock().unwrap().check.clone();
    assert!(check.ok_at.is_some(), "{:?}", check.why);
    assert!(inbox(&t, &base, "tower").await.is_empty());
    // GitHub knows none of the runs: said at once
    let mut t = world_of(false, recs()).await;
    t.gh.lock().unwrap().gone = true;
    let (shared, base) = pass(&mut t).await;
    let check = shared.lock().unwrap().check.clone();
    assert_eq!(check.ok_at, None);
    assert!(check.why.is_some(), "idle: {}", check.idle);
    assert_eq!(inbox(&t, &base, "tower").await[0]["id"], "ci-red-self-test");
}

// rivet: verifies REQ-ROUTE-011
#[tokio::test(flavor = "multi_thread")]
async fn runs_already_looked_up_no_longer_hide_the_test_run() {
    let now = warte::hub::now();
    // no record carries its branch, and the twelve newest are not main's
    let mut recs: Vec<JobRecord> = (0..12)
        .map(|n| rec("jig", "CI", 400 + n, now - 2 * H, "success"))
        .collect();
    recs.push(rec("jig", "CI", 101, now - 3 * H, "success"));
    let mut t = world_of(false, recs).await;
    let (shared, _) = pass(&mut t).await;
    let check = shared.lock().unwrap().check.clone();
    assert_eq!((check.ok_at, check.why), (None, None));
    let path = t.dir.path().join("routing.json");
    let mut f: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    f["check"]["tried_at"] = json!(now - H - 1);
    std::fs::write(&path, f.to_string()).unwrap();
    let (shared, _) = pass(&mut t).await;
    let check = shared.lock().unwrap().check.clone();
    assert!(check.ok_at.is_some(), "{:?}", check.why);
}
