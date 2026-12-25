//! A released migration is never edited: sqlx checksums the whole file and
//! refuses to start on a database that applied a different checksum. v1.6.23
//! edited a comment in 005 and did not start on a deployed database (REQ-STORE-003).

use sha2::{Digest, Sha384};
use warte::db::{Database, RELEASED_MIGRATIONS};

static MIGRATOR: sqlx::migrate::Migrator = sqlx::migrate!("./migrations");

// rivet: verifies REQ-STORE-003
#[test]
fn released_migrations_are_never_edited() {
    // fail closed: a ledger that stops early checks nothing after it
    assert!(RELEASED_MIGRATIONS.len() >= 26, "the ledger lost entries");
    let last = RELEASED_MIGRATIONS.iter().map(|m| m.0).max().unwrap();
    for (version, file, want) in RELEASED_MIGRATIONS {
        let path = format!("{}/migrations/{file}", env!("CARGO_MANIFEST_DIR"));
        let bytes = std::fs::read(&path).unwrap_or_else(|e| panic!("{file}: {e}"));
        assert_eq!(
            hex::encode(Sha384::digest(&bytes)),
            *want,
            "{file} was edited after release; restore it and put the change in a new migration"
        );
        let m = MIGRATOR
            .iter()
            .find(|m| m.version == *version)
            .unwrap_or_else(|| panic!("migration {version} is gone"));
        assert_eq!(hex::encode(&m.checksum), *want, "sqlx's checksum of {file}");
    }
    // a migration not in the ledger is new, so it comes after every released one
    for m in MIGRATOR.iter() {
        if !RELEASED_MIGRATIONS.iter().any(|r| r.0 == m.version) {
            assert!(
                m.version > last,
                "migration {} is new but not last",
                m.version
            );
        }
    }
}

// rivet: verifies REQ-STORE-003
#[tokio::test]
async fn a_database_from_an_earlier_release_still_opens() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("state.db");
    let db = Database::connect(&path).await.unwrap();
    // record the checksums the released binaries wrote, as a deployed database has them
    for (version, _, sum) in RELEASED_MIGRATIONS {
        sqlx::query("UPDATE _sqlx_migrations SET checksum = ? WHERE version = ?")
            .bind(hex::decode(sum).unwrap())
            .bind(version)
            .execute(db.pool())
            .await
            .unwrap();
    }
    db.pool().close().await;
    Database::connect(&path)
        .await
        .expect("this build must start on a database an earlier release migrated");

    // negative control: a database that recorded another checksum is refused
    let db = Database::connect(&path).await.unwrap();
    sqlx::query("UPDATE _sqlx_migrations SET checksum = x'00' WHERE version = 5")
        .execute(db.pool())
        .await
        .unwrap();
    db.pool().close().await;
    let err = Database::connect(&path).await.err().expect("refused");
    assert!(format!("{err:#}").contains("modified"), "{err:#}");
}

// rivet: verifies REQ-STORE-004
#[tokio::test]
async fn the_database_reports_the_newest_migration_it_applied() {
    let dir = tempfile::tempdir().unwrap();
    let db = Database::connect(&dir.path().join("state.db"))
        .await
        .unwrap();
    let newest = MIGRATOR.iter().map(|m| m.version).max().unwrap();
    assert!(newest >= 23, "the migrator lost files");
    assert_eq!(db.schema_version().await, Some(newest));
    // negative control: a failed newest migration is not reported as applied
    sqlx::query("UPDATE _sqlx_migrations SET success = 0 WHERE version = ?")
        .bind(newest)
        .execute(db.pool())
        .await
        .unwrap();
    assert_eq!(db.schema_version().await, Some(newest - 1));
}

// rivet: verifies REQ-STORE-005
#[test]
fn a_migration_listed_for_going_back_only_creates_what_is_missing() {
    for v in warte::db::STEP_BACK {
        let m = MIGRATOR.iter().find(|m| m.version == *v).unwrap();
        let sql: String = m
            .sql
            .as_str()
            .lines()
            .filter(|l| !l.trim_start().starts_with("--"))
            .collect::<Vec<_>>()
            .join("\n");
        let mut seen = 0;
        for line in sql
            .lines()
            .filter(|l| !l.starts_with([' ', ')']) && !l.is_empty())
        {
            let ok = ["TABLE", "INDEX", "TRIGGER"]
                .iter()
                .any(|k| line.starts_with(&format!("CREATE {k} IF NOT EXISTS ")));
            assert!(ok, "{v}: {line}");
            seen += 1;
        }
        assert!(seen > 0, "{v}: nothing was checked");
    }
}

