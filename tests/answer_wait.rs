//! REQ-DECIDE-011: an agent waits on warte for its own answers. An answer
//! written while it waits ends the wait at once; no answer ends it at the
//! hold; a token waits only as its own agent; each agent holds at most two
//! waits; shutdown ends the waits that are open.

use std::time::{Duration, Instant};

use serde_json::{json, Value};
use warte::auth::mint_agent_token;

struct Server {
    dir: tempfile::TempDir,
    base: String,
    state: warte::server::AppState,
}

fn config_in(dir: &std::path::Path) -> warte::Config {
    warte::Config {
        db_path: dir.join("state.db"),
        ca_cert_path: dir.join("ca.pem"),
        ca_key_path: dir.join("ca-key.pem"),
        ..Default::default()
    }
}

async fn start() -> Server {
    let dir = tempfile::tempdir().unwrap();
    let config = config_in(dir.path());
    let db = warte::db::Database::connect(&config.db_path).await.unwrap();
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
    let app = warte::server::build_router(state.clone());
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", l.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    Server { dir, base, state }
}

fn token(s: &Server, agent: &str) -> String {
    mint_agent_token(&config_in(s.dir.path()), agent, 24).unwrap()
}

async fn post_data(s: &Server, t: &str, kind: &str, content: Value) {
    let r = warte::tls::client()
        .post(format!("{}/api/agents/a1/data", s.base))
        .bearer_auth(t)
        .json(&json!({"data_type": kind, "content": content.to_string()}))
        .send()
        .await
        .unwrap();
    assert!(r.status().is_success(), "{kind} write: {}", r.status());
}

async fn notice(s: &Server, t: &str, id: &str, flow: &str) {
    post_data(
        s,
        t,
        "notice.v1",
        json!({"id": id, "flow": flow, "kind": "needs-decision"}),
    )
    .await;
}

async fn answer(s: &Server, t: &str, id: &str) {
    post_data(
        s,
        t,
        "answer.v1",
        json!({"notice_id": id, "revision": 1, "option_id": "a", "via": "test"}),
    )
    .await;
}

async fn wait(s: &Server, agent: &str, t: &str, body: Value) -> (u16, Value) {
    let r = warte::tls::client()
        .post(format!("{}/api/agents/{agent}/answers/wait", s.base))
        .bearer_auth(t)
        .json(&body)
        .send()
        .await
        .unwrap();
    let code = r.status().as_u16();
    (code, r.json().await.unwrap_or(Value::Null))
}

fn ids(v: &Value) -> Vec<String> {
    v["answers"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|x| x["notice_id"].as_str().map(String::from))
                .collect()
        })
        .unwrap_or_default()
}

