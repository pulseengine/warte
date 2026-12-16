//! Oracles for signed probe reports (REQ-PROBE-006): an enrolled machine's
//! report lands; a replay, another host's name, a foreign certificate and a
//! changed report are refused.

use warte::probe::{enroll, send};

async fn serve() -> (tempfile::TempDir, String, warte::db::Database) {
    let dir = tempfile::tempdir().unwrap();
    let hub: warte::config::HubConfig = serde_json::from_value(serde_json::json!({
        "udp": "127.0.0.1:0", "allow": ["127.0.0.1"],
        "data_dir": dir.path().join("hub").to_str().unwrap(), "probe_self": false
    }))
    .unwrap();
    let config = warte::config::Config {
        db_path: dir.path().join("state.db"),
        ca_cert_path: dir.path().join("ca.pem"),
        ca_key_path: dir.path().join("ca-key.pem"),
        hub: Some(hub),
        ..Default::default()
    };
    let db = warte::db::Database::connect(&config.db_path).await.unwrap();
    let state = warte::server::build_state(config, db.clone()).unwrap();
    let app = warte::server::build_router(state);
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", l.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    (dir, base, db)
}

async fn enrolled(
    base: &str,
    db: &warte::db::Database,
    host: &str,
    dir: &std::path::Path,
) -> (String, String) {
    let token = enroll::mint(db, host, warte::hub::now()).await.unwrap();
    enroll::enroll(base, &token, host, dir, None).await.unwrap();
    (
        std::fs::read_to_string(dir.join("probe-key.pem")).unwrap(),
        std::fs::read_to_string(dir.join("probe-cert.pem")).unwrap(),
    )
}

fn report(host: &str, taken_at: i64) -> String {
    serde_json::json!({
        "probe_version": "t", "host": host, "taken_at": taken_at, "uptime_s": 1,
        "os": {"name": "macOS 27", "kernel": "27", "arch": "arm64"},
        "cpu": {"ncpu": 10, "load": [0.0, 0.0, 0.0]},
        "memory": {"total_mb": 1, "avail_mb": 1, "swap_total_mb": 0, "swap_used_mb": 0},
        "disks": [], "tools": [], "sessions": []
    })
    .to_string()
}

async fn post(base: &str, body: &send::SignedReport) -> u16 {
    warte::tls::client()
        .post(format!("{base}/api/probe/report"))
        .json(body)
        .send()
        .await
        .unwrap()
        .status()
        .as_u16()
}

async fn hosts(base: &str) -> Vec<String> {
    let v: serde_json::Value = warte::tls::get(format!("{base}/api/machines"))
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    v.as_array()
        .or_else(|| v["machines"].as_array())
        .unwrap()
        .iter()
        .map(|m| m["host"].as_str().unwrap_or_default().to_string())
        .collect()
}

// rivet: verifies REQ-PROBE-006
#[tokio::test]
async fn an_enrolled_machine_reports_and_a_replay_is_refused() {
    let (dir, base, db) = serve().await;
    let (key, cert) = enrolled(&base, &db, "mac.lan", &dir.path().join("p")).await;
    let now = warte::hub::now();
    let r = report("mac.lan", now);
    let body = send::SignedReport {
        sig: send::sign(&key, &r).unwrap(),
        cert: cert.clone(),
        report: r,
    };
    assert_eq!(post(&base, &body).await, 204);
    assert!(hosts(&base).await.iter().any(|h| h == "mac.lan"));
    // the same report again: a replay
    assert_eq!(post(&base, &body).await, 403);
    // a newer one is fine
    let r2 = report("mac.lan", now + 1);
    let b2 = send::SignedReport {
        sig: send::sign(&key, &r2).unwrap(),
        cert,
        report: r2,
    };
    assert_eq!(post(&base, &b2).await, 204);
}