fn schema_back(config: &std::path::Path, to: &str) -> (i32, String) {
    let o = std::process::Command::new(env!("CARGO_BIN_EXE_warte"))
        .args([
            "--config",
            config.to_str().unwrap(),
            "schema-back",
            "--to",
            to,
        ])
        .output()
        .unwrap();
    let text = [o.stdout, o.stderr].concat();
    (
        o.status.code().unwrap(),
        String::from_utf8_lossy(&text).into_owned(),
    )
}

// rivet: verifies REQ-STORE-005
#[tokio::test]
async fn an_older_version_starts_again_after_schema_back_and_nothing_is_lost() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("state.db");
    let config = dir.path().join("warte.toml");
    // this listener stands for a running warte
    let running = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let bind = running.local_addr().unwrap();
    std::fs::write(&config, format!("bind = \"{bind}\"\ndb_path = {path:?}\n")).unwrap();
    // an older version: the same files up to migration 028
    let files = dir.path().join("older");
    std::fs::create_dir(&files).unwrap();
    for f in std::fs::read_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/migrations")).unwrap() {
        let f = f.unwrap();
        if f.file_name().to_str().unwrap() < "029" {
            std::fs::copy(f.path(), files.join(f.file_name())).unwrap();
        }
    }
    let older = sqlx::migrate::Migrator::new(files.as_path()).await.unwrap();
    let note = |pool: sqlx::SqlitePool| async move {
        sqlx::query_scalar::<_, String>("SELECT lines FROM day_notes")
            .fetch_all(&pool)
            .await
            .unwrap()
    };

    let db = Database::connect(&path).await.unwrap();
    sqlx::query("INSERT INTO day_notes (lines, valid_h, at) VALUES ('[\"kept\"]', 36, 1)")
        .execute(db.pool())
        .await
        .unwrap();
    assert!(
        older.run(db.pool()).await.is_err(),
        "why the command exists"
    );
    db.pool().close().await;

    let (code, out) = schema_back(&config, "28");
    assert!(
        code == 1 && out.contains("stop warte first"),
        "{code} {out}"
    );
    drop(running);
    // 028 is not one an older version can live with
    let (code, out) = schema_back(&config, "27");
    assert!(
        code == 1 && out.contains("028") && out.contains("backup"),
        "{code} {out}"
    );
    let (code, out) = schema_back(&config, "28");
    assert!(code == 0 && out.contains("029"), "{code} {out}");
    let pool = sqlx::SqlitePool::connect(&format!("sqlite://{}", path.display()))
        .await
        .unwrap();
    older.run(&pool).await.expect("the older version starts");
    sqlx::query(
        "INSERT INTO security_findings (host, source, rule, subject, severity, first_seen, \
         last_seen, count) VALUES ('h', 'other', 'r', 'stored meanwhile', 'critical', 'a', 'a', 1)",
    )
    .execute(&pool)
    .await
    .unwrap();
    pool.close().await;
    let (code, out) = schema_back(&config, "28");
    assert!(code == 0 && out.contains("nothing to do"), "{code} {out}");

    // and the newer one again: the note and what was stored meanwhile are there
    let db = Database::connect(&path)
        .await
        .expect("the newer version starts");
    assert_eq!(note(db.pool().clone()).await, ["[\"kept\"]"]);
    let (n,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM security_findings")
        .fetch_one(db.pool())
        .await
        .unwrap();
    assert_eq!(n, 1);
    let changed = sqlx::query("UPDATE day_notes SET lines = '[]'")
        .execute(db.pool())
        .await;
    assert!(changed.is_err(), "its guard is in force");

    // a wrong path is an error, not a new empty database
    std::fs::write(
        &config,
        format!("bind = \"{bind}\"\ndb_path = \"/nonexistent/state.db\"\n"),
    )
    .unwrap();
    assert_eq!(schema_back(&config, "28").0, 1);
}

// rivet: verifies REQ-STORE-006
#[tokio::test]
async fn rows_of_one_kind_are_read_newest_first_without_a_sort() {
    let dir = tempfile::tempdir().unwrap();
    let db = Database::connect(&dir.path().join("state.db"))
        .await
        .unwrap();
    let plan = |order: &'static str| {
        let sql = format!(
            "EXPLAIN QUERY PLAN SELECT agent_id, content FROM agent_data \
             WHERE data_type = 'notice.v1' ORDER BY {order} DESC"
        );
        let pool = db.pool().clone();
        async move {
            sqlx::query_as::<_, (i64, i64, i64, String)>(sqlx::AssertSqlSafe(sql))
                .fetch_all(&pool)
                .await
                .unwrap()
                .into_iter()
                .map(|r| r.3)
                .collect::<Vec<_>>()
                .join("\n")
        }
    };
    // negative control: an order no index holds is sorted
    let sorted = plan("content").await;
    assert!(sorted.contains("TEMP B-TREE"), "{sorted}");
    let p = plan("captured_at").await;
    assert!(!p.contains("TEMP B-TREE"), "{p}");
}
