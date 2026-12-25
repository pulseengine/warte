//! REQ-NAMES-001 over every address that opens without a sign-in: a
//! repository planted in each source warte reads from must not show there,
//! and a question about it gets the answer an unknown name gets.

use serde_json::{json, Value};
use warte::hub::now;
use warte::login::{NAMES_ALL, PUBLIC, SIGNED_IN, SIGNED_IN_OR_RIGHT};

/// Everything written in the planted repository holds this word.
const WORD: &str = "hushed";
const REPO: &str = "hushed-app";

struct Tower {
    _dir: tempfile::TempDir,
    base: String,
    /// A token of the agent named after the planted repository.
    own: String,
    other: String,
    wrong: String,
    /// `agents:any`, as the owner's own view has it.
    any: String,
    config: warte::config::Config,
}

fn snapshot() -> Value {
    let (t, w) = (now(), "hushed-text");
    let mut s = serde_json::to_value(warte::hub::model::Snapshot::default()).unwrap();
    s["host"] = "ci-test".into();
    s["taken_at"] = t.into();
    s["errors"] = json!([format!("GET /repos/example-org/{REPO}/actions: 502")]);
    s["automation"]["dispatcher"] = json!([w]);
    let mut r = serde_json::to_value(warte::hub::model::Runner::default()).unwrap();
    r["id"] = 1.into();
    r["local_busy"] = true.into();
    r["job"] = w.into();
    r["job_started"] = (t - 60).into();
    r["ctx"] = json!({"repo": format!("example-org/{REPO}"), "workflow": w, "run_id": 7,
        "run_number": 1, "run_attempt": 1, "event": "push", "branch": w, "base": w, "sha": w,
        "actor": w, "pr": 3, "pr_title": w});
    let mut idle = serde_json::to_value(warte::hub::model::Runner::default()).unwrap();
    idle["id"] = 2.into();
    idle["last_result"] = w.into();
    s["runners"] = json!([r, idle]);
    s["queue"] = json!({"scanned_at": t, "repos_scanned": 2, "runs_queued": 2, "jobs_queued": 3,
        "pools": {"p": {"jobs_queued": 3, "oldest_s": 90, "median_s": 60}},
        "top_runs": [{"repo": REPO, "workflow": w, "event": "push", "jobs_queued": 2, "oldest_s": 90}],
        "truncated": false,
        "hosted": [{"repo": REPO, "workflow": w, "job": w, "status": "in_progress", "runner": w,
            "labels": "ubuntu-latest", "since": t - 90, "run_id": 7, "event": "push", "branch": w, "pr": null}],
        "hosted_total": 1, "hosted_running": 1,
        "hosted_groups": [{"repo": REPO, "labels": "ubuntu-latest", "running": 1, "queued": 0, "since": t - 90}],
        "queued": [
            {"repo": REPO, "run_id": 7, "workflow": w, "event": "pull_request", "branch": w, "pr": 3,
             "pool": "p", "jobs": 2, "since": t - 90},
            {"repo": "open-app", "run_id": 8, "workflow": "CI", "event": "push", "branch": "main",
             "pr": null, "pool": "p", "jobs": 1, "since": t - 60}],
        "queued_complete": true});
    s
}

/// A machine whose sessions, processes, units and timers all carry the name.
fn machine() -> Value {
    let (t, w) = (now(), "hushed-app");
    let top = json!([{"name": w, "cpu_pct": 90.0, "mem_mb": 900.0, "count": 1}]);
    let report = json!({"probe_version": "1.6.87", "host": "ci-test", "taken_at": t, "uptime_s": 9,
        "os": {"name": "Linux (Debian GNU/Linux 13)", "kernel": "6.12", "arch": "x86_64"},
        "cpu": {"ncpu": 8, "load": [0.0, 0.0, 0.0]},
        "memory": {"total_mb": 9, "avail_mb": 8, "swap_total_mb": 0, "swap_used_mb": 0},
        "disks": [], "tools": [],
        "sessions": [{"agent": "claude", "pid": 1, "started_at": t - 600, "dir": w}],
        "health": {"top_cpu": top, "top_mem": top, "failed_units": [format!("{w}.service")],
            "restarting": [{"unit": format!("{w}@.service"), "restarts": 9, "delta": 5, "state": "auto-restart", "instances": [w]}]},
        "inventory": {"plugins": [{"name": w, "marketplace": w, "version": "1"}],
            "shadowing": {"at": t, "shims_on_path": true, "tools": [{"tool": w, "path": "~/x", "version": w}]},
            "scheduled": [{"name": w, "via": "launchd", "last_exit": 1, "failed": true}]}});
    json!({"ci-test": {"report": report, "received_at": t, "via": "probe"}})
}

