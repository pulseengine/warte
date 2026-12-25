//! REQ-API-003: an operator mints agent tokens from a stored seed; the write
//! routes accept them, across restarts, and refuse everything else.

use warte::auth::{load_or_create_seed, mint_agent_token, TokenManager};

struct Server {
    dir: tempfile::TempDir,
    base: String,
}

fn config_in(dir: &std::path::Path) -> warte::Config {
    warte::Config {
        db_path: dir.join("state.db"),
        ca_cert_path: dir.join("ca.pem"),
        ca_key_path: dir.join("ca-key.pem"),
        ..Default::default()
    }
}

async fn start(dir: tempfile::TempDir) -> Server {
    let config = config_in(dir.path());
    let db = warte::db::Database::connect(&config.db_path).await.unwrap();
    // The agents the tests write as. Data and grants point at an agents row
    // (foreign key), and register mints its own ids, so seed rows with known ids.
    for id in ["a1", "b2"] {
        sqlx::query(
            "INSERT OR IGNORE INTO agents (id, name, identity_type, public_key, access_rights, \
             health_status, instance_id, created_at, updated_at) \
             VALUES (?, ?, 'token', x'6b', '[]', 'unknown', 'test', 'now', 'now')",
        )
        .bind(id)
        .bind(id)
        .execute(db.pool())
        .await
        .unwrap();
    }
    let state = warte::server::build_state(config, db).unwrap();
    let app = warte::server::build_router(state);
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", l.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    Server { dir, base }
}

/// Status of the three write routes an agent uses, with an optional bearer.
/// Register names `a1`; heartbeat and data go to `a1`, the id `mint` puts in
/// the token (REQ-API-004: a token writes only as its own agent).
async fn writes(s: &Server, bearer: Option<&str>) -> [u16; 3] {
    let c = warte::tls::client();
    let with = |req: reqwest::RequestBuilder| match bearer {
        Some(t) => req.bearer_auth(t),
        None => req,
    };
    let r = with(
        c.post(format!("{}/api/agents/register", s.base))
            .json(&serde_json::json!({"name":"a1","identity_type":"token","public_key":"k"})),
    )
    .send()
    .await
    .unwrap();
    let reg = r.status().as_u16();
    let id = "a1";
    let hb = with(c.post(format!("{}/api/agents/{id}/heartbeat", s.base)))
        .send()
        .await
        .unwrap()
        .status()
        .as_u16();
    let data = with(
        c.post(format!("{}/api/agents/{id}/data", s.base))
            .json(&serde_json::json!({"data_type":"notice","content":"x"})),
    )
    .send()
    .await
    .unwrap()
    .status()
    .as_u16();
    [reg, hb, data]
}

fn mint(s: &Server, hours: i64) -> String {
    mint_agent_token(&config_in(s.dir.path()), "a1", hours).unwrap()
}

#[tokio::test]
async fn minted_token_is_accepted_by_the_write_routes() {
    let s = start(tempfile::tempdir().unwrap()).await;
    let t = mint(&s, 24);
    let got = writes(&s, Some(&t)).await;
    assert!(
        got.iter().all(|c| *c < 300),
        "write routes answered {got:?}"
    );
}

#[tokio::test]
async fn no_token_is_401() {
    let s = start(tempfile::tempdir().unwrap()).await;
    assert_eq!(writes(&s, None).await, [401, 401, 401]);
}

#[tokio::test]
async fn tampered_token_is_401() {
    let s = start(tempfile::tempdir().unwrap()).await;
    let t = mint(&s, 24);
    let mut p: Vec<String> = t.split('.').map(String::from).collect();
    // Flip the first character of the signature.
    let flipped = if p[2].starts_with('A') { 'B' } else { 'A' };
    p[2].replace_range(0..1, &flipped.to_string());
    assert_eq!(writes(&s, Some(&p.join("."))).await, [401, 401, 401]);
    // And a payload from another token under this token's signature.
    let other = mint_agent_token(&config_in(s.dir.path()), "someone-else", 24).unwrap();
    let o: Vec<&str> = other.split('.').collect();
    let spliced = format!("warte1.{}.{}", o[1], t.split('.').nth(2).unwrap());
    assert_eq!(writes(&s, Some(&spliced)).await, [401, 401, 401]);
}

#[tokio::test]
async fn expired_token_is_401() {
    let s = start(tempfile::tempdir().unwrap()).await;
    // Same seed as the server, but a validity already in the past.
    let seed = load_or_create_seed(&config_in(s.dir.path()).token_seed_file()).unwrap();
    let t = TokenManager::from_seed(&seed, -1)
        .issue_token("a1", vec![])
        .unwrap();
    assert_eq!(writes(&s, Some(&t)).await, [401, 401, 401]);
}

#[tokio::test]
async fn token_from_a_different_seed_is_401() {
    let s = start(tempfile::tempdir().unwrap()).await;
    let t = TokenManager::from_seed(&[7u8; 32], 24)
        .issue_token("a1", vec![])
        .unwrap();
    assert_eq!(writes(&s, Some(&t)).await, [401, 401, 401]);
}

