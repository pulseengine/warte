//! `warte admit` (REQ-QUEUE-005, warte#70): the verdict as an exit code.

use axum::{extract::Query, routing::get, Json, Router};
use std::collections::HashMap;
use warte::admission::admit::{exit_code, EXIT_BATCH, EXIT_ERROR, EXIT_HOLD, EXIT_OPEN};

// rivet: verifies REQ-QUEUE-005
#[test]
fn each_verdict_has_its_exit_code() {
    assert_eq!(
        exit_code(r#"{"verdict":"open","reason":"room"}"#),
        EXIT_OPEN
    );
    assert_eq!(
        exit_code(r#"{"verdict":"batch","recheck_s":600}"#),
        EXIT_BATCH
    );
    assert_eq!(
        exit_code(r#"{"verdict":"hold","recheck_s":300}"#),
        EXIT_HOLD
    );
    // planted: an unknown verdict, no verdict, not JSON
    for bad in [r#"{"verdict":"maybe"}"#, "{}", "not json"] {
        assert_eq!(exit_code(bad), EXIT_ERROR, "{bad}");
    }
    assert_eq!(
        (EXIT_OPEN, EXIT_BATCH, EXIT_HOLD, EXIT_ERROR),
        (0, 10, 11, 1)
    );
}

// rivet: verifies REQ-QUEUE-005
#[tokio::test]
async fn the_command_exits_with_the_verdict_so_a_chained_pr_cannot_skip_it() {
    // a stand-in admission endpoint: the verdict is the repo's name
    let app = Router::new().route(
        "/api/admission",
        get(|Query(q): Query<HashMap<String, String>>| async move {
            Json(serde_json::json!({"verdict": q.get("repo").cloned().unwrap_or_default(), "kind": q.get("kind")}))
        }),
    );
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", l.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    let bin = env!("CARGO_BIN_EXE_warte");
    let run = move |repo: &str, url: &str| {
        let out = std::process::Command::new(bin)
            .args(["admit", "--repo", repo, "--kind", "fix", "--url", url])
            .output()
            .unwrap();
        (
            out.status.code(),
            String::from_utf8_lossy(&out.stdout).to_string(),
        )
    };
    let base2 = base.clone();
    let (open, batch, hold, unknown, down) = tokio::task::spawn_blocking(move || {
        (
            run("open", &base2),
            run("batch", &base2),
            run("hold", &base2),
            run("weird", &base2),
            run("open", "http://127.0.0.1:9"),
        )
    })
    .await
    .unwrap();
    assert_eq!(open.0, Some(0));
    assert!(open.1.contains(r#""verdict":"open""#), "{}", open.1);
    assert_eq!(batch.0, Some(10));
    assert_eq!(hold.0, Some(11));
    assert_eq!(unknown.0, Some(1));
    assert_eq!(down.0, Some(1), "an unreachable warte is never a go");
}

// rivet: verifies REQ-NAMES-001
#[tokio::test]
async fn admit_and_watch_send_the_agents_token_and_never_print_it() {
    // answers what it was sent, but never the token itself
    let saw = |h: axum::http::HeaderMap| async move {
        let sent = h
            .get("authorization")
            .is_some_and(|v| v == "Bearer warte1.t.s");
        Json(serde_json::json!({"verdict": "open", "changed": true, "sent": sent}))
    };
    let app = Router::new()
        .route("/api/admission", get(saw))
        .route("/api/watch", get(saw));
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", l.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("token");
    std::fs::write(&file, "warte1.t.s\n").unwrap();
    let run = move |args: &[&str], file: Option<&std::path::Path>| {
        let mut c = std::process::Command::new(env!("CARGO_BIN_EXE_warte"));
        for k in ["WARTE_TOKEN", "WARTE_TOKEN_FILE", "PULSEENGINE_WARTE_TOKEN"] {
            c.env_remove(k);
        }
        match file {
            Some(f) => c.env("PULSEENGINE_WARTE_TOKEN_FILE", f),
            None => c.env_remove("PULSEENGINE_WARTE_TOKEN_FILE"),
        };
        let out = c.args(args).output().unwrap();
        let text = |b: &[u8]| String::from_utf8_lossy(b).to_string();
        (out.status.code(), text(&out.stdout), text(&out.stderr))
    };
    tokio::task::spawn_blocking(move || {
        let admit = ["admit", "--repo", "app", "--kind", "fix", "--url", &base];
        let watch = [
            "watch", "--ci", "--repo", "app", "--pr", "1", "--url", &base,
        ];
        for args in [&admit[..], &watch[..]] {
            let (code, out, err) = run(args, Some(&file));
            assert_eq!(code, Some(0), "{err}");
            assert!(out.contains(r#""sent":true"#), "{args:?}: {out}");
            assert!(
                !out.contains("warte1.") && !err.contains("warte1."),
                "{err}"
            );
            // without a token, and with one that cannot be read, it asks anyway
            for f in [None, Some(std::path::Path::new("/nonexistent/token"))] {
                let (code, out, err) = run(args, f);
                assert_eq!(code, Some(0), "{err}");
                assert!(out.contains(r#""sent":false"#), "{args:?}: {out}");
                assert_eq!(err.contains("without a token"), f.is_some(), "{err}");
            }
        }
    })
    .await
    .unwrap();
    // over plain http to another machine the token stays here
    let env = |_: &str| None;
    let to = |base: &str| warte::cli::token_for(base, Some("warte1.t.s".into()), None, env);
    for good in [
        "https://tower.example/warte",
        "http://127.0.0.1:1",
        "http://localhost:1",
        "http://[::1]:1",
    ] {
        assert_eq!(to(good), Some(Ok("warte1.t.s".into())), "{good}");
    }
    for bad in [
        "http://tower.example",
        "http://127.0.0.1.example",
        "http://192.0.2.1:80",
        "nonsense",
    ] {
        let e = to(bad).unwrap().unwrap_err();
        assert!(!e.contains("warte1."), "{bad}: {e}");
    }
    assert_eq!(warte::cli::token_for("https://x", None, None, env), None);
}
