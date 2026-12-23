//! Oracle for REQ-QUEUE-006: "trace missing" at admission.

use warte::admission::trace::{self, TraceBook};

async fn serve(blocking: &[&str]) -> (tempfile::TempDir, String, String) {
    let dir = tempfile::tempdir().unwrap();
    let config = warte::config::Config {
        db_path: dir.path().join("state.db"),
        ca_cert_path: dir.path().join("ca.pem"),
        ca_key_path: dir.path().join("ca-key.pem"),
        admission: warte::config::AdmissionConfig {
            trace_blocking: blocking.iter().map(|s| s.to_string()).collect(),
        },
        ..Default::default()
    };
    let db = warte::db::Database::connect(&config.db_path).await.unwrap();
    let state = warte::server::build_state(config, db).unwrap();
    let token = state
        .tokens
        .issue_token("ops", vec!["agents:read".into()])
        .unwrap();
    let app = warte::server::build_router(state);
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", l.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    (dir, base, token)
}

async fn admit_with(base: &str, repo: &str, extra: &str, token: Option<&str>) -> (u16, String) {
    let mut r = warte::tls::client().get(format!(
        "{base}/api/admission?repo={repo}&kind=feature{extra}"
    ));
    if let Some(t) = token {
        r = r.bearer_auth(t);
    }
    let r = r.send().await.unwrap();
    (r.status().as_u16(), r.text().await.unwrap())
}

// rivet: verifies REQ-QUEUE-006
#[tokio::test]
async fn a_blocking_repository_holds_an_untraced_branch_and_others_only_count_it() {
    let (_dir, base, token) = serve(&["strict"]).await;
    let admit = |base: &str, repo: &str, extra: &str| {
        let (base, repo, extra, token) = (
            base.to_string(),
            repo.to_string(),
            extra.to_string(),
            token.clone(),
        );
        async move { admit_with(&base, &repo, &extra, Some(&token)).await }
    };
    // without an agent token the verdict still answers, but nothing is
    // counted: an anonymous caller cannot fill the book
    let (code, body) = admit_with(&base, "strict", "&trace=missing&branch=feat/anon", None).await;
    assert_eq!(code, 200, "{body}");
    assert!(body.contains("trace missing"), "{body}");
    assert_eq!(
        admit_with(&base, "anon", "&trace=missing", None).await.0,
        503
    );
    assert_eq!(
        admit_with(&base, "anon", "&trace=missing", Some("warte1.forged.token"))
            .await
            .0,
        503
    );
    // held in a blocking repository, with the reason, whatever the fleet says
    let (code, body) = admit(&base, "strict", "&trace=missing&branch=feat/x").await;
    assert_eq!(code, 200, "{body}");
    let v: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert_eq!(v["verdict"], "hold");
    assert!(v["reason"].as_str().unwrap().contains("trace missing"));
    assert_eq!(
        warte::admission::admit::exit_code(&body),
        warte::admission::admit::EXIT_HOLD
    );
    // a traced branch there is not held for its trace (no fleet here: 503)
    let (code, _) = admit(&base, "strict", "&trace=ok&branch=feat/x").await;
    assert_eq!(code, 503);
    // advisory elsewhere: never held for the trace
    let (code, _) = admit(&base, "loose", "&trace=missing").await;
    assert_eq!(code, 503);
    // a bad value is refused, not counted
    assert_eq!(admit(&base, "loose", "&trace=maybe").await.0, 400);
    assert_eq!(admit(&base, "loose", "&trace=ok&branch=a%20b").await.0, 400);

    // the summary names repositories and branches: a token with agents:read
    let url = format!("{base}/api/admission/trace");
    assert_eq!(warte::tls::get(&url).await.unwrap().status(), 401);
    let v: serde_json::Value = warte::tls::client()
        .get(&url)
        .bearer_auth(&token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let strict = &v["repos"]["strict"];
    assert_eq!(strict["missing"], 1, "{v}");
    assert_eq!(strict["traced"], 1, "{v}");
    assert_eq!(strict["missing_pct"], 50.0, "{v}");
    assert_eq!(strict["flagged_then_fixed"], serde_json::json!(["feat/x"]));
    assert_eq!(v["repos"]["loose"]["missing"], 1, "{v}");
    assert_eq!(v["repos"]["loose"]["traced"], 0, "{v}");
    assert!(v["repos"].get("anon").is_none(), "{v}");
    assert!(
        !strict["flagged_then_fixed"]
            .to_string()
            .contains("feat/anon"),
        "{v}"
    );
}

// rivet: verifies REQ-QUEUE-006
#[test]
fn the_book_survives_a_restart_drops_old_days_and_caps_repositories() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("admission-trace.json");
    let day = 86_400;
    let t0 = 1_800_000_000;
    let b = TraceBook::open(Some(path.clone()));
    b.record("r", Some("fix/a"), true, t0);
    b.record("r", Some("fix/a"), false, t0 + 60);
    // a branch fixed once stays fixed; a later miss does not reopen it
    b.record("r", Some("fix/a"), true, t0 + 120);
    let b = TraceBook::open(Some(path.clone()));
    assert_eq!(b.summary(t0)["r"], (1, 2, vec!["fix/a".to_string()]));
    // past the kept days the counts and the branch are gone
    b.record("r", None, false, t0 + trace::KEEP_DAYS * day + day);
    let t1 = t0 + trace::KEEP_DAYS * day + day;
    assert_eq!(b.summary(t1)["r"], (1, 0, vec![]));
    // gone on time, not only when somebody asks the next time
    let b = TraceBook::open(None);
    b.record("quiet", Some("fix/a"), true, t0);
    assert!(b.summary(t0).contains_key("quiet"));
    assert!(b.summary(t1).is_empty());
    // one row for a name, however it is written
    b.record("Quiet", None, false, t0);
    b.record("QUIET", None, false, t0);
    assert_eq!(b.summary(t0).len(), 1);
    assert_eq!(b.summary(t0)["quiet"], (2, 1, vec![]));
    // a new repository past the cap is not counted; a known one still is
    let b = TraceBook::open(None);
    for i in 0..trace::MAX_REPOS {
        b.record(&format!("r{i}"), None, false, t0);
    }
    b.record("one-too-many", None, true, t0);
    b.record("r0", None, true, t0);
    let s = b.summary(t0);
    assert_eq!(s.len(), trace::MAX_REPOS);
    assert!(!s.contains_key("one-too-many"));
    assert_eq!(s["r0"], (1, 1, vec![]));
}