#[tokio::test]
async fn token_survives_a_restart() {
    // The seed lives in a file, so a second server on the same directory
    // accepts a token minted before the first one went away.
    let s = start(tempfile::tempdir().unwrap()).await;
    let t = mint(&s, 24);
    let dir = s.dir;
    let again = start(dir).await;
    let got = writes(&again, Some(&t)).await;
    assert!(got.iter().all(|c| *c < 300), "after restart: {got:?}");
}

#[test]
fn seed_file_is_private_stable_and_checked() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sub").join("token-seed");
    let a = load_or_create_seed(&path).unwrap();
    assert_eq!(
        a,
        load_or_create_seed(&path).unwrap(),
        "seed must be stable"
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
        // Negative controls: readable by others, and not a seed.
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
        assert!(load_or_create_seed(&path).is_err());
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
    }
    std::fs::write(&path, "not a seed\n").unwrap();
    let e = load_or_create_seed(&path).unwrap_err().to_string();
    assert!(!e.contains("not a seed"), "error must not quote the file");
}

#[test]
fn mint_refuses_bad_validity_and_empty_agent() {
    let dir = tempfile::tempdir().unwrap();
    let c = config_in(dir.path());
    assert!(mint_agent_token(&c, "a1", 0).is_err());
    assert!(mint_agent_token(&c, "a1", 24 * 365 + 1).is_err());
    assert!(mint_agent_token(&c, " ", 24).is_err());
    // the words an answer gives a caller without a token, and an id that no
    // header can hold (REQ-NAMES-003)
    for id in ["anonymous", "Signed-In", "caf\u{e9}", "a\nb"] {
        assert!(mint_agent_token(&c, id, 24).is_err(), "{id:?}");
    }
    assert!(mint_agent_token(&c, "a1", 24).is_ok());
}

#[test]
fn cli_prints_only_the_token_on_stdout() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("warte.toml"),
        format!(
            "ca_cert_path = {:?}\nca_key_path = {:?}\n",
            dir.path().join("ca.pem"),
            dir.path().join("ca-key.pem")
        ),
    )
    .unwrap();
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_warte"))
        .args(["token", "mint", "agent-7", "--valid-hours", "48"])
        .current_dir(dir.path())
        .env_remove("WARTE_TOKEN_SEED_PATH")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8(out.stdout).unwrap();
    let token = stdout.trim_end_matches('\n');
    assert!(token.starts_with("warte1.") && !token.contains(char::is_whitespace));
    // The server, built from the same config, verifies it.
    let seed = load_or_create_seed(&dir.path().join("token-seed")).unwrap();
    let p = TokenManager::from_seed(&seed, 24)
        .verify_token(token)
        .unwrap();
    assert_eq!(p.agent_id, "agent-7");
    assert_eq!(p.rights, warte::auth::AGENT_RIGHTS);
    let hours = (p.expires_at - p.issued_at).num_hours();
    assert_eq!(hours, 48);
    // Bad input exits non-zero and prints no token.
    let bad = std::process::Command::new(env!("CARGO_BIN_EXE_warte"))
        .args(["token", "mint", "agent-7", "--valid-hours", "0"])
        .current_dir(dir.path())
        .output()
        .unwrap();
    assert!(!bad.status.success() && bad.stdout.is_empty());
}

// ── REQ-API-004: rights and agent binding on the mutating routes ─────────

/// Every right a route can require, plus the agent-binding override.
const ALL_RIGHTS: [&str; 21] = [
    "agents:register",
    "agents:heartbeat",
    "agents:data",
    "access:grant",
    "access:revoke",
    "costs:write",
    "skills:write",
    "briefing:write",
    "triage:write",
    "news:write",
    "github:token",
    "reports:write:seam-check",
    "alerts:triage",
    "push:claim",
    "lanes:run",
    "lanes:findings",
    "owner_actions:write",
    "decisions:record",
    "day_note:write",
    "week_answers:read",
    "agents:any",
];