/// Two weeks of jobs: this week half of the planted repository's failed, with
/// an error it shares with a public one.
fn ledger(dir: &std::path::Path) {
    let mut days: std::collections::BTreeMap<String, String> = Default::default();
    let mut id = 0;
    for (repo, age, n, bad) in [
        (REPO, 3600, 30, 15),
        (REPO, 9 * 86_400, 30, 1),
        ("open-app", 3600, 5, 5),
    ] {
        for i in 0..n {
            id += 1;
            let c = now() - age - i;
            let day = chrono::DateTime::from_timestamp(c, 0).unwrap();
            let day = day.format("%Y-%m-%d").to_string();
            let failed = i < bad;
            let mut r = json!({"d": day, "id": id, "run": id, "att": 1, "repo": repo,
                "wf": format!("{repo}-wf"), "job": format!("{repo}-job"), "pool": "p", "runner": "ci-test-1",
                "ev": "push", "c": c, "s": c + 30, "e": c + 90, "br": format!("{repo}-br"),
                "r": if failed { "failure" } else { "success" }});
            if failed {
                r["sig"] = "resolver:mirror.example".into();
            }
            *days.entry(day).or_default() += &format!("{r}\n");
        }
    }
    // a job that failed and passed in the next attempt, and one that failed
    // for want of a runner: the flaky jobs and the infra re-runs
    for (run, sig) in [
        (9001, None),
        (9002, None),
        (9003, None),
        (9004, Some("not-acquired")),
    ] {
        for (att, r) in [(1, "failure"), (2, "success")] {
            id += 1;
            let c = now() - 7200 + i64::from(att) * 100;
            let day = chrono::DateTime::from_timestamp(c, 0).unwrap();
            let day = day.format("%Y-%m-%d").to_string();
            let mut rec = json!({"d": day, "id": id, "run": run, "att": att, "repo": REPO,
                "wf": "hushed-wf", "job": "hushed-job", "pool": "p", "runner": "ci-test-1",
                "ev": "push", "c": c, "s": c + 30, "e": c + 90, "br": "hushed-br", "r": r});
            if let (Some(s), 1) = (sig, att) {
                rec["sig"] = s.into();
            }
            *days.entry(day).or_default() += &format!("{rec}\n");
        }
    }
    std::fs::create_dir_all(dir.join("ledger")).unwrap();
    for (day, text) in days {
        std::fs::write(dir.join(format!("ledger/{day}.jsonl")), text).unwrap();
    }
}

fn compliance() -> Value {
    let iso = |t: i64| {
        let t = chrono::DateTime::from_timestamp(t, 0).unwrap();
        t.format("%Y-%m-%dT%H:%M:%SZ").to_string()
    };
    let t = now();
    json!({
        "schema": "temper-report.v1", "generated_at": iso(t - 60),
        "temper": {"version": "2.4.0", "commit": "a".repeat(40), "config_sha256": "b".repeat(64)},
        "org": "example-org",
        "source": {"trigger": "webhook", "last_sweep_at": iso(t - 90),
            "api": {"calls_last_hour": 1, "remaining": 9, "limit": 10, "reset_at": iso(t + 600)}},
        "summary": {"repos": 1, "compliant": 0, "noncompliant": 1, "unknown": 0},
        "repos": [{"name": REPO, "checked_at": iso(t - 90), "default_branch": "hushed-br", "checks":
            [{"id": "protection.signed_commits", "ok": false, "severity": "high", "code": "missing"}]}],
        "org_checks": [],
        "reviews": {"window_days": 7, "posted": 0, "suppressed_no_findings": 0, "findings": 0,
            "dropped_unquoted": 0, "rivet_oracle_runs": 0, "errors": 0},
        "tasks": {"pending": 0, "in_progress": 0, "failed": 0, "oldest_pending_age_s": 0, "stale_in_progress": 0}
    })
}

/// warte with the planted repository in every source. Without a login it is
/// bound to loopback, so its reader is the owner and sees all of it.
async fn tower(login: bool) -> Tower {
    tower_at(login, "127.0.0.1:0").await
}