/// Until `n` waits are open, or a second has passed.
async fn open_reaches(s: &Server, n: usize) {
    let end = Instant::now() + Duration::from_secs(5);
    while s.state.answer_waiters.open() < n {
        assert!(
            Instant::now() < end,
            "waits open: {}",
            s.state.answer_waiters.open()
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

#[tokio::test]
async fn an_answer_written_during_a_wait_ends_it_at_once() {
    let s = start().await;
    let t = token(&s, "a1");
    notice(&s, &t, "20261217T000000-aaaaaa", "f1").await;
    let started = Instant::now();
    let held = {
        let base = s.base.clone();
        let t = t.clone();
        tokio::spawn(async move {
            let r = warte::tls::client()
                .post(format!("{base}/api/agents/a1/answers/wait"))
                .bearer_auth(&t)
                .json(&json!({"wait": 30}))
                .send()
                .await
                .unwrap();
            (r.status().as_u16(), r.json::<Value>().await.unwrap())
        })
    };
    open_reaches(&s, 1).await;
    answer(&s, &t, "20261217T000000-aaaaaa").await;
    let (code, body) = held.await.unwrap();
    assert_eq!(code, 200);
    assert_eq!(ids(&body), ["20261217T000000-aaaaaa"]);
    assert_eq!(body["timed_out"], false);
    assert!(
        started.elapsed() < Duration::from_secs(10),
        "{:?}",
        started.elapsed()
    );
    assert_eq!(s.state.answer_waiters.open(), 0, "the slot is given back");

    // The returned cursor is past that answer: a wait from it sees nothing new.
    let (code, again) = wait(&s, "a1", &t, json!({"since": body["cursor"], "wait": 1})).await;
    assert_eq!(code, 200);
    assert!(ids(&again).is_empty(), "{again}");
    assert_eq!(again["timed_out"], true);
}

#[tokio::test]
async fn a_wait_with_no_answer_times_out_at_its_hold() {
    let s = start().await;
    let t = token(&s, "a1");
    let started = Instant::now();
    let (code, body) = wait(&s, "a1", &t, json!({"wait": 1})).await;
    assert_eq!(code, 200);
    assert_eq!(body["timed_out"], true);
    assert!(ids(&body).is_empty());
    let took = started.elapsed();
    assert!(
        took >= Duration::from_millis(900) && took < Duration::from_secs(5),
        "{took:?}"
    );
}

#[tokio::test]
async fn a_flow_wait_passes_over_answers_of_other_flows() {
    let s = start().await;
    let t = token(&s, "a1");
    notice(&s, &t, "20261217T000001-bbbbbb", "other").await;
    notice(&s, &t, "20261217T000002-cccccc", "mine").await;
    let (_, base) = wait(&s, "a1", &t, json!({"wait": 1})).await;
    answer(&s, &t, "20261217T000001-bbbbbb").await;
    answer(&s, &t, "20261217T000002-cccccc").await;
    let (code, body) = wait(
        &s,
        "a1",
        &t,
        json!({"flow": "mine", "since": base["cursor"], "wait": 1}),
    )
    .await;
    assert_eq!(code, 200);
    assert_eq!(ids(&body), ["20261217T000002-cccccc"]);
    // Earlier answers are not returned when no cursor is given.
    let (_, fresh) = wait(&s, "a1", &t, json!({"wait": 1})).await;
    assert!(ids(&fresh).is_empty(), "{fresh}");
}

#[tokio::test]
async fn a_token_waits_only_as_its_own_agent() {
    let s = start().await;
    let b = token(&s, "b2");
    let (code, _) = wait(&s, "a1", &b, json!({"wait": 1})).await;
    assert_eq!(code, 403);
    let r = warte::tls::client()
        .post(format!("{}/api/agents/a1/answers/wait", s.base))
        .json(&json!({"wait": 1}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status().as_u16(), 401);
}

#[tokio::test]
async fn a_request_with_a_fault_is_refused_before_it_waits() {
    let s = start().await;
    let t = token(&s, "a1");
    for (body, want) in [
        (json!({"wait": 0}), 400),
        (json!({"since": "no-bar"}), 400),
        (json!({"flow": ""}), 400),
        (json!({"flow": "x".repeat(81)}), 400),
        (json!({"nope": 1}), 422),
    ] {
        let (code, _) = wait(&s, "a1", &t, body.clone()).await;
        assert_eq!(code, want, "{body}");
    }
    assert_eq!(s.state.answer_waiters.open(), 0);
}

#[tokio::test]
async fn a_third_wait_of_one_agent_is_refused_and_others_still_wait() {
    let s = start().await;
    let a = token(&s, "a1");
    let b = token(&s, "b2");
    let mut held = Vec::new();
    for _ in 0..2 {
        let base = s.base.clone();
        let a = a.clone();
        held.push(tokio::spawn(async move {
            warte::tls::client()
                .post(format!("{base}/api/agents/a1/answers/wait"))
                .bearer_auth(&a)
                .json(&json!({"wait": 30}))
                .send()
                .await
                .unwrap()
                .status()
                .as_u16()
        }));
    }
    open_reaches(&s, 2).await;
    let (code, _) = wait(&s, "a1", &a, json!({"wait": 1})).await;
    assert_eq!(code, 429);
    let (code, body) = wait(&s, "b2", &b, json!({"wait": 1})).await;
    assert_eq!(code, 200, "another agent is not limited by a1's waits");
    assert_eq!(body["timed_out"], true);

    // Shutdown ends the two held waits with a 503 instead of holding them.
    s.state.answer_waiters.close();
    for h in held {
        assert_eq!(h.await.unwrap(), 503);
    }
    assert_eq!(s.state.answer_waiters.open(), 0);
}