/// (path, right) of every mutating route. `{id}` is filled with the agent.
const ROUTES: [(&str, &str); 38] = [
    ("/api/agents/register", "agents:register"),
    ("/api/agents/{id}/heartbeat", "agents:heartbeat"),
    ("/api/agents/{id}/data", "agents:data"),
    ("/api/access/grant", "access:grant"),
    ("/api/access/revoke", "access:revoke"),
    ("/api/costs", "costs:write"),
    ("/api/skill-usage", "skills:write"),
    ("/api/briefing", "briefing:write"),
    ("/api/triage/done", "triage:write"),
    ("/api/news/state", "news:write"),
    ("/api/agents/{id}/github-token", "github:token"),
    ("/api/agents/{id}/inbox", "agents:data"),
    ("/api/agents/{id}/inbox/ack", "agents:data"),
    ("/api/agents/{id}/answers/wait", "agents:data"),
    ("/api/agents/{id}/owner-actions", "owner_actions:write"),
    ("/api/agents/{id}/owner-actions/list", "owner_actions:write"),
    (
        "/api/agents/{id}/owner-actions/withdraw",
        "owner_actions:write",
    ),
    ("/api/agents/{id}/decisions/recorded", "decisions:record"),
    ("/api/agents/{id}/day-note", "day_note:write"),
    ("/api/agents/{id}/day-note/goal", "day_note:write"),
    ("/api/agents/{id}/day-note/ask", "day_note:write"),
    ("/api/agents/{id}/day-note/read", "agents:data"),
    ("/api/agents/{id}/next-release", "agents:data"),
    ("/api/agents/{id}/week-answer", "agents:data"),
    ("/api/agents/{id}/week-answers/read", "week_answers:read"),
    ("/api/agents/{id}/rerun", "github:token"),
    ("/api/agents/{id}/workflow-changes", "github:token"),
    ("/api/agents/{id}/workflow-changes/list", "github:token"),
    ("/api/agents/{id}/workflow-push/claim", "push:claim"),
    ("/api/agents/{id}/workflow-push/bundle", "push:claim"),
    ("/api/agents/{id}/workflow-push/report", "push:claim"),
    ("/api/reports/seam-check", "reports:write:seam-check"),
    ("/api/alerts/triage/verdict", "alerts:triage"),
    ("/api/lanes/{id}/start", "lanes:run"),
    ("/api/lanes/{id}/report", "lanes:run"),
    ("/api/agents/{id}/findings", "lanes:findings"),
    ("/api/agents/{id}/findings/accept", "lanes:findings"),
    ("/api/agents/{id}/findings/fixed", "lanes:findings"),
];

fn token_with(s: &Server, agent: &str, rights: &[&str]) -> String {
    let seed = load_or_create_seed(&config_in(s.dir.path()).token_seed_file()).unwrap();
    TokenManager::from_seed(&seed, 24)
        .issue_token(agent, rights.iter().map(|r| r.to_string()).collect())
        .unwrap()
}

/// POST `path` ({id} replaced by `target`) with a body the route accepts,
/// as `bearer`; the status code.
async fn post_as(s: &Server, path: &str, target: &str, bearer: Option<&str>) -> u16 {
    let right = serde_json::json!([{"resource": "artifacts", "action": "download"}]);
    let body = if path.ends_with("/register") {
        serde_json::json!({"name": target, "identity_type": "token", "public_key": "k"})
    } else if path == "/api/reports/seam-check" {
        serde_json::json!({"schema": "seam-check.v1", "now": "2026-11-22T00:00:00Z", "seams": [],
                           "issues_without_block": [], "errors": [], "exit": 0})
    } else if path.ends_with("/owner-actions") {
        serde_json::json!({"schema_version": 1, "action": "rerun", "repo": "example-org/tool",
                           "machine": "any", "command": "gh run rerun 9", "why": "red",
                           "done_when": "manual"})
    } else if path.ends_with("/owner-actions/withdraw") {
        serde_json::json!({"id": "oa-none", "reason": "plan changed"})
    } else if path.ends_with("/decisions/recorded") {
        serde_json::json!({"schema_version": 1, "id": "r1", "question": "q", "options": [],
                           "answer": "a", "decided_at": chrono::Utc::now().to_rfc3339(),
                           "via": "chat (coordinator)", "readback_session": "s"})
    } else if path.ends_with("/day-note") {
        serde_json::json!({"lines": ["x"]})
    } else if path.ends_with("/next-release") {
        serde_json::json!({"release": "v1.0.0", "ready": 1, "total": 2})
    } else if path.ends_with("/day-note/goal") {
        serde_json::json!({"text": "x"})
    } else if path.ends_with("/rerun") {
        serde_json::json!({"repo": "example-org/tool", "run": 9, "reason": "flaky runner"})
    } else if path.ends_with("/data") {
        serde_json::json!({"data_type": "notice", "content": "x"})
    } else if path.ends_with("/answers/wait") {
        // a short hold: an accepted wait times out after 1 s
        serde_json::json!({"wait": 1})
    } else if path.ends_with("/grant") {
        serde_json::json!({"agent_id": target, "rights": right, "granted_by": "t"})
    } else if path.ends_with("/revoke") {
        serde_json::json!({"agent_id": target, "rights": right, "revoked_by": "t"})
    } else {
        serde_json::json!({})
    };
    let mut req = warte::tls::client()
        .post(format!("{}{}", s.base, path.replace("{id}", target)))
        .json(&body);
    if let Some(t) = bearer {
        req = req.bearer_auth(t);
    }
    req.send().await.unwrap().status().as_u16()
}

#[tokio::test]
async fn every_route_refuses_a_token_lacking_its_right_with_403() {
    let s = start(tempfile::tempdir().unwrap()).await;
    for (path, right) in ROUTES {
        // Every right but this one (and an older right the route also
        // accepts), and the agent matches: only the right is missing.
        let also: Vec<&str> = warte::auth::ALSO_ACCEPTED
            .iter()
            .filter(|(p, _)| *p == path)
            .map(|(_, r)| *r)
            .collect();
        let others: Vec<&str> = ALL_RIGHTS
            .iter()
            .copied()
            .filter(|r| *r != right && *r != "agents:any" && !also.contains(r))
            .collect();
        let t = token_with(&s, "a1", &others);
        assert_eq!(post_as(&s, path, "a1", Some(&t)).await, 403, "{path}");
        // A token with no rights at all.
        let none = token_with(&s, "a1", &[]);
        assert_eq!(post_as(&s, path, "a1", Some(&none)).await, 403, "{path}");
    }
}