/// The same with another `bind` in its config; it listens on loopback anyway.
async fn tower_at(login: bool, bind: &str) -> Tower {
    let dir = tempfile::tempdir().unwrap();
    let at = |p: &str| dir.path().join(p);
    let hub = at("hub");
    ledger(&hub);
    let state = json!({"latest": snapshot(), "received_at": now(), "history": []});
    std::fs::write(hub.join("hub-state.json"), state.to_string()).unwrap();
    std::fs::write(hub.join("machines.json"), machine().to_string()).unwrap();
    let list = json!({"org": "example-org", "repos": ["open-app"], "at": now()});
    std::fs::write(at("public-repos.json"), list.to_string()).unwrap();
    std::fs::create_dir_all(at("jobs/ci-test")).unwrap();
    std::fs::write(at("jobs/ci-test/hushed-backup.json"), "{}").unwrap();
    let auth = login.then(|| warte::login::AuthConfig {
        issuer: "http://127.0.0.1:9".into(),
        client_id: "c".into(),
        project_id: Some("p".into()),
        base_url: "https://tower.example/warte".into(),
        roles: Default::default(),
        session_hours: 12,
        ca_bundle: None,
        owner_only: false,
    });
    let config = warte::config::Config {
        bind: bind.into(),
        names: Some(warte::names::NamesConfig {
            org: "example-org".into(),
            api_url: "http://127.0.0.1:9".into(),
        }),
        hub: Some(
            serde_json::from_value(json!({"udp": "127.0.0.1:0", "allow": ["127.0.0.1"],
                "data_dir": hub.to_str().unwrap(), "org": "example-org", "probe_self": false}))
            .unwrap(),
        ),
        admission: serde_json::from_value(json!({"trace_blocking": [REPO]})).unwrap(),
        temper: Some(toml::from_str("host = \"example-vps\"").unwrap()),
        jobs: Some(warte::config::JobsConfig {
            dir: at("jobs"),
            expected: None,
            hosts: Default::default(),
        }),
        repo_dependencies: vec![serde_json::from_value(
            json!({"repo": REPO, "depends_on": ["open-app"]}),
        )
        .unwrap()],
        db_path: at("state.db"),
        ca_cert_path: at("ca.pem"),
        ca_key_path: at("ca-key.pem"),
        auth,
        ..Default::default()
    };
    let db = warte::db::Database::connect(&config.db_path).await.unwrap();
    let mut state = warte::server::build_state(config, db.clone()).unwrap();
    // set here, so that no scan of an account starts
    state.config.lanes = Some(warte::lanes::LanesConfig {
        shadow_lanes: 0,
        ..Default::default()
    });
    let report = warte::temper::Stored {
        received_at: now(),
        at: now(),
        host: "example-vps".into(),
        report: serde_json::from_value(compliance()).unwrap(),
    };
    assert!(state.temper.as_ref().unwrap().record(report).unwrap());
    let entry: warte::routing::Entry = serde_json::from_value(json!({"repo": REPO,
        "workflow": "hushed-wf", "kind": "main", "run": 7, "since": now() - 90_000,
        "escalated_at": now() - 60}))
    .unwrap();
    let mut routed = warte::routing::State::default();
    routed.entries.insert(entry.key(), entry);
    state.routing = Some(std::sync::Arc::new(std::sync::Mutex::new(routed)));
    let ejected = warte::requeue::Ejection {
        repo: REPO.into(),
        pr: 3,
        run: 7,
        att: 1,
        at: now() - 60,
        pool: "p".into(),
        passed: false,
        only_not_acquired: true,
    };
    let board = &state.hub.as_ref().unwrap().requeue;
    board.set_head(7, "0123456789abcdef0123456789abcdef01234567");
    board.update(&[ejected], now());
    let token = |who: &str| state.tokens.issue_token(who, vec!["agents:read".into()]);
    let (own, other) = (token(REPO).unwrap(), token("open-app").unwrap());
    let any = vec!["agents:read".to_string(), "agents:any".into()];
    let any = state.tokens.issue_token("owner-view", any).unwrap();
    state.trace.record(REPO, None, true, now());
    state.trace.record("open-app", None, false, now());
    let config = state.config.clone();
    // the lists show tokens warte has seen
    state.tokens.verify_token(&own).unwrap();
    let wrong = {
        let mut p: Vec<String> = own.split('.').map(String::from).collect();
        // another signature: the first character, all of whose bits count
        let first = if p[2].starts_with('A') { "B" } else { "A" };
        p[2].replace_range(..1, first);
        p.join(".")
    };
    sqlx::query("INSERT INTO agents (id, name, repo, identity_type, public_key, instance_id) VALUES ('hushed-id', ?, ?, 'notice', '', 'i')")
        .bind(REPO)
        .bind(format!("example-org/{REPO}"))
        .execute(db.pool())
        .await
        .unwrap();
    sqlx::query("INSERT INTO agents (id, name, repo, identity_type, public_key, instance_id) VALUES ('open-id', 'open-app', 'example-org/open-app', 'notice', '', 'i')")
        .execute(db.pool())
        .await
        .unwrap();
    // an accepted finding holds the planted repository's releases
    sqlx::query("INSERT INTO lane_findings (lane_id, repo, severity, class, summary, repro, confidential, status, created_at) VALUES (1, ?, 'high', 'c', 'hushed-text', 'hushed-text', 0, 'accepted', 1)")
        .bind(format!("example-org/{REPO}"))
        .execute(db.pool())
        .await
        .unwrap();
    for kind in ["schedule", "friction", "hardware-claim"] {
        sqlx::query("INSERT INTO agent_data (id, agent_id, data_type, content, instance_id) VALUES (?, 'hushed-id', ?, 'hushed-text', 'i')")
            .bind(kind)
            .bind(kind)
            .execute(db.pool())
            .await
            .unwrap();
    }
    let app = warte::server::build_router(state);
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", l.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    Tower {
        _dir: dir,
        base,
        own,
        other,
        wrong,
        any,
        config,
    }
}

