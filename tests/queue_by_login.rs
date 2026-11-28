//! My queue through warte's GitHub App, by login (REQ-PRREVIEW-003, #240):
//! a read-only installation token, searches for the configured login limited
//! to the installation's account, and no personal token anywhere.

use axum::{extract::Path, routing::post, Json, Router};
use base64::{engine::general_purpose::STANDARD as B64, Engine};
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};
use warte::ghtoken::{grants_more, queue_permissions, GithubAppConfig};
use warte::reviews::{
    item_searches_for, scan_as, searches_for, source_token, ReviewsConfig, Source,
};

const PK8: &[u8] = include_bytes!("fixtures/oidc-test-rsa.pk8");

#[derive(Default)]
struct Seen {
    perms: Vec<Value>,
    insts: Vec<String>,
    queries: Vec<String>,
    bearers: Vec<String>,
    overgrant: bool,
    low_budget: bool,
}

async fn github(seen: Arc<Mutex<Seen>>) -> String {
    let s1 = seen.clone();
    let s2 = seen.clone();
    let app = Router::new()
        .route(
            "/app/installations/{id}/access_tokens",
            post(move |Path(id): Path<String>, Json(b): Json<Value>| {
                let s = s1.clone();
                async move {
                    let mut g = s.lock().unwrap();
                    g.insts.push(id);
                    g.perms.push(b["permissions"].clone());
                    let mut granted = b["permissions"].clone();
                    granted["metadata"] = json!("read");
                    if g.overgrant {
                        granted["contents"] = json!("write");
                    }
                    (axum::http::StatusCode::CREATED, Json(json!({"token": "ghs_installation", "expires_at": "2099-01-01T00:00:00Z", "permissions": granted})))
                }
            }),
        )
        .route(
            "/graphql",
            post(move |headers: axum::http::HeaderMap, Json(b): Json<Value>| {
                let s = s2.clone();
                async move {
                    let mut g = s.lock().unwrap();
                    g.bearers.push(headers.get("authorization").and_then(|v| v.to_str().ok()).unwrap_or("").to_string());
                    let q = b["query"].as_str().unwrap_or("").to_string();
                    let search = b["variables"]["q"].as_str().unwrap_or("").to_string();
                    if q.contains("rateLimit") {
                        let left = if g.low_budget { 500 } else { 4000 };
                        return Json(json!({"data": {"rateLimit": {"limit": 5000, "remaining": left}}}));
                    }
                    if q.contains("viewer") {
                        g.queries.push("VIEWER".into());
                        return Json(json!({"data": {"viewer": {"login": "example-app[bot]"}}}));
                    }
                    g.queries.push(search.clone());
                    let nodes = if search.contains("review-requested:example-user") {
                        vec![json!({"number": 1, "title": "t", "url": "https://example.test/1", "createdAt": "2026-11-01T00:00:00Z",
                            "updatedAt": "2026-11-01T00:00:00Z", "isDraft": false, "repository": {"nameWithOwner": "example-org/app"},
                            "author": {"login": "dev"}})]
                    } else if search.starts_with("is:issue") && search.contains("assignee:example-user") {
                        vec![json!({"number": 7, "title": "i", "url": "https://example.test/7", "createdAt": "2026-11-02T00:00:00Z",
                            "updatedAt": "2026-11-02T00:00:00Z", "repository": {"nameWithOwner": "example-org/app"},
                            "author": {"login": "dev"}, "body": "", "comments": {"nodes": []}})]
                    } else {
                        vec![]
                    };
                    Json(json!({"data": {"search": {"nodes": nodes}}}))
                }
            }),
        );
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", l.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    base
}