#[tokio::test]
async fn every_route_accepts_a_token_with_its_right() {
    let s = start(tempfile::tempdir().unwrap()).await;
    for (path, right) in ROUTES {
        let t = token_with(&s, "a1", &[right]);
        let got = post_as(&s, path, "a1", Some(&t)).await;
        assert!(
            ![401, 403].contains(&got),
            "{path} with only {right}: {got}"
        );
        // costs, the briefing, sync and GitHub tokens need a ground station,
        // a [briefing], a [news], a [github_app] or a real record (an alert to
        // triage among them): only "not refused".
        if !path.ends_with("/costs")
            && !path.ends_with("/github-token")
            && !path.ends_with("/rerun")
            && !path.contains("/workflow-")
            && !path.ends_with("/inbox/ack")
            // nothing goes out without the owner, and no questions are open
            && !path.ends_with("/day-note/ask")
            && !path.ends_with("/week-answer")
            // an unknown item: 404
            && !path.ends_with("/owner-actions/withdraw")
            && !path.ends_with("/skill-usage")
            && !path.ends_with("/briefing")
            && !path.ends_with("/triage/done")
            && !path.ends_with("/triage/verdict")
            && !path.ends_with("/news/state")
            && !path.ends_with("/update")
            // without [lanes] the lane and finding routes answer 404
            && !path.contains("/lanes/")
            && !path.contains("/findings")
        {
            assert!(got < 300, "{path} with only {right}: {got}");
        }
    }
}

// rivet: verifies REQ-OWNERACT-009
#[tokio::test]
async fn owner_action_routes_take_owner_actions_write_and_still_agents_data() {
    let s = start(tempfile::tempdir().unwrap()).await;
    assert!(warte::auth::is_known_right("owner_actions:write"));
    for path in [
        "/api/agents/{id}/owner-actions",
        "/api/agents/{id}/owner-actions/list",
        "/api/agents/{id}/owner-actions/withdraw",
    ] {
        for right in ["owner_actions:write", "agents:data"] {
            let t = token_with(&s, "a1", &[right]);
            let got = post_as(&s, path, "a1", Some(&t)).await;
            // withdraw names an unknown item: 404, past the right
            let want = if path.ends_with("/withdraw") {
                got == 404
            } else {
                got < 300
            };
            assert!(want, "{path} with only {right}: {got}");
            // bound to the token's own agent
            assert_eq!(post_as(&s, path, "b2", Some(&t)).await, 403, "{path}");
        }
        let t = token_with(&s, "a1", &["agents:heartbeat", "agents:register"]);
        assert_eq!(post_as(&s, path, "a1", Some(&t)).await, 403, "{path}");
    }
}

#[tokio::test]
async fn every_route_without_a_token_is_401() {
    let s = start(tempfile::tempdir().unwrap()).await;
    for (path, _) in ROUTES {
        assert_eq!(post_as(&s, path, "a1", None).await, 401, "{path}");
    }
}

#[tokio::test]
async fn a_fresh_mint_cannot_grant_or_revoke_access() {
    let s = start(tempfile::tempdir().unwrap()).await;
    let t = mint(&s, 24);
    assert_eq!(post_as(&s, "/api/access/grant", "a1", Some(&t)).await, 403);
    assert_eq!(post_as(&s, "/api/access/revoke", "a1", Some(&t)).await, 403);
    assert_eq!(post_as(&s, "/api/costs", "a1", Some(&t)).await, 403);
    assert_eq!(post_as(&s, "/api/skill-usage", "a1", Some(&t)).await, 403);
}

#[tokio::test]
async fn a_token_writes_only_as_its_own_agent() {
    let s = start(tempfile::tempdir().unwrap()).await;
    let own = ["agents:register", "agents:heartbeat", "agents:data"];
    let paths = [
        "/api/agents/register",
        "/api/agents/{id}/heartbeat",
        "/api/agents/{id}/data",
    ];
    let t = token_with(&s, "a1", &own);
    for path in paths {
        assert_eq!(post_as(&s, path, "b2", Some(&t)).await, 403, "{path} as b2");
        assert!(
            post_as(&s, path, "a1", Some(&t)).await < 300,
            "{path} as a1"
        );
    }
    // The explicit override: the same rights plus agents:any.
    let any = token_with(&s, "a1", &[own.as_slice(), &["agents:any"]].concat());
    for path in paths {
        assert!(
            post_as(&s, path, "b2", Some(&any)).await < 300,
            "{path} any"
        );
    }
    // agents:any alone is no right to the route.
    let only_any = token_with(&s, "a1", &["agents:any"]);
    assert_eq!(
        post_as(&s, "/api/agents/{id}/data", "b2", Some(&only_any)).await,
        403
    );
}

