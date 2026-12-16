//! Oracle for REQ-HEALTH-UPTIME-001: /api/health reports the server's uptime.

async fn serve() -> (tempfile::TempDir, String) {
    let dir = tempfile::tempdir().unwrap();
    let config = warte::config::Config {
        db_path: dir.path().join("state.db"),
        ca_cert_path: dir.path().join("ca.pem"),
        ca_key_path: dir.path().join("ca-key.pem"),
        ..Default::default()
    };
    let db = warte::db::Database::connect(&config.db_path).await.unwrap();
    let app = warte::server::build_router(warte::server::build_state(config, db).unwrap());
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", l.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    (dir, base)
}

async fn uptime(base: &str) -> u64 {
    let v: serde_json::Value = warte::tls::get(format!("{base}/api/health"))
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    v["uptime_secs"].as_u64().expect("uptime_secs is a number")
}

// rivet: verifies REQ-HEALTH-UPTIME-001
#[tokio::test]
async fn uptime_counts_from_the_start() {
    let (_dir, base) = serve().await;
    let first = uptime(&base).await;
    assert!(first < 60, "a fresh server reports {first}s");
    tokio::time::sleep(std::time::Duration::from_millis(2100)).await;
    let later = uptime(&base).await;
    assert!(later >= first + 2, "{first} then {later}");
}

// rivet: verifies REQ-GHSRC-006
#[tokio::test]
async fn health_reports_the_github_cache_size_and_evictions() {
    let (_dir, base) = serve().await;
    let v: serde_json::Value = warte::tls::get(format!("{base}/api/health"))
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(v["github_cache_bytes"].is_u64(), "{v}");
    assert!(v["github_cache_evictions"].is_u64(), "{v}");
}

// rivet: verifies REQ-MEM-001
#[tokio::test]
async fn health_reports_the_process_memory_and_each_store() {
    let (_dir, base) = serve().await;
    let v: serde_json::Value = warte::tls::get(format!("{base}/api/health"))
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let m = &v["memory"];
    // Linux reports the resident set; elsewhere it is null, never made up
    let p = &m["process"];
    if cfg!(target_os = "linux") {
        assert!(p["rss_kib"].as_u64().unwrap() > 0, "{m}");
        assert!(p["hwm_kib"].as_u64().unwrap() >= p["rss_kib"].as_u64().unwrap());
        assert!(p["anon_kib"].is_u64(), "{m}");
    } else {
        assert!(p.is_null(), "{m}");
    }
    assert!(m["stores"]["github_cache_bytes"].is_u64(), "{m}");
}

// #276: the Health page's rendered time is marked up for local display
#[tokio::test]
async fn the_health_page_marks_its_time_up_for_local_display() {
    let (_dir, base) = serve().await;
    let html = warte::tls::get(format!("{base}/api/dashboard/health-partial"))
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    let at = html.find("<time datetime=\"").expect("a time element");
    let rest = &html[at..];
    assert!(rest.contains("Z\" data-f=\"dts\">"), "{rest}");
    assert!(
        rest[..rest.find("</time>").unwrap()].ends_with(" UTC"),
        "{rest}"
    );
}