fn app_config(dir: &std::path::Path, api: &str) -> GithubAppConfig {
    let p = dir.join("app.pem");
    let body = B64.encode(PK8);
    let lines: Vec<String> = body
        .as_bytes()
        .chunks(64)
        .map(|c| String::from_utf8(c.to_vec()).unwrap())
        .collect();
    std::fs::write(
        &p,
        format!(
            "-----BEGIN PRIVATE KEY-----\n{}\n-----END PRIVATE KEY-----\n",
            lines.join("\n")
        ),
    )
    .unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o600)).unwrap();
    }
    toml::from_str(&format!(
            "app_id = 4242\nkey_path = {:?}\napi_base = {api:?}\n[[installation]]\naccount = \"example-org\"\ninstallation_id = 77\n",
            p.display().to_string()
        ))
        .unwrap()
}

fn cfg(api: &str, login: Option<&str>) -> ReviewsConfig {
    toml::from_str::<ReviewsConfig>(&format!(
        "api_url = {api:?}\n{}",
        login
            .map(|l| format!("login = {l:?}\n"))
            .unwrap_or_default()
    ))
    .unwrap()
}

fn app_source(api: &str, teams: &[&str]) -> Source {
    Source {
        api_url: api.into(),
        token_file: String::new(),
        teams: teams.iter().map(|t| t.to_string()).collect(),
        label: None,
        app_account: Some("example-org".into()),
        login: None,
    }
}

// rivet: verifies REQ-PRREVIEW-003
#[test]
fn searches_for_a_login_are_limited_to_the_account_and_never_say_me() {
    let c = cfg("https://api.github.com", None);
    let all: Vec<String> = searches_for(&c, "example-user", Some("example-org"))
        .into_iter()
        .chain(item_searches_for("example-user", Some("example-org")))
        .map(|(_, q)| q)
        .collect();
    assert!(
        all.iter()
            .all(|q| q.contains("user:example-org") && !q.contains("@me")),
        "{all:?}"
    );
    assert!(all
        .iter()
        .any(|q| q.contains("review-requested:example-user")));
    assert!(all.iter().any(|q| q.contains("mentions:example-user")));
    // a personal token still reads as @me, unscoped
    assert!(searches_for(&c, "@me", None)
        .iter()
        .all(|(_, q)| q.contains("@me") || !q.contains("user:")));
}

// rivet: verifies REQ-PRREVIEW-003
#[test]
fn the_app_token_asks_only_for_read_and_refuses_more() {
    let p = queue_permissions(false);
    assert!(
        p.values().all(|v| v == "read")
            && !p.contains_key("members")
            && !p.contains_key("contents")
    );
    assert!(queue_permissions(true).contains_key("members"));
    let mut g = p.clone();
    g.insert("metadata".into(), "read".into());
    assert!(!grants_more(&p, &g), "metadata:read comes with every token");
    g.insert("contents".into(), "read".into());
    assert!(grants_more(&p, &g), "a permission not asked for");
    let mut w = p.clone();
    w.insert("issues".into(), "write".into());
    assert!(grants_more(&p, &w), "write where read was asked");
}

// rivet: verifies REQ-PRREVIEW-003
#[tokio::test]
async fn an_app_source_scans_as_the_configured_login_with_an_installation_token() {
    let seen = Arc::new(Mutex::new(Seen::default()));
    let base = github(seen.clone()).await;
    let dir = tempfile::tempdir().unwrap();
    let app = app_config(dir.path(), &base);
    let http = reqwest::Client::new();
    let c = cfg(&base, Some("example-user"));
    let src = app_source(&base, &[]);
    let (token, login) = source_token(&http, &c, &src, Some(&app), warte::hub::now())
        .await
        .unwrap();
    assert_eq!(login.as_deref(), Some("example-user"));
    let s = scan_as(
        &http,
        &c.for_source(&src),
        &token,
        login.as_deref(),
        src.app_account.as_deref(),
    )
    .await
    .unwrap();
    assert_eq!(s.reviewer, "example-user");
    assert_eq!(s.prs.iter().map(|p| p.number).collect::<Vec<_>>(), [1]);
    assert_eq!(s.items.iter().map(|i| i.number).collect::<Vec<_>>(), [7]);
    let g = seen.lock().unwrap();
    assert_eq!(g.insts, ["77"], "the installation of the source's account");
    assert_eq!(
        g.perms[0],
        json!({"pull_requests": "read", "issues": "read", "checks": "read", "statuses": "read"})
    );
    assert!(
        !g.queries.iter().any(|q| q == "VIEWER"),
        "the bot is never asked who it is"
    );
    assert!(
        g.queries.iter().all(|q| q.contains("user:example-org")),
        "{:?}",
        g.queries
    );
    assert!(g.bearers.iter().all(|b| b == "Bearer ghs_installation"));
}