/// The mutating routes named in src/server/api.rs, read from the source: a
/// route added there without a right in the table is refused (403) even with
/// every right, so this fails until the table has it.
#[tokio::test]
async fn every_mutating_route_in_the_router_has_a_right() {
    let src =
        std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/src/server/api.rs")).unwrap();
    let body = &src[src.find("pub fn build_routes").unwrap()..];
    let body = &body[..body.find("\n}\n").unwrap()];
    let open = warte::auth::PROBE_OPEN_PATHS;
    let mut seen = Vec::new();
    for chunk in body.split(".route(").skip(1) {
        let chunk = &chunk[..chunk.find(");").map_or(chunk.len(), |i| i + 2)];
        let path = chunk.split('"').nth(1).unwrap();
        let mutates = ["post(", "put(", "patch(", "delete("].iter().any(|m| {
            chunk
                .match_indices(m)
                .any(|(i, _)| !chunk[..i].ends_with(|c: char| c.is_alphanumeric() || c == '_'))
        });
        if mutates {
            seen.push(format!("/api{path}"));
        }
    }
    // the probe routes authenticate themselves; the attention schedule is
    // written with a login and checked by its handler (REQ-ATTN-001)
    seen.retain(|p| {
        !open.contains(&p.as_str())
            && !warte::display::OPEN_WRITES.contains(&p.as_str())
            && !warte::auth::LOGIN_WRITES.iter().any(|(_, w)| w == p)
    });
    assert!(seen.len() >= ROUTES.len(), "scraped too little: {seen:?}");
    let s = start(tempfile::tempdir().unwrap()).await;
    let t = token_with(&s, "a1", &ALL_RIGHTS);
    for p in &seen {
        assert_ne!(
            post_as(&s, p, "a1", Some(&t)).await,
            403,
            "{p} has no right in the table (or refuses even a token with every right)"
        );
        assert!(
            ROUTES.iter().any(|(r, _)| r == p),
            "{p} missing from ROUTES"
        );
    }
}

fn mint_cli(dir: &std::path::Path, args: &[&str]) -> std::process::Output {
    std::fs::write(
        dir.join("warte.toml"),
        format!(
            "ca_cert_path = {:?}\nca_key_path = {:?}\n",
            dir.join("ca.pem"),
            dir.join("ca-key.pem")
        ),
    )
    .unwrap();
    std::process::Command::new(env!("CARGO_BIN_EXE_warte"))
        .args(["token", "mint", "agent-7"])
        .args(args)
        .current_dir(dir)
        .env_remove("WARTE_TOKEN_SEED_PATH")
        .output()
        .unwrap()
}

fn rights_of(dir: &std::path::Path, out: &std::process::Output) -> Vec<String> {
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let seed = load_or_create_seed(&dir.join("token-seed")).unwrap();
    let token = String::from_utf8(out.stdout.clone()).unwrap();
    TokenManager::from_seed(&seed, 24)
        .verify_token(token.trim())
        .unwrap()
        .rights
}

#[test]
fn mint_flags_add_rights_and_the_default_stays() {
    let dir = tempfile::tempdir().unwrap();
    let has_default = |r: &[String]| {
        warte::auth::AGENT_RIGHTS
            .iter()
            .all(|d| r.contains(&d.to_string()))
    };
    let default = rights_of(dir.path(), &mint_cli(dir.path(), &[]));
    assert_eq!(default, warte::auth::AGENT_RIGHTS);
    let any = rights_of(dir.path(), &mint_cli(dir.path(), &["--any-agent"]));
    assert!(any.contains(&"agents:any".to_string()) && has_default(&any));
    let more = rights_of(
        dir.path(),
        &mint_cli(
            dir.path(),
            &["--right", "costs:write", "--right", "skills:write"],
        ),
    );
    assert!(more.contains(&"costs:write".to_string()));
    assert!(more.contains(&"skills:write".to_string()));
    assert!(!more.contains(&"agents:any".to_string()) && has_default(&more));
}

// rivet: verifies REQ-WFPUSH-006
#[test]
fn mint_only_gives_exactly_the_named_rights() {
    let dir = tempfile::tempdir().unwrap();
    let only = rights_of(
        dir.path(),
        &mint_cli(dir.path(), &["--only", "--right", "push:claim"]),
    );
    assert_eq!(only, ["push:claim"]);
    // --only with no right mints nothing
    let none = mint_cli(dir.path(), &["--only"]);
    assert!(!none.status.success() && none.stdout.is_empty());
    assert!(String::from_utf8_lossy(&none.stderr).contains("at least one --right"));
    // and an unknown right is still refused
    let bad = mint_cli(dir.path(), &["--only", "--right", "push:clam"]);
    assert!(!bad.status.success() && bad.stdout.is_empty());
}

#[test]
fn mint_rejects_an_unknown_right_and_prints_no_token() {
    let dir = tempfile::tempdir().unwrap();
    // A known right is accepted, so the rejection below is about the name.
    let ok = mint_cli(dir.path(), &["--right", "costs:write"]);
    assert!(ok.status.success());
    let bad = mint_cli(dir.path(), &["--right", "costs:wrte"]);
    assert!(!bad.status.success() && bad.stdout.is_empty());
    let err = String::from_utf8_lossy(&bad.stderr);
    assert!(
        err.contains("unknown right") && err.contains("costs:wrte"),
        "{err}"
    );
}

