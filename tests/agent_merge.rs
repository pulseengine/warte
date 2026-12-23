//! REQ-API-008: concurrent registrations of one name make one agent row, and
//! `warte agents merge` folds an existing duplicate into the row that keeps
//! the name, moving its data rows instead of deleting them.

use std::process::{Command, Output};
use warte::agent::{AgentRegistry, RegisterRequest};

fn req(name: &str) -> RegisterRequest {
    RegisterRequest {
        name: name.into(),
        repo: Some("example-repo".into()),
        identity_type: "token".into(),
        public_key: "k".into(),
    }
}

fn merge(cfg: &std::path::Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_warte"))
        .arg("--config")
        .arg(cfg)
        .args(["agents", "merge"])
        .args(args)
        .output()
        .unwrap()
}

fn err(o: &Output) -> String {
    String::from_utf8_lossy(&o.stderr).into_owned()
}

async fn setup() -> (tempfile::TempDir, std::path::PathBuf, sqlx::SqlitePool) {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("state.db");
    let cfg = dir.path().join("warte.toml");
    std::fs::write(
        &cfg,
        format!(
            "db_path = {:?}\nca_cert_path = {:?}\nca_key_path = {:?}\n",
            db_path,
            dir.path().join("ca.pem"),
            dir.path().join("ca-key.pem")
        ),
    )
    .unwrap();
    let db = warte::db::Database::connect(&db_path).await.unwrap();
    let pool = db.pool().clone();
    (dir, cfg, pool)
}

async fn rows_named(pool: &sqlx::SqlitePool, name: &str) -> i64 {
    let (n,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM agents WHERE name = ?")
        .bind(name)
        .fetch_one(pool)
        .await
        .unwrap();
    n
}

async fn data_of(pool: &sqlx::SqlitePool, id: &str) -> i64 {
    let (n,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM agent_data WHERE agent_id = ?")
        .bind(id)
        .fetch_one(pool)
        .await
        .unwrap();
    n
}

// rivet: verifies REQ-API-008
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn concurrent_registrations_of_one_name_make_one_row() {
    let (_dir, _cfg, pool) = setup().await;
    for round in 0..5 {
        let name = format!("race-{round}");
        let mut tasks = Vec::new();
        for _ in 0..8 {
            let reg = AgentRegistry::new(pool.clone(), "i1".into());
            let r = req(&name);
            tasks.push(tokio::spawn(async move { reg.register(r).await }));
        }
        let mut ids = Vec::new();
        for t in tasks {
            ids.push(t.await.unwrap().unwrap().agent_id);
        }
        assert_eq!(rows_named(&pool, &name).await, 1, "round {round}");
        ids.dedup();
        assert_eq!(ids.len(), 1, "every caller gets the one row: {ids:?}");
    }
}

// rivet: verifies REQ-API-008
#[tokio::test]
async fn merge_moves_the_data_and_removes_only_the_duplicate_row() {
    let (dir, cfg, pool) = setup().await;
    let reg = AgentRegistry::new(pool.clone(), "i1".into());
    let keep = reg.register(req("dup")).await.unwrap().agent_id;
    // duplicates as the racy registration made them, plus another name
    for (id, name) in [("dup-2", "dup"), ("dup-3", "dup"), ("other", "other")] {
        sqlx::query(
            "INSERT INTO agents (id, name, identity_type, public_key, access_rights, \
             health_status, instance_id, created_at, updated_at) \
             VALUES (?, ?, 'token', x'6b', '[]', 'unknown', 'i0', '2026-11-01T00:00:00Z', '2026-11-01T00:00:00Z')",
        )
        .bind(id)
        .bind(name)
        .execute(&pool)
        .await
        .unwrap();
    }
    for (row, agent) in [
        ("d1", "dup-2"),
        ("d2", "dup-2"),
        ("d3", "dup-2"),
        ("d4", keep.as_str()),
    ] {
        sqlx::query(
            "INSERT INTO agent_data (id, agent_id, data_type, content, instance_id) \
             VALUES (?, ?, 'owner-action.v1', '{}', 'i0')",
        )
        .bind(row)
        .bind(agent)
        .execute(&pool)
        .await
        .unwrap();
    }
    sqlx::query(
        "INSERT INTO access_policies (id, agent_id, resource, action, granted_by) \
         VALUES ('p1', 'dup-3', 'artifacts', 'download', 't')",
    )
    .execute(&pool)
    .await
    .unwrap();

    let o = merge(
        &cfg,
        &[
            "dup-2",
            "--into",
            &keep,
            "--reason",
            "duplicate from a register race",
        ],
    );
    assert_eq!(o.status.code(), Some(0), "{}", err(&o));
    assert!(String::from_utf8_lossy(&o.stdout).contains("3 data row(s) moved"));
    assert_eq!(data_of(&pool, &keep).await, 4, "no data row is lost");
    assert_eq!(data_of(&pool, "dup-2").await, 0);
    assert_eq!(
        rows_named(&pool, "dup").await,
        2,
        "only dup-2's agent row went"
    );
    let log = std::fs::read_to_string(dir.path().join("agents-removed.jsonl")).unwrap();
    assert!(
        log.contains("\"id\":\"dup-2\"")
            && log.contains(&format!("\"merged_into\":\"{keep}\""))
            && log.contains("\"data_rows_moved\":3")
            && log.contains("register race"),
        "{log}"
    );

    // planted refusals: each leaves both rows as they were
    let refused = |o: &Output, want: &str| {
        assert_eq!(o.status.code(), Some(1), "{want}");
        assert!(err(o).contains(want), "{} / {want}", err(o));
    };
    refused(
        &merge(&cfg, &["dup-3", "--into", &keep, "--reason", "x"]),
        "revoke them first",
    );
    refused(
        &merge(&cfg, &["other", "--into", &keep, "--reason", "x"]),
        "only rows of one name merge",
    );
    refused(
        &merge(&cfg, &[&keep, "--into", &keep, "--reason", "x"]),
        "cannot be merged into itself",
    );
    refused(
        &merge(&cfg, &["no-such", "--into", &keep, "--reason", "x"]),
        "no agent no-such",
    );
    refused(
        &merge(&cfg, &["dup-3", "--into", "no-such", "--reason", "x"]),
        "no agent no-such",
    );
    for bad in ["", "two\nlines"] {
        assert_eq!(
            merge(&cfg, &["dup-3", "--into", &keep, "--reason", bad])
                .status
                .code(),
            Some(1)
        );
    }
    assert_eq!(rows_named(&pool, "dup").await, 2);
    assert_eq!(rows_named(&pool, "other").await, 1);
    assert_eq!(data_of(&pool, &keep).await, 4);
}