impl Tower {
    /// A token of the agent `who` holding only `right`.
    fn token(&self, who: &str, right: &str) -> String {
        let seed = warte::auth::load_or_create_seed(&self._dir.path().join("token-seed")).unwrap();
        warte::auth::TokenManager::from_seed(&seed, 24)
            .issue_token(who, vec![right.into()])
            .unwrap()
    }
}

async fn get(t: &Tower, path: &str, bearer: Option<&str>) -> (u16, String) {
    let mut r = warte::tls::http()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap()
        .get(format!("{}{path}", t.base));
    if let Some(b) = bearer {
        r = r.bearer_auth(b);
    }
    let r = r.send().await.unwrap();
    (r.status().as_u16(), r.text().await.unwrap())
}

/// The addresses to open: every public route, with what it needs to answer.
fn addresses() -> Vec<String> {
    let mut v = vec![];
    for (p, _) in PUBLIC.iter().filter(|(p, _)| !p.starts_with("/auth/")) {
        v.push(p.replace("{host}", "ci-test"));
    }
    v.push("/api/dashboard/ci-history-partial?range=7d".into());
    v.push("/api/dashboard/machine-history-partial?host=ci-test".into());
    v.push("/api/dashboard/machines-partial?open=ci-test".into());
    v.push("/api/queue?repo=open-app".into());
    v.push("/api/pressure?host=ci-test".into());
    v
}

/// The first places of `text` that hold the planted word.
fn found(text: &str) -> Vec<String> {
    text.match_indices(WORD)
        .take(4)
        .map(|(i, _)| {
            let from = text[..i].char_indices().rev().nth(50).map_or(0, |(j, _)| j);
            text[from..].chars().take(90).collect()
        })
        .collect()
}

// rivet: verifies REQ-NAMES-001
#[tokio::test]
async fn no_address_open_to_everyone_shows_a_name_off_the_list() {
    let (open, all) = (tower(true).await, tower(false).await);
    let (mut leaks, mut planted) = (vec![], vec![]);
    for path in addresses() {
        if !found(&get(&all, &path, None).await.1).is_empty() {
            planted.push(path.clone());
        }
        for (who, bearer) in [
            ("nobody", None),
            ("another agent", Some(&open.other)),
            ("a wrong token", Some(&open.wrong)),
        ] {
            let (_, text) = get(&open, &path, bearer.map(String::as_str)).await;
            let f = found(&text);
            if !f.is_empty() {
                leaks.push(format!("{path} to {who}: {f:?}"));
            }
        }
    }
    // the owner sees it on each of these, so the planting reaches them
    println!("planted on {}: {planted:?}", planted.len());
    assert!(leaks.is_empty(), "{leaks:#?}");
    for p in [
        "/api/status.md",
        "/api/report",
        "/api/report.md",
        "/api/expiry",
        "/api/ci-health",
        "/api/incidents",
        "/api/jobs",
        "/api/machines",
        "/api/dashboard/machines-partial",
        "/api/dashboard/machine-history-partial?host=ci-test",
        "/api/compliance",
        "/api/dashboard/overview-partial",
        "/api/dashboard/jobs-partial",
        "/api/dashboard/compliance-partial",
        "/api/dashboard/nav-state",
        "/api/dashboard/queue-partial",
        "/api/dashboard/ci-history-partial",
        "/api/dashboard/critical-path-partial",
        "/api/dashboard/resources-partial",
        "/api/dashboard/outages-partial",
        "/api/dashboard/schedule-partial",
    ] {
        assert!(planted.iter().any(|x| x == p), "nothing planted on {p}");
    }
}

/// The routes that answer about one repository, `REPO` standing for its name.
const QUESTIONS: &[&str] = &[
    "/api/eta?repo=REPO&pr=3",
    "/api/eta?repo=REPO&branch=main",
    "/api/status.md?repo=REPO&pr=3",
    "/api/queue?repo=REPO",
    "/api/requeue?repo=REPO",
    "/api/watch?repo=REPO&pr=3&timeout=0",
    "/api/admission?repo=REPO&kind=feature",
    "/api/admission?repo=REPO&kind=fix&trace=missing",
    "/api/admission?repo=REPO&kind=release",
    "/api/admission?repo=REPO&kind=docs",
    "/api/runner-usage?repo=REPO&from=2026-12-01&until=2026-12-02",
];