#[test]
fn docs_and_contract_list_each_routes_right() {
    let docs = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/docs/topics/api-reference.md"
    ))
    .unwrap();
    let contract = serde_json::to_string(&warte::contract::current_contract()).unwrap();
    for (path, right) in ROUTES {
        assert!(docs.contains(right), "docs omit {right} ({path})");
        assert!(contract.contains(right), "contract omits {right} ({path})");
    }
    assert!(docs.contains("agents:any") && docs.contains("--any-agent"));
}

/// Register `name` with `bearer`; the id the server assigned.
async fn register_id(s: &Server, name: &str, bearer: &str) -> String {
    let r = warte::tls::client()
        .post(format!("{}/api/agents/register", s.base))
        .bearer_auth(bearer)
        .json(&serde_json::json!({"name": name, "identity_type": "token", "public_key": "k"}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status().as_u16(), 200);
    r.json::<serde_json::Value>().await.unwrap()["agent_id"]
        .as_str()
        .unwrap()
        .to_string()
}

/// The real client flow (factory-notice): a default token for a name, register
/// that name, then write to the UUID the server assigned. The token names the
/// agent; the path names its row; the row's name must match.
#[tokio::test]
async fn a_default_token_writes_to_the_uuid_its_own_registration_got() {
    let s = start(tempfile::tempdir().unwrap()).await;
    let t = mint_agent_token(&config_in(s.dir.path()), "notice-repo", 24).unwrap();
    let mine = register_id(&s, "notice-repo", &t).await;
    assert_ne!(mine, "notice-repo", "the server assigns its own id");
    let other_t = mint_agent_token(&config_in(s.dir.path()), "other-repo", 24).unwrap();
    let theirs = register_id(&s, "other-repo", &other_t).await;
    for tail in ["heartbeat", "data"] {
        let path = format!("/api/agents/{mine}/{tail}");
        assert!(
            post_as(&s, &path, "", Some(&t)).await < 300,
            "{tail} as self"
        );
        let path = format!("/api/agents/{theirs}/{tail}");
        assert_eq!(
            post_as(&s, &path, "", Some(&t)).await,
            403,
            "{tail} as other"
        );
    }
    // An id no row has is refused, not a server error.
    let none = "/api/agents/00000000-0000-0000-0000-000000000000/data";
    assert_eq!(post_as(&s, none, "", Some(&t)).await, 403);
    // agents:any is the override, and an unknown id is then a 404, not a 500.
    let any = token_with(&s, "notice-repo", &["agents:data", "agents:any"]);
    let path = format!("/api/agents/{theirs}/data");
    assert!(post_as(&s, &path, "", Some(&any)).await < 300);
    assert_eq!(post_as(&s, none, "", Some(&any)).await, 404);
}

// rivet: verifies REQ-API-006
#[tokio::test]
async fn registering_a_name_again_returns_the_same_agent_and_makes_no_second_row() {
    let s = start(tempfile::tempdir().unwrap()).await;
    let agents = || async {
        let r = warte::tls::client().get(format!("{}/api/agents", s.base));
        let list: Vec<serde_json::Value> = r.send().await.unwrap().json().await.unwrap();
        list
    };
    let before = agents().await.len();
    let t = mint_agent_token(&config_in(s.dir.path()), "notice-repo", 24).unwrap();
    // planted: the same client registering three times (a retry, a rerun)
    let a = register_id(&s, "notice-repo", &t).await;
    let b = register_id(&s, "notice-repo", &t).await;
    let c = register_id(&s, "notice-repo", &t).await;
    assert_eq!(a, b, "one agent per name");
    assert_eq!(b, c, "one agent per name");
    // another agent's token gets no id and makes no row, whether or not the
    // name is there: the refusal does not say which (REQ-NAMES-002)
    let foreign = token_with(&s, "b2", &["agents:register"]);
    let mut refusals = vec![];
    for name in ["notice-repo", "no-such-repo"] {
        let body = serde_json::json!({"name": name, "identity_type": "agent", "public_key": ""});
        let r = warte::tls::client()
            .post(format!("{}/api/agents/register", s.base))
            .bearer_auth(&foreign)
            .json(&body)
            .send()
            .await
            .unwrap();
        refusals.push((r.status().as_u16(), r.text().await.unwrap()));
    }
    assert_eq!(refusals[0].0, 403);
    assert_eq!(refusals[0], refusals[1], "a known and an unknown name");
    let list = agents().await;
    let named = list.iter().filter(|x| x["name"] == "notice-repo").count();
    assert_eq!(named, 1, "{list:?}");
    assert_eq!(list.len(), before + 1, "{list:?}");
    // writing to it still works after a re-registration
    let st = post_as(&s, "/api/agents/{id}/data", &a, Some(&t)).await;
    assert!((200..300).contains(&st), "{st}");
    // another name is another agent
    let other = token_with(&s, "other-repo", &["agents:register"]);
    assert_ne!(register_id(&s, "other-repo", &other).await, a);
}

fn now_s() -> i64 {
    chrono::Utc::now().timestamp()
}

async fn withdraw(s: &Server, agent: &str) {
    let c = config_in(s.dir.path());
    let db = warte::db::Database::connect(&c.db_path).await.unwrap();
    let now = now_s();
    warte::auth::withdraw::list(&c, agent, "example-user", now).unwrap();
    warte::auth::withdraw::follow_up(&db, agent, "example-user", now)
        .await
        .unwrap();
}

/// What a server start says about the list.
async fn started(dir: &std::path::Path, now: i64) -> Vec<String> {
    let c = config_in(dir);
    let db = warte::db::Database::connect(&c.db_path).await.unwrap();
    warte::auth::withdraw::check(&c, &db, now).await.unwrap()
}

// rivet: verifies REQ-TOKREVOKE-001
#[tokio::test]
async fn a_withdrawn_token_is_refused_at_once_and_after_a_restart_and_nobody_else_s() {
    let s = start(tempfile::tempdir().unwrap()).await;
    let old = token_with(&s, "a1", &["agents:data", "agents:read"]);
    let other = token_with(&s, "b2", &["agents:data"]);
    let read = |s: &Server, t: &str| {
        warte::tls::client()
            .get(format!("{}/api/agents/a1/data", s.base))
            .bearer_auth(t)
            .send()
    };
    assert_eq!(
        post_as(&s, "/api/agents/a1/data", "", Some(&old)).await,
        201
    );
    assert_eq!(read(&s, &old).await.unwrap().status(), 200);

    withdraw(&s, "a1").await;
    // minted in the second of the withdrawal: waits it out and works
    let new = warte::auth::mint_agent_token_with(
        &config_in(s.dir.path()),
        "a1",
        24,
        &["agents:read".into()],
    )
    .unwrap();
    let s = {
        for restarted in [false, true] {
            let unknown = post_as(&s, "/api/agents/a1/data", "", Some("warte1.x.y")).await;
            assert_eq!(
                post_as(&s, "/api/agents/a1/data", "", Some(&old)).await,
                unknown,
                "withdrawn reads like unknown (restarted: {restarted})"
            );
            assert_eq!(unknown, 401);
            assert_eq!(read(&s, &old).await.unwrap().status(), 401);
            assert_eq!(read(&s, &new).await.unwrap().status(), 200);
            assert_eq!(
                post_as(&s, "/api/agents/a1/data", "", Some(&new)).await,
                201
            );
            assert_eq!(
                post_as(&s, "/api/agents/b2/data", "", Some(&other)).await,
                201
            );
            if restarted {
                break;
            }
            assert!(started(s.dir.path(), now_s()).await.is_empty());
        }
        start(s.dir).await
    };
    assert_eq!(
        post_as(&s, "/api/agents/a1/data", "", Some(&old)).await,
        401
    );
    assert_eq!(
        post_as(&s, "/api/agents/a1/data", "", Some(&new)).await,
        201
    );

    // the record: agent, time and who, and no token
    let c = config_in(s.dir.path());
    let db = warte::db::Database::connect(&c.db_path).await.unwrap();
    let rows: Vec<(String, i64, String)> =
        sqlx::query_as("SELECT agent, at, by_whom FROM token_withdrawals")
            .fetch_all(db.pool())
            .await
            .unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(
        (rows[0].0.as_str(), rows[0].2.as_str()),
        ("a1", "example-user")
    );
    assert!((now_s() - rows[0].1) < 120);
    let list = std::fs::read_to_string(warte::auth::withdraw::file(&c)).unwrap();
    assert!(!list.contains("warte1."), "{list}");

    // a list that cannot be read refuses everyone, on the running server
    std::fs::write(warte::auth::withdraw::file(&c), "").unwrap();
    for t in [&new, &other] {
        assert_eq!(post_as(&s, "/api/agents/b2/data", "", Some(t)).await, 401);
    }
    let said = started(s.dir.path(), now_s()).await;
    assert!(
        said.iter().any(|x| x.starts_with("no agent token")),
        "{said:?}"
    );
}

// rivet: verifies REQ-TOKREVOKE-001
#[tokio::test]
async fn withdrawing_a_token_that_writes_as_others_leaves_the_others_their_own() {
    let s = start(tempfile::tempdir().unwrap()).await;
    let any = token_with(&s, "view", &["agents:data", "agents:any"]);
    let own = token_with(&s, "b2", &["agents:data"]);
    assert_eq!(
        post_as(&s, "/api/agents/b2/data", "", Some(&any)).await,
        201
    );
    withdraw(&s, "view").await;
    assert_eq!(
        post_as(&s, "/api/agents/b2/data", "", Some(&any)).await,
        401
    );
    assert_eq!(
        post_as(&s, "/api/agents/b2/data", "", Some(&own)).await,
        201
    );
}

// rivet: verifies REQ-TOKREVOKE-001
#[tokio::test]
async fn an_older_copy_is_noticed_at_the_start_and_what_is_known_is_put_back() {
    let s = start(tempfile::tempdir().unwrap()).await;
    let c = config_in(s.dir.path());
    let list = warte::auth::withdraw::file(&c);
    let before = std::fs::read(&list).unwrap();
    let old = token_with(&s, "a1", &["agents:data"]);
    assert!(
        started(s.dir.path(), now_s()).await.is_empty(),
        "a first start"
    );
    withdraw(&s, "a1").await;

    // planted: the list comes back from an older backup
    std::fs::write(&list, before).unwrap();
    let said = started(s.dir.path(), now_s()).await;
    assert!(said[0].contains("list was older"), "{said:?}");
    assert_eq!(
        post_as(&s, "/api/agents/a1/data", "", Some(&old)).await,
        401
    );

    // the list lost altogether
    std::fs::remove_file(&list).unwrap();
    let said = started(s.dir.path(), now_s()).await;
    assert!(said[0].contains("list was gone"), "{said:?}");
    assert_eq!(
        post_as(&s, "/api/agents/a1/data", "", Some(&old)).await,
        401
    );

    // planted: the database does
    let db = warte::db::Database::connect(&c.db_path).await.unwrap();
    sqlx::query("DELETE FROM token_withdrawals")
        .execute(db.pool())
        .await
        .unwrap();
    let said = started(s.dir.path(), now_s()).await;
    assert!(said[0].contains("database was older"), "{said:?}");
    assert!(started(s.dir.path(), now_s()).await.is_empty(), "once");

    // both: nothing to compare, but the copy was last in use long ago
    let said = started(s.dir.path(), now_s() + 20 * 60).await;
    assert!(said[0].contains("restored copy"), "{said:?}");
}

fn revoke_cli(dir: &std::path::Path, agent: &str) -> (bool, String) {
    let at = |f: &str| dir.join(f);
    std::fs::write(
        at("warte.toml"),
        format!(
            "bind = \"127.0.0.1:0\"\ndb_path = {:?}\nca_cert_path = {:?}\nca_key_path = {:?}\n",
            at("state.db"),
            at("ca.pem"),
            at("ca-key.pem")
        ),
    )
    .unwrap();
    let out = cli(dir)
        .args(["token", "revoke", agent, "--by", "example-user"])
        .output()
        .unwrap();
    assert!(out.stdout.is_empty());
    let said = String::from_utf8(out.stderr).unwrap();
    (out.status.success(), said)
}

fn cli(dir: &std::path::Path) -> std::process::Command {
    let mut c = std::process::Command::new(env!("CARGO_BIN_EXE_warte"));
    c.current_dir(dir)
        .env_remove("WARTE_TOKEN_SEED_PATH")
        .env_remove("WARTE_DB_PATH")
        .env_remove("WARTE_CONFIG");
    c
}

// rivet: verifies REQ-TOKREVOKE-001
#[tokio::test]
async fn the_command_withdraws_on_the_running_server_and_never_claims_to_elsewhere() {
    // a directory no server ever used: nothing is made there, nothing claimed
    let empty = tempfile::tempdir().unwrap();
    let (ok, said) = revoke_cli(empty.path(), "a1");
    assert!(!ok && said.contains("nothing is withdrawn"), "{said}");
    assert!(!empty.path().join("state.db").exists());
    assert!(!empty.path().join("token-withdrawn").exists());

    let s = start(tempfile::tempdir().unwrap()).await;
    let t = token_with(&s, "a1", &["agents:data"]);
    let wrong_case = revoke_cli(s.dir.path(), "A1");
    assert!(wrong_case.1.contains("but as a1"), "{wrong_case:?}");
    assert_eq!(post_as(&s, "/api/agents/a1/data", "", Some(&t)).await, 201);
    let (ok, said) = revoke_cli(s.dir.path(), "a1");
    assert!(ok && said.contains("token-withdrawn"), "{said}");
    assert!(!said.contains(&t[..20]));
    // this test's server notes no use of its database, as a stopped one would not
    assert!(said.contains("no server has used this database"), "{said}");
    assert_eq!(post_as(&s, "/api/agents/a1/data", "", Some(&t)).await, 401);

    // a damaged database: withdrawn all the same, and the rest is said
    let d = tempfile::tempdir().unwrap();
    warte::auth::withdraw::create(&config_in(d.path())).unwrap();
    std::fs::write(d.path().join("state.db"), "no database at all, only text").unwrap();
    let (ok, said) = revoke_cli(d.path(), "a1");
    assert!(!ok && said.contains("run this again"), "{said}");
    let list = std::fs::read_to_string(d.path().join("token-withdrawn")).unwrap();
    assert!(list.contains("\"a1\""), "{list}");
}

// rivet: verifies REQ-TOKREVOKE-001
#[tokio::test]
async fn a_starting_server_puts_back_what_an_older_list_lacks() {
    let d = tempfile::tempdir().unwrap();
    let c = config_in(d.path());
    let db = warte::db::Database::connect(&c.db_path).await.unwrap();
    warte::auth::withdraw::create(&c).unwrap();
    warte::auth::withdraw::follow_up(&db, "a1", "example-user", now_s())
        .await
        .unwrap();
    db.pool().close().await;
    // writes the config too; the name is another one
    assert!(revoke_cli(d.path(), "b2").0);
    let mut server = cli(d.path())
        .args(["serve"])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let list = d.path().join("token-withdrawn");
    let mut back = false;
    for _ in 0..100 {
        back = std::fs::read_to_string(&list).unwrap().contains("\"a1\"");
        if back {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    }
    let _ = server.kill();
    let _ = server.wait();
    assert!(back, "the server started with the older list");
}