// rivet: verifies REQ-PROBE-006
#[tokio::test]
async fn a_machine_cannot_speak_for_another_or_alter_or_forge() {
    let (dir, base, db) = serve().await;
    let (key, cert) = enrolled(&base, &db, "PowerBook", &dir.path().join("p")).await;
    let now = warte::hub::now();

    // another host's name under PowerBook's certificate
    let r = report("tower-pi", now);
    let b = send::SignedReport {
        sig: send::sign(&key, &r).unwrap(),
        cert: cert.clone(),
        report: r,
    };
    assert_eq!(post(&base, &b).await, 403);

    // the report changed after signing
    let r = report("PowerBook", now);
    let sig = send::sign(&key, &r).unwrap();
    let b = send::SignedReport {
        sig,
        cert: cert.clone(),
        report: r.replace("\"ncpu\":10", "\"ncpu\":99"),
    };
    assert_eq!(post(&base, &b).await, 403);

    // too old
    let r = report("PowerBook", now - send::MAX_SKEW_S - 60);
    let b = send::SignedReport {
        sig: send::sign(&key, &r).unwrap(),
        cert: cert.clone(),
        report: r,
    };
    assert_eq!(post(&base, &b).await, 403);
    // the refusal reason (logged by the ground station) names the sender and
    // how far off its report was
    let ca = std::fs::read(dir.path().join("ca.pem")).unwrap();
    let (_, pem) = x509_parser::pem::parse_x509_pem(&ca).unwrap();
    let e = send::verify(&pem.contents, &b, now)
        .unwrap_err()
        .to_string();
    let skew = format!("taken {}s from now", -send::MAX_SKEW_S - 60);
    assert!(e.contains("host PowerBook") && e.contains(&skew), "{e}");

    // a self-made certificate with the right name, not from warte's CA
    let k = rcgen::KeyPair::generate_for(&rcgen::PKCS_ECDSA_P256_SHA256).unwrap();
    let mut p = rcgen::CertificateParams::new(vec!["PowerBook".into()]).unwrap();
    p.distinguished_name
        .push(rcgen::DnType::CommonName, "PowerBook");
    let forged = p.self_signed(&k).unwrap().pem();
    let r = report("PowerBook", now);
    let b = send::SignedReport {
        sig: send::sign(&k.serialize_pem(), &r).unwrap(),
        cert: forged,
        report: r,
    };
    assert_eq!(post(&base, &b).await, 403);

    assert!(!hosts(&base)
        .await
        .iter()
        .any(|h| h == "PowerBook" || h == "tower-pi"));
}

fn report_v(host: &str, taken_at: i64, version: &str) -> String {
    let mut v: serde_json::Value = serde_json::from_str(&report(host, taken_at)).unwrap();
    v["probe_version"] = version.into();
    v.to_string()
}

async fn machine(base: &str, host: &str) -> serde_json::Value {
    let v: serde_json::Value = warte::tls::get(format!("{base}/api/machines"))
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    v["machines"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["host"] == host)
        .cloned()
        .unwrap()
}

// rivet: verifies REQ-PROBE-013
#[tokio::test]
async fn a_probes_version_and_certificate_end_are_shown_and_published() {
    let (dir, base, db) = serve().await;
    let now = warte::hub::now();
    let (key, cert) = enrolled(&base, &db, "old", &dir.path().join("a")).await;
    let r = report_v("old", now, "1.4.0");
    let body = send::SignedReport {
        sig: send::sign(&key, &r).unwrap(),
        cert,
        report: r,
    };
    assert_eq!(post(&base, &body).await, 204);
    let m = machine(&base, "old").await;
    assert_eq!(m["report"]["probe_version"], "1.4.0");
    let until = m["cert_until"].as_i64().expect("cert_until published");
    let days = warte::probe::enroll::CERT_DAYS as i64 * 86400;
    assert!(
        (until - (now + days)).abs() < 600,
        "cert_until {until} is not now + CERT_DAYS"
    );

    // a version that is not a plain version string is neither published nor drawn
    let (key, cert) = enrolled(&base, &db, "odd", &dir.path().join("b")).await;
    let r = report_v("odd", now, "<b>9</b>");
    let body = send::SignedReport {
        sig: send::sign(&key, &r).unwrap(),
        cert,
        report: r,
    };
    assert_eq!(post(&base, &body).await, 204);
    assert!(machine(&base, "odd").await["report"]["probe_version"].is_null());

    let page = warte::tls::get(format!("{base}/api/dashboard/machines-partial"))
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(
        page.contains(r#"<span class="chip warn" title="behind the ground station's"#)
            && page.contains(">1.4.0</span>"),
        "an older probe is marked: {page}"
    );
    assert!(page.contains(" · cert until "), "certificate end is shown");
    assert!(
        !page.contains("<b>9</b>") && !page.contains("&lt;b&gt;9"),
        "odd version not drawn"
    );
}