// rivet: verifies REQ-QUEUE-006
#[test]
fn local_reads_the_branch_against_the_default_branch() {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let git = |args: &[&str]| {
        let out = std::process::Command::new("git")
            .arg("-C")
            .arg(d)
            .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
            .args(["-c", "commit.gpgsign=false"])
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "{args:?}: {out:?}");
    };
    git(&["init", "-q", "-b", "main"]);
    std::fs::write(d.join("README.md"), "x\n").unwrap();
    git(&["add", "."]);
    git(&["commit", "-q", "-m", "init"]);
    // stand in for the remote's default branch
    git(&["update-ref", "refs/remotes/origin/main", "HEAD"]);
    git(&["checkout", "-q", "-b", "feat/parse"]);
    std::fs::create_dir(d.join("src")).unwrap();
    std::fs::write(d.join("src/lib.rs"), "fn f() {}\n").unwrap();
    git(&["add", "."]);
    git(&["commit", "-q", "-m", "parse faster"]);
    let (t, branch) = trace::local(d).unwrap();
    assert_eq!(branch, "feat/parse");
    assert_eq!(t.code, vec!["src/lib.rs".to_string()]);
    assert!(t.missing());
    // a later commit citing the requirement traces the branch
    std::fs::write(d.join("src/lib.rs"), "fn f() { }\n").unwrap();
    git(&["commit", "-q", "-am", "cite it (REQ-PARSE-002)"]);
    assert!(!trace::local(d).unwrap().0.missing());
    // a moved file is listed under its old and its new path
    git(&["update-ref", "refs/remotes/origin/main", "HEAD"]);
    git(&["checkout", "-q", "-b", "chore/move"]);
    std::fs::create_dir(d.join("docs")).unwrap();
    git(&["mv", "src/lib.rs", "docs/example.txt"]);
    git(&["commit", "-q", "-m", "move it"]);
    let (t, _) = trace::local(d).unwrap();
    assert_eq!(t.code, vec!["src/lib.rs".to_string()]);
    assert!(t.missing());
}

// rivet: verifies REQ-QUEUE-006
#[test]
fn local_reads_a_file_name_with_an_umlaut() {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let git = |args: &[&str]| {
        let out = std::process::Command::new("git")
            .arg("-C")
            .arg(d)
            .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
            .args(["-c", "commit.gpgsign=false"])
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "{args:?}: {out:?}");
    };
    git(&["init", "-q", "-b", "main"]);
    git(&["commit", "-q", "--allow-empty", "-m", "init"]);
    git(&["update-ref", "refs/remotes/origin/main", "HEAD"]);
    git(&["checkout", "-q", "-b", "feat/umlaut"]);
    std::fs::create_dir(d.join("src")).unwrap();
    std::fs::write(d.join("src/pr\u{fc}fung.rs"), "fn f() {}\n").unwrap();
    git(&["add", "."]);
    git(&["commit", "-q", "-m", "add it"]);
    let (t, _) = trace::local(d).unwrap();
    assert_eq!(t.code, vec!["src/pr\u{fc}fung.rs".to_string()]);
}
