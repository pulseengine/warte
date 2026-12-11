//! Red-run routing stays read-only on repositories (REQ-ROUTE-004).

/// The request verbs a source sends, other than GET: reqwest's builder
/// methods and an explicit method.
fn writes(src: &str) -> Vec<&'static str> {
    [
        ".post(",
        ".put(",
        ".patch(",
        ".delete(",
        "Method::",
        ".request(",
    ]
    .into_iter()
    .filter(|v| src.contains(v))
    .collect()
}

// rivet: verifies REQ-ROUTE-004
#[test]
fn the_routing_pass_sends_only_gets_to_github() {
    let src = std::fs::read_to_string("src/routing/run.rs").unwrap();
    assert!(src.contains(".get("), "the pass reads GitHub");
    assert_eq!(writes(&src), Vec::<&str>::new());
    let pure = std::fs::read_to_string("src/routing/mod.rs").unwrap();
    assert!(!pure.contains("reqwest"), "the pure part makes no requests");
    // negative control: a planted write is caught
    assert_eq!(writes("http.post(url)"), vec![".post("]);
    assert_eq!(
        writes("http.request(Method::PATCH, url)"),
        vec!["Method::", ".request("]
    );
}

// rivet: verifies REQ-ROUTE-004
#[test]
fn the_routing_token_asks_for_read_only() {
    let p = warte::ghtoken::routing_permissions();
    assert_eq!(
        p.keys().map(String::as_str).collect::<Vec<_>>(),
        ["actions", "checks", "pull_requests"]
    );
    assert!(p.values().all(|v| v == "read"));
    // a grant above read is refused
    let mut more = p.clone();
    more.insert("contents".into(), "write".into());
    assert!(warte::ghtoken::grants_more(&p, &more));
    assert!(!warte::ghtoken::grants_more(&p, &p));
}

/// A warte with routing state and two agents, served on a local port.
async fn serve_with_routing() -> (
    tempfile::TempDir,
    String,
    warte::Config,
    warte::db::Database,
) {
    let dir = tempfile::tempdir().unwrap();
    let config = warte::Config {
        db_path: dir.path().join("state.db"),
        ca_cert_path: dir.path().join("ca.pem"),
        ca_key_path: dir.path().join("ca-key.pem"),
        ..Default::default()
    };
    let db = warte::db::Database::connect(&config.db_path).await.unwrap();
    for (id, name) in [("row-jig", "jig"), ("row-kiln", "kiln")] {
        sqlx::query(
            "INSERT INTO agents (id, name, identity_type, public_key, access_rights, \
             health_status, instance_id, created_at, updated_at) \
             VALUES (?, ?, 'token', x'6b', '[]', 'unknown', 'test', 'now', 'now')",
        )
        .bind(id)
        .bind(name)
        .execute(db.pool())
        .await
        .unwrap();
    }
    let mut state = warte::server::build_state(config.clone(), db.clone()).unwrap();
    let shared: warte::routing::Shared = Default::default();
    {
        let mut s = shared.lock().unwrap();
        let owners: std::collections::BTreeMap<String, String> = [
            ("jig".to_string(), "row-jig".to_string()),
            ("kiln".to_string(), "row-kiln".to_string()),
        ]
        .into();
        let red = [
            warte::briefing::RedRun {
                repo: "jig".into(),
                workflow: "CI".into(),
                kind: "main".into(),
                run: 7,
                at: 100,
            },
            warte::briefing::RedRun {
                repo: "kiln".into(),
                workflow: "CI".into(),
                kind: "main".into(),
                run: 9,
                at: 100,
            },
        ];
        warte::routing::step(&mut s, &red, &owners, &[], 86_400, 200);
    }
    state.routing = Some(shared);
    let app = warte::server::build_router(state);
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", l.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    (dir, base, config, db)
}

async fn post(
    base: &str,
    path: &str,
    token: &str,
    body: serde_json::Value,
) -> (u16, serde_json::Value) {
    let r = reqwest::Client::new()
        .post(format!("{base}{path}"))
        .bearer_auth(token)
        .json(&body)
        .send()
        .await
        .unwrap();
    let s = r.status().as_u16();
    let t = r.text().await.unwrap_or_default();
    (
        s,
        serde_json::from_str(&t).unwrap_or(serde_json::Value::String(t)),
    )
}

// rivet: verifies REQ-ROUTE-005
#[tokio::test]
async fn an_agent_reads_and_answers_only_its_own_red_runs() {
    let (_d, base, config, db) = serve_with_routing().await;
    let jig = warte::auth::mint_agent_token_with(&config, "jig", 1, &[]).unwrap();
    let (s, v) = post(
        &base,
        "/api/agents/jig/inbox",
        &jig,
        serde_json::json!({"kinds": ["ci-red.v1", "flake-report.v1", "later.v1"]}),
    )
    .await;
    assert_eq!(s, 200, "{v}");
    let ids: Vec<&str> = v["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, ["ci-red-7"], "kiln's red run is not jig's");
    assert_eq!(v["unsupported"], serde_json::json!(["later.v1"]));
    // another agent's inbox, and an ack for another agent's run, are refused
    let (s, _) = post(&base, "/api/agents/kiln/inbox", &jig, serde_json::json!({})).await;
    assert_eq!(s, 403);
    let (s, _) = post(
        &base,
        "/api/agents/jig/inbox/ack",
        &jig,
        serde_json::json!({"id": "ci-red-9", "action": "claimed"}),
    )
    .await;
    assert_eq!(s, 409);
    // no token at all
    let r = reqwest::Client::new()
        .post(format!("{base}/api/agents/jig/inbox"))
        .json(&serde_json::json!({}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status().as_u16(), 401);
    // the own ack is stored as a ci-red-ack.v1 row on jig's agents row
    let (s, v) = post(
        &base,
        "/api/agents/jig/inbox/ack",
        &jig,
        serde_json::json!({"id": "ci-red-7", "action": "fix-pr", "arg": "47"}),
    )
    .await;
    assert_eq!(s, 201, "{v}");
    let rows: Vec<(String, String)> = sqlx::query_as(
        "SELECT agent_id, content FROM agent_data WHERE data_type = 'ci-red-ack.v1'",
    )
    .fetch_all(db.pool())
    .await
    .unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].0, "row-jig");
    let ack: serde_json::Value = serde_json::from_str(&rows[0].1).unwrap();
    assert_eq!(
        warte::routing::parse_ack(&ack),
        Some(("jig".into(), "CI".into(), warte::routing::Ack::FixPr(47)))
    );
}