// rivet: verifies REQ-PRREVIEW-003
#[tokio::test]
async fn an_app_source_refuses_an_overgrant_a_missing_login_and_another_host() {
    let seen = Arc::new(Mutex::new(Seen {
        overgrant: true,
        ..Default::default()
    }));
    let base = github(seen.clone()).await;
    let dir = tempfile::tempdir().unwrap();
    let app = app_config(dir.path(), &base);
    let http = reqwest::Client::new();
    let e = source_token(
        &http,
        &cfg(&base, Some("example-user")),
        &app_source(&base, &[]),
        Some(&app),
        warte::hub::now(),
    )
    .await
    .unwrap_err();
    assert!(e.contains("more than read") && !e.contains("ghs_"), "{e}");
    // with teams the token also asks members:read
    seen.lock().unwrap().overgrant = false;
    source_token(
        &http,
        &cfg(&base, Some("example-user")),
        &app_source(&base, &["example-org/core"]),
        Some(&app),
        warte::hub::now(),
    )
    .await
    .unwrap();
    assert_eq!(
        seen.lock().unwrap().perms.last().unwrap()["members"],
        "read"
    );
    let e = source_token(
        &http,
        &cfg(&base, None),
        &app_source(&base, &[]),
        Some(&app),
        warte::hub::now(),
    )
    .await
    .unwrap_err();
    assert!(e.contains("needs login"), "{e}");
    let e = source_token(
        &http,
        &cfg(&base, Some("x")),
        &app_source("https://ghe.example.test/api/v3", &[]),
        Some(&app),
        warte::hub::now(),
    )
    .await
    .unwrap_err();
    assert!(e.contains("this source on ghe.example.test"), "{e}");
    let e = source_token(
        &http,
        &cfg(&base, Some("x")),
        &app_source(&base, &[]),
        None,
        warte::hub::now(),
    )
    .await
    .unwrap_err();
    assert!(e.contains("needs [github_app]"), "{e}");
}

// rivet: verifies REQ-PRREVIEW-003
#[tokio::test]
async fn below_the_rate_floor_a_scan_is_skipped_before_any_search() {
    use warte::reviews::below_floor;
    assert!(!below_floor(5000, 1000), "exactly 20% left runs");
    assert!(below_floor(5000, 999));
    assert!(below_floor(0, 0), "an unknown limit never runs blind");
    let seen = Arc::new(Mutex::new(Seen {
        low_budget: true,
        ..Default::default()
    }));
    let base = github(seen.clone()).await;
    let dir = tempfile::tempdir().unwrap();
    let app = app_config(dir.path(), &base);
    let http = reqwest::Client::new();
    let c = cfg(&base, Some("example-user"));
    let src = app_source(&base, &[]);
    let (token, login) = source_token(&http, &c, &src, Some(&app), warte::hub::now())
        .await
        .unwrap();
    let e = scan_as(
        &http,
        &c.for_source(&src),
        &token,
        login.as_deref(),
        src.app_account.as_deref(),
    )
    .await
    .unwrap_err();
    assert!(
        e.contains("500 of 5000 left") && e.contains("skipped"),
        "{e}"
    );
    assert!(seen.lock().unwrap().queries.is_empty(), "no search ran");
}