// rivet: verifies REQ-NAMES-001
#[tokio::test]
async fn a_question_about_a_private_name_reads_like_one_about_an_unknown_name() {
    let t = tower(true).await;
    for q in QUESTIONS {
        for bearer in [None, Some(t.other.as_str()), Some(t.wrong.as_str())] {
            let ask = |repo: &'static str| {
                let path = q.replace("REPO", repo);
                let t = &t;
                async move {
                    let (code, text) = get(t, &path, bearer).await;
                    (code, text.replace(repo, "X"))
                }
            };
            // ages count seconds: ask again when one passed in between
            let mut pair = (ask(REPO).await, ask("no-such-app").await);
            for _ in 0..3 {
                if pair.0 != pair.1 {
                    pair = (ask(REPO).await, ask("no-such-app").await);
                }
            }
            assert_eq!(pair.0, pair.1, "{q}");
            let code = if q.contains("runner-usage") { 404 } else { 200 };
            assert_eq!(pair.0 .0, code, "{q}: {}", pair.0 .1);
            // no number about a name nobody may see
            assert!(!pair.0 .1.contains("0 run(s)"), "{q}: {}", pair.0 .1);
        }
    }
    // the repository's own agent gets the full answer, and only about it
    let usage = "/api/runner-usage?repo=hushed-app&from=2026-12-01&until=2026-12-02";
    assert_eq!(get(&t, usage, Some(&t.own)).await.0, 200);
    let (_, text) = get(&t, "/api/eta?repo=hushed-app&pr=3", Some(&t.own)).await;
    assert!(text.contains(r#""status":"running+queued""#), "{text}");
    let (_, text) = get(&t, "/api/requeue?repo=hushed-app", Some(&t.own)).await;
    assert!(text.contains(r#""pr":3"#), "{text}");
    let (_, text) = get(
        &t,
        "/api/admission?repo=hushed-app&kind=release",
        Some(&t.own),
    )
    .await;
    let v: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(v["verdict"], "hold", "{text}");
    assert!(!text.contains(warte::admission::release_unknown().reason.as_str()));
    let trace = "/api/admission?repo=hushed-app&kind=fix&trace=missing";
    let (_, text) = get(&t, trace, Some(&t.own)).await;
    assert!(text.contains("trace missing"), "{text}");
}

// rivet: verifies REQ-NAMES-001
#[tokio::test]
async fn a_public_list_of_another_organisation_stops_the_start() {
    let d = tempfile::tempdir().unwrap();
    let at = |p: &str| d.path().join(p);
    for (org, starts) in [("other-org", false), ("Example-Org", true)] {
        let config = warte::config::Config {
            names: Some(warte::names::NamesConfig {
                org: org.into(),
                api_url: "http://127.0.0.1:9".into(),
            }),
            hub: Some(
                serde_json::from_value(json!({"udp": "127.0.0.1:0", "allow": ["127.0.0.1"],
                    "data_dir": at("hub").to_str().unwrap(), "org": "example-org", "probe_self": false}))
                .unwrap(),
            ),
            db_path: at("state.db"),
            ca_cert_path: at("ca.pem"),
            ca_key_path: at("ca-key.pem"),
            ..Default::default()
        };
        let db = warte::db::Database::connect(&config.db_path).await.unwrap();
        let r = warte::server::build_state(config, db);
        assert_eq!(r.is_ok(), starts, "{org}");
    }
}

/// Addresses the planted sources do not reach even for the owner, and why. A
/// new address is planted, closed as a whole ([`NAMES_ALL`]) or added here.
const NOT_PLANTED: &[&str] = &[
    // page shells and scripts, no data
    "/",
    "/dashboard.css",
    "/htmx.min.js",
    "/idle.js",
    "/airport.js",
    "/display",
    "/api/openapi.json",
    "/api/dashboard/airport-partial",
    // answers about one repository: see QUESTIONS
    "/api/admission",
    "/api/eta",
    "/api/queue?repo=open-app",
    "/api/requeue",
    "/api/watch",
    "/api/runner-usage",
    // machines, duties and settings, no repository's name
    "/api/me",
    "/api/health",
    "/api/pressure",
    "/api/pressure?host=ci-test",
    "/api/forecast",
    "/api/operator",
    "/api/attention",
    "/api/history/fleet",
    "/api/history/machines",
    "/api/history/machines/ci-test/metrics",
    "/api/history/machines/ci-test/series",
    "/api/dashboard/machine-history-partial",
    "/api/dashboard/attention-partial",
    // the whole queue and the overview: counts only
    "/api/queue",
    "/api/dashboard/overview",
    // not configured here, so this test says nothing about them: the fleet
    // model, canaries and feeds the operator writes, the published North Star
    "/api/fleet",
    "/api/canaries",
    "/api/news/sources",
    "/api/north-star",
    "/api/dashboard/north-star-partial",
    // closed on every warte without a login, or not configured here
    "/api/glance",
    "/glance",
    "/api/reviews",
    "/api/outside",
    "/api/dashboard/owner-actions-partial",
    "/api/dashboard/decisions-partial",
    "/api/dashboard/day-note-partial",
    "/api/dashboard/seams-partial",
    "/api/dashboard/reviews-partial",
    "/api/dashboard/outside-partial",
    "/api/dashboard/way-partial",
    "/api/dashboard/releases-partial",
    "/api/way/files/abc",
    "/api/dashboard/security-partial",
    "/api/dashboard/architecture-partial",
    "/workflow-changes",
    "/workflow-changes/enrol",
    // only with a token of its own right (REQ-API-007)
    "/api/agents/hushed-id/data",
    "/api/access/list/hushed-app",
    "/api/admission/trace",
    "/api/architecture",
    "/api/alerts/triage/pending",
    "/api/lanes/pending",
];

/// Every read route there is, filled in; tests/auth.rs fails when a route is
/// in none of the lists.
fn every_address() -> Vec<String> {
    let mut v = addresses();
    for p in SIGNED_IN
        .iter()
        .chain(SIGNED_IN_OR_RIGHT.iter().map(|(p, _)| p))
    {
        let p = p.replace("{id}", "hushed-id").replace("{agent_id}", REPO);
        v.push(p.replace("{sha256}", "abc"));
    }
    v
}

// rivet: verifies REQ-NAMES-002
#[tokio::test]
async fn without_a_login_no_route_of_a_warte_in_a_network_shows_a_name_off_the_list() {
    let (net, here) = (
        tower_at(false, "192.0.2.1:7070").await,
        tower_at(false, "127.0.0.1:7070").await,
    );
    let (mut leaks, mut planted) = (vec![], vec![]);
    for path in every_address() {
        if !found(&get(&here, &path, None).await.1).is_empty() {
            planted.push(path.clone());
        }
        for (who, bearer) in [
            ("nobody", None),
            ("another agent", Some(&net.other)),
            ("a wrong token", Some(&net.wrong)),
        ] {
            let (_, text) = get(&net, &path, bearer.map(String::as_str)).await;
            let f = found(&text);
            if !f.is_empty() {
                leaks.push(format!("{path} to {who}: {f:?}"));
            }
        }
    }
    assert!(leaks.is_empty(), "{leaks:#?}");
    // each address is planted, closed as a whole, or listed as holding no name
    let bare: std::collections::BTreeSet<String> = every_address()
        .into_iter()
        .filter(|p| !planted.contains(p) && !NAMES_ALL.contains(&p.as_str()))
        .collect();
    let want = NOT_PLANTED.iter().map(|p| p.to_string()).collect();
    assert_eq!(bare, want, "planted: {planted:#?}");
    // a job's token with the route's right still does its work there
    for (path, right) in SIGNED_IN_OR_RIGHT {
        if NAMES_ALL.contains(path) {
            let job = net.token("some-job", right);
            assert_ne!(get(&net, path, Some(&job)).await.0, 401, "{path}");
        }
    }
    // a list with nothing left to show does not say that nothing happened
    let (_, text) = get(&net, "/api/dashboard/flaky-partial", None).await;
    assert!(text.contains("Rows left out: 2."), "{text}");
    assert!(!text.contains("No job flipped"), "{text}");
    let (_, text) = get(&net, "/api/dashboard/agents-partial", None).await;
    assert!(text.contains("Rows left out: 1."), "{text}");
    let (_, text) = get(&here, "/api/dashboard/agents-partial", None).await;
    assert!(!text.contains("ows left out"), "{text}");
    let flaky: Value = serde_json::from_str(&get(&here, "/api/ci-flaky", None).await.1).unwrap();
    assert!(flaky["infra_reruns"][REPO].is_u64(), "{flaky}");
    // these cannot be sorted by name: closed in a network, open on loopback
    for p in NAMES_ALL {
        let (code, text) = get(&net, p, Some(&net.own)).await;
        if p.starts_with("/api/dashboard/") {
            assert!(text.contains("Needs a login"), "{p}: {text}");
        } else {
            assert_eq!(code, 401, "{p}");
        }
        let (code, text) = get(&here, p, None).await;
        assert!(code != 401 && !text.contains("Needs a login"), "{p}");
    }
}

/// The names in the agent list, and how many rows it says it leaves out.
async fn listed(t: &Tower, bearer: Option<&str>) -> (Vec<String>, Option<String>) {
    let r = ask(t, "/api/agents", bearer).await;
    let left = header(&r, "x-warte-omitted");
    let v: Vec<Value> = r.json().await.unwrap();
    let mut names: Vec<String> = v
        .iter()
        .map(|a| a["name"].as_str().unwrap().into())
        .collect();
    names.sort();
    (names, left)
}

async fn ask(t: &Tower, path: &str, bearer: Option<&str>) -> reqwest::Response {
    let mut r = warte::tls::client().get(format!("{}{path}", t.base));
    if let Some(b) = bearer {
        r = r.bearer_auth(b);
    }
    r.send().await.unwrap()
}

fn header(r: &reqwest::Response, name: &str) -> Option<String> {
    r.headers()
        .get(name)
        .map(|v| v.to_str().unwrap().to_string())
}

// rivet: verifies REQ-NAMES-002
#[tokio::test]
async fn an_agent_lists_itself_and_the_public_ones_and_a_short_list_says_so() {
    let t = tower(true).await;
    let one = Some("1".to_string());
    // whole for the hidden repository's own agent and for agents:any
    let both = vec![REPO.to_string(), "open-app".into()];
    assert_eq!(listed(&t, Some(&t.own)).await, (both.clone(), None));
    assert_eq!(listed(&t, Some(&t.any)).await, (both, None));
    let (names, left) = listed(&t, Some(&t.other)).await;
    assert_eq!((names, left), (vec!["open-app".into()], one.clone()));

    // its own row also when it works on a private repository of another name
    let db = warte::db::Database::connect(&t.config.db_path)
        .await
        .unwrap();
    sqlx::query("INSERT INTO agents (id, name, repo, identity_type, public_key, instance_id) VALUES ('helper-id', 'helper', ?, 'notice', '', 'j')")
        .bind(REPO)
        .execute(db.pool())
        .await
        .unwrap();
    let seed = warte::auth::load_or_create_seed(&t.config.token_seed_file()).unwrap();
    let helper = warte::auth::TokenManager::from_seed(&seed, 24)
        .issue_token("helper", vec!["agents:read".into()])
        .unwrap();
    let seen = vec!["helper".to_string(), "open-app".into()];
    assert_eq!(listed(&t, Some(&helper)).await, (seen, one.clone()));
    let (names, left) = listed(&t, Some(&t.other)).await;
    assert_eq!((names, left), (vec!["open-app".into()], Some("2".into())));

    let trace = |b: &str| {
        let (t, b) = (&t, b.to_string());
        async move {
            let r = ask(t, "/api/admission/trace", Some(&b)).await;
            let left = header(&r, "x-warte-omitted");
            let v: Value = r.json().await.unwrap();
            let repos = v["repos"].as_object().unwrap();
            (
                repos.contains_key(REPO),
                repos.contains_key("open-app"),
                left,
            )
        }
    };
    assert_eq!(trace(&t.own).await, (true, true, None));
    assert_eq!(trace(&t.any).await, (true, true, None));
    assert_eq!(trace(&t.other).await, (false, true, one));
}

// rivet: verifies REQ-NAMES-002
#[tokio::test]
async fn asking_admission_for_a_name_does_not_tell_whether_warte_knows_it() {
    let t = tower(true).await;
    let left = || async {
        let r = ask(&t, "/api/admission/trace", Some(&t.other)).await;
        header(&r, "x-warte-omitted")
    };
    let before = left().await;
    assert_eq!(before.as_deref(), Some("1"));
    for repo in [REPO, "no-such-app"] {
        let path = format!("/api/admission?repo={repo}&kind=fix&trace=ok");
        assert_eq!(get(&t, &path, Some(&t.other)).await.0, 200);
        assert_eq!(left().await, before, "{repo}");
    }
    // counted for a repository its own agent asks about, and for a public one
    let asked = |repo: &'static str, by: &str| {
        let (t, by) = (&t, by.to_string());
        async move {
            let path = format!("/api/admission?repo={repo}&kind=fix&trace=ok");
            assert_eq!(get(t, &path, Some(&by)).await.0, 200);
            let v = get(t, "/api/admission/trace", Some(&t.any)).await.1;
            let v: Value = serde_json::from_str(&v).unwrap();
            v["repos"][repo]["traced"].as_u64().unwrap()
        }
    };
    assert_eq!(asked(REPO, &t.own).await, 1);
    assert_eq!(asked("open-app", &t.own).await, 2);
}

// rivet: verifies REQ-NAMES-003
#[tokio::test]
async fn a_head_request_gives_the_length_of_the_get() {
    let t = tower(true).await;
    // an answer that does not change between two requests
    let url = format!("{}/api/requeue?repo=no-such-app", t.base);
    let c = warte::tls::client();
    let head = c.head(&url).send().await.unwrap();
    let get = c.get(&url).send().await.unwrap();
    assert_eq!(
        header(&head, "x-warte-caller").as_deref(),
        Some("anonymous")
    );
    let len = header(&head, "content-length");
    assert_eq!(len, header(&get, "content-length"));
    assert_eq!(len.unwrap(), get.text().await.unwrap().len().to_string());
}

/// Tokens of the planted agent that are not valid any more.
fn spent(t: &Tower) -> [(&'static str, String); 3] {
    let seed = t._dir.path().join("token-seed");
    let seed = warte::auth::load_or_create_seed(&seed).unwrap();
    let old = warte::auth::TokenManager::from_seed(&seed, -1);
    let gone = warte::auth::TokenManager::from_seed(&seed, 24)
        .issue_token("withdrawn-app", vec![])
        .unwrap();
    warte::auth::withdraw::list(&t.config, "withdrawn-app", "example-user", now()).unwrap();
    [
        ("expired", old.issue_token(REPO, vec![]).unwrap()),
        ("withdrawn", gone),
        ("wrong", t.wrong.clone()),
    ]
}

// rivet: verifies REQ-NAMES-003
#[tokio::test]
async fn every_answer_to_an_agent_says_as_whom_it_was_seen_and_never_why() {
    let t = tower(true).await;
    let spent = spent(&t);
    for q in QUESTIONS {
        let path = q.replace("REPO", "open-app");
        let mut plain = None;
        let cases = [("no token", None, "anonymous")]
            .into_iter()
            .chain(
                spent
                    .iter()
                    .map(|(n, b)| (*n, Some(b.as_str()), "anonymous")),
            )
            .chain([
                ("own", Some(t.own.as_str()), REPO),
                ("another", Some(t.other.as_str()), "open-app"),
            ]);
        for (what, bearer, want) in cases {
            let r = ask(&t, &path, bearer).await;
            assert_eq!(
                header(&r, "x-warte-caller").as_deref(),
                Some(want),
                "{path}: {what}"
            );
            let code = r.status().as_u16();
            assert_eq!(code, 200, "{path}: {what}");
            let json = header(&r, "content-type")
                .unwrap()
                .starts_with("application/json");
            assert_eq!(json, !path.starts_with("/api/status.md"), "{path}");
            if !json {
                continue;
            }
            let v: Value = r.json().await.unwrap();
            assert_eq!(v["caller"], want, "{path}: {what}: {v}");
            // a spent token reads exactly like none: no field tells them apart
            if want == "anonymous" {
                let mut keys: Vec<String> = v.as_object().unwrap().keys().cloned().collect();
                keys.sort();
                assert_eq!(plain.get_or_insert_with(|| keys.clone()), &keys, "{path}");
            }
        }
    }
    // a page of another address says nothing about callers
    let r = ask(&t, "/api/health", Some(&t.own)).await;
    assert_eq!(header(&r, "x-warte-caller"), None);
}

// rivet: verifies REQ-NAMES-003
#[tokio::test]
async fn warte_admit_and_warte_watch_say_when_their_token_was_not_accepted() {
    let t = tower(true).await;
    let spent = spent(&t);
    let run = |args: Vec<&'static str>, token: Option<String>| {
        let (base, dir) = (t.base.clone(), t._dir.path().to_path_buf());
        async move {
            tokio::task::spawn_blocking(move || {
                let mut c = std::process::Command::new(env!("CARGO_BIN_EXE_warte"));
                c.args(args).args(["--url", &base]).current_dir(dir);
                for k in [
                    "WARTE_TOKEN",
                    "WARTE_TOKEN_FILE",
                    "PULSEENGINE_WARTE_TOKEN",
                    "PULSEENGINE_WARTE_TOKEN_FILE",
                    "WARTE_CONFIG",
                ] {
                    c.env_remove(k);
                }
                if let Some(t) = &token {
                    c.env("WARTE_TOKEN", t);
                }
                let o = c.output().unwrap();
                let err = String::from_utf8(o.stderr).unwrap();
                if let Some(t) = &token {
                    assert!(!err.contains(&t[..20]), "the token is printed");
                }
                (o.status.code(), err)
            })
            .await
            .unwrap()
        }
    };
    let said = "your token wasn't accepted";
    for args in [
        vec!["admit", "--repo", "open-app", "--kind", "security"],
        vec![
            "watch",
            "--ci",
            "--repo",
            "open-app",
            "--pr",
            "3",
            "--timeout",
            "0",
        ],
    ] {
        let (code, err) = run(args.clone(), None).await;
        assert!(!err.contains(said), "{args:?} sent none: {err}");
        for (what, token) in &spent {
            let (c, err) = run(args.clone(), Some(token.clone())).await;
            assert_eq!(err.matches(said).count(), 1, "{args:?} {what}: {err}");
            assert_eq!(c, code, "{args:?} {what}: the exit code stays");
        }
        for good in [&t.other, &t.own] {
            let (c, err) = run(args.clone(), Some(good.clone())).await;
            assert!(!err.contains(said) && c == code, "{args:?}: {err}");
        }
    }
}
