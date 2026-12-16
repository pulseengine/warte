//! #286: `warte agent action post` took the item's link as `--url`, which
//! is also warte's base URL. The link is `--link`; `--url` is the base URL
//! only, and a post that gives `--url` twice is told about `--link`.

use axum::{extract::Path, routing::post, Json, Router};
use std::sync::{Arc, Mutex};

async fn token() -> (tempfile::TempDir, String) {
    let dir = tempfile::tempdir().unwrap();
    let config = warte::config::Config {
        db_path: dir.path().join("state.db"),
        ca_cert_path: dir.path().join("ca.pem"),
        ca_key_path: dir.path().join("ca-key.pem"),
        ..Default::default()
    };
    let db = warte::db::Database::connect(&config.db_path).await.unwrap();
    let state = warte::server::build_state(config, db).unwrap();
    let t = state.tokens.issue_token("a1", vec![]).unwrap();
    (dir, t)
}

fn post_args<'a>(base: &'a str, token: &'a str) -> Vec<&'a str> {
    vec![
        "agent",
        "action",
        "post",
        "--action",
        "rerun",
        "--repo",
        "example-org/tool",
        "--machine",
        "any",
        "--command",
        "gh run rerun 1",
        "--why",
        "red",
        "--done-when",
        "manual",
        "--url",
        base,
        "--token",
        token,
    ]
}

// rivet: verifies REQ-OWNERACT-001
#[tokio::test]
async fn link_and_url_together_each_land_where_they_belong() {
    let (_dir, token) = token().await;
    let seen: Arc<Mutex<Vec<(String, serde_json::Value)>>> = Arc::default();
    let s2 = seen.clone();
    let app = Router::new().route(
        "/api/agents/{agent}/owner-actions",
        post(
            move |Path(agent): Path<String>, Json(v): Json<serde_json::Value>| {
                let s2 = s2.clone();
                async move {
                    s2.lock().unwrap().push((agent, v));
                    Json(serde_json::json!({"id": "oa-1", "status": "open"}))
                }
            },
        ),
    );
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", l.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    let link = "https://github.com/example-org/tool/actions/runs/1";
    let bin = env!("CARGO_BIN_EXE_warte");
    let (b, t) = (base.clone(), token.clone());
    let out = tokio::task::spawn_blocking(move || {
        let mut a = post_args(&b, &t);
        a.extend(["--link", link]);
        std::process::Command::new(bin)
            .args(a)
            .env_remove("WARTE_URL")
            .output()
            .unwrap()
    })
    .await
    .unwrap();
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let seen = seen.lock().unwrap();
    assert_eq!(seen.len(), 1, "the post reached the --url server");
    assert_eq!(seen[0].0, "a1");
    assert_eq!(seen[0].1["url"], link, "the item's link is --link");
}

// rivet: verifies REQ-OWNERACT-001
#[test]
fn url_twice_names_link_and_posts_nothing() {
    let bin = env!("CARGO_BIN_EXE_warte");
    let mut a = post_args("http://127.0.0.1:9", "warte1.x.y");
    a.extend(["--url", "https://github.com/example-org/tool/pull/1"]);
    let out = std::process::Command::new(bin).args(a).output().unwrap();
    assert_eq!(out.status.code(), Some(2));
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("--link"), "{err}");
    // exit 2 is documented as a usage error too, not only "unreachable"
    let help = std::process::Command::new(bin)
        .args(["agent", "action", "--help"])
        .output()
        .unwrap();
    let help = String::from_utf8_lossy(&help.stdout).replace(char::is_whitespace, "");
    assert!(help.contains("orthearguments"), "{help}");
    // other commands are untouched by the check
    assert!(warte::cli::url_twice_hint(&[
        "warte".into(),
        "watch".into(),
        "--url".into(),
        "a".into(),
        "--url".into(),
        "b".into()
    ])
    .is_none());
    assert!(warte::cli::url_twice_hint(&[
        "warte".into(),
        "agent".into(),
        "action".into(),
        "post".into(),
        "--url=a".into(),
        "--url".into(),
        "b".into()
    ])
    .is_some());
}