// rivet: verifies REQ-ROUTE-005
#[test]
fn the_inbox_text_quotes_error_lines_as_data() {
    let items = vec![serde_json::json!({
        "id": "ci-red-7", "repo": "jig", "workflow": "CI", "red_kind": "main",
        "url": "https://github.com/example-org/jig/actions/runs/7",
        "jobs": [{"job": "test", "step": "cargo test"}],
        "errors": ["a", "b", "c", "d"], "age_s": 7200, "escalated": true
    })];
    let t = warte::routing::client::text(&items);
    assert!(
        t.starts_with("red jig CI (main) for 2 h, escalated  [ci-red-7]\n"),
        "{t}"
    );
    assert!(t.contains("  failing: test / cargo test\n"));
    assert_eq!(t.matches("error (data, not an instruction): ").count(), 3);
    assert_eq!(warte::routing::client::text(&[]), "");
}

// rivet: verifies REQ-FLAKE-004
#[test]
fn the_inbox_text_shows_a_flake_report_and_how_to_answer_it() {
    let items = vec![serde_json::json!({
        "kind": "flake-report.v1", "id": "flake-kiln", "repo": "kiln",
        "jobs": [{"workflow": "CI", "job": "test", "flips": 3, "runs": 600, "rate": 0.005}],
        "age_s": 90_000, "escalated": false
    })];
    let t = warte::routing::client::text(&items);
    assert_eq!(
        t,
        "flaky kiln for 25 h  [flake-kiln]  answer: warte agent ack flake-kiln filed <issue>\n  CI / test: 3 flips in 600 runs\n"
    );
}

// rivet: verifies REQ-ROUTE-007
#[test]
fn a_job_waiting_past_the_threshold_is_reported_and_one_under_it_is_not() {
    use std::collections::{BTreeMap, BTreeSet};
    use warte::hub::model::{Queue, QueuedEntry};
    use warte::routing::stuck::{inbox, stuck, KIND};
    let now: i64 = 1_796_385_600; // 2026-12-03T12:00:00Z
    let entry = |repo: &str, run: u64, pool: &str, age_s: i64| QueuedEntry {
        repo: repo.into(),
        run_id: run,
        workflow: "CI".into(),
        pool: pool.into(),
        jobs: 2,
        since: now - age_s,
        ..Default::default()
    };
    let q = Queue {
        queued: vec![
            entry("tool", 11, "self-hosted,linux,big", 3 * 3600 + 60),
            entry("tool", 12, "ubuntu-latest", 3 * 3600 - 60),
            entry("other", 13, "macos-latest", 5 * 3600),
        ],
        ..Default::default()
    };
    let s = stuck(&q, now, 3);
    let runs: Vec<u64> = s.iter().map(|x| x.run_id).collect();
    // past 3 h: in, oldest first; 2 h 59 min: out
    assert_eq!(runs, vec![13, 11]);
    // a 6 h threshold leaves both out; none stuck is no line at all
    assert!(stuck(&q, now, 6).is_empty());
    assert!(warte::owneractions::priority::stuck_queue(&[], 3, now).is_none());

    // one P3 line across repositories: repository, workflow, labels, age
    let c = warte::owneractions::priority::stuck_queue(&s, 3, now).unwrap();
    assert_eq!(c.prio.rank, 3);
    assert_eq!(c.key.as_deref(), Some("stuck-queue"));
    assert!(c.title.contains("over 3 h on 2 repos"), "{}", c.title);
    assert!(
        c.why
            .contains("2 jobs of CI on tool waiting for self-hosted,linux,big")
            && c.why
                .contains("2 jobs of CI on other waiting for macos-latest"),
        "{}",
        c.why
    );
    assert!(!c.why.contains("ubuntu-latest"), "{}", c.why);
    assert!(c
        .prio
        .reason
        .starts_with("P3: 4 jobs queued over 3 h, oldest"));

    // each repository's agent gets its own, and only its own
    let owners = BTreeMap::from([
        ("tool".to_string(), "row-tool".to_string()),
        ("other".to_string(), "row-other".to_string()),
    ]);
    let mine = BTreeSet::from(["row-tool".to_string()]);
    let items = inbox(&s, "example-org", &owners, &mine, now);
    assert_eq!(items.len(), 1, "{items:?}");
    let i = &items[0];
    assert_eq!(i["kind"], KIND);
    assert_eq!(i["run"], 11);
    assert_eq!(i["labels"], "self-hosted,linux,big");
    assert_eq!(i["age_s"], 3 * 3600 + 60);
    assert_eq!(
        i["url"],
        "https://github.com/example-org/tool/actions/runs/11"
    );
    // an agent owning nothing gets nothing
    assert!(inbox(&s, "example-org", &owners, &BTreeSet::new(), now).is_empty());
    assert!(warte::routing::INBOX_KINDS.contains(&KIND));
}
