//! SQLite database layer for warte state.

use sqlx::sqlite::{SqlitePool, SqlitePoolOptions};
use std::path::Path;

/// Every released migration and the SHA-384 of its file, as sqlx records it
/// in `_sqlx_migrations`. A released migration is never edited, not even a
/// comment: sqlx refuses to start on a database that applied a different
/// checksum ("migration N was previously applied but has been modified").
/// A change goes into a new migration, appended here once it is released.
pub const RELEASED_MIGRATIONS: &[(i64, &str, &str)] = &[
    (
        1,
        "001_initial.sql",
        "d821568af0c0881642fb0a532c277816b61812d63d306ca6de676a70a5a0961db11aaa0478d9af29fd112068e11144f9",
    ),
    (
        2,
        "002_orset_tombstones.sql",
        "f8332efea301bba1d66bfe47bb61bb7992ffa2fd45eacf827df25dae989b5ad50abc15b545aea85aef5b28bb93d32d00",
    ),
    (
        3,
        "003_wait_history.sql",
        "f8ce967ece36d56c6386ae054b4708aebd87449d1f1012b2d0928aaeabc36b5b0690829ad11a3d36f0f947a83f06a4f4",
    ),
    (
        4,
        "004_ci_jobs.sql",
        "e97c735cc0f0b6407eb6bb4e1bcc3fccd66efdb6f0f9f84739f3d3847fb4fd3aace057544a6d7c7331c5af470efad776",
    ),
    (
        5,
        "005_drop_ci_telemetry.sql",
        "3c2979dce8d383f68f8faed738857445d8d15a75d35c23a1884e3a6d797a5e92458b4b4f153691b658800909eab13ae8",
    ),
    (
        6,
        "006_probe_tokens.sql",
        "6090ff80a43d9467cef882b4e182cb03be6536bbb504e5e243192cc21a4018406e04b9ef9ff53fad76fd0311873c41af",
    ),
    (
        7,
        "007_probe_revocations.sql",
        "748cc63d871ba606d76bff71816d8627dea47662a53b997af9c80c736c9d26cea3b3f2603e7c24683a1681fc3d444e72",
    ),
    (
        8,
        "008_news.sql",
        "e5a3bf41575d7cf4eea4d3062d1db5e0be3e1cba32119beb3e3ee05eb4021aaab25883f070c3442f8ccc6b1cb8b499da",
    ),
    (
        9,
        "009_agent_github.sql",
        "658a4374fec1dc44fdaf7d582072cf7bf198cf5841797947976900838192b13f4ec9dbadec6a38b874a4633721235b9c",
    ),
    (
        10,
        "010_agent_github_workflows.sql",
        "75287af02d197503b12833e1462d045e236222bd311e31d70e8adfa0aa2cd08b4a1441a9cedf28b529756b6f5cf575b3",
    ),
    (
        11,
        "011_attention.sql",
        "6047453a3f9354c8dfbce9d35e65be0639673cf669063a422b5dbc962303d674c39f3dd8131bbb4f1f69219e0f9fce6b",
    ),
    (
        12,
        "012_telemetry_sa.sql",
        "42c4010d255c1c4078ccbc1663f0610b6d0e81a69998f2ec28d08a449825872bea777de11bb3e268df912726870f13ab",
    ),
    (
        13,
        "013_heartbeat_status.sql",
        "caee0cc641c0c968de2167011fa1c187f463935225351b78fa9d7c116ad2be21f5b4e6f034a1d0562bddc9758ff40cfa",
    ),
    (
        14,
        "014_reports.sql",
        "f6b94226dd22e6139203aae7813512f8f7a530c12ae878819082bf71c2e9ec9f3ec77e6c35da41483bd753747c2b5ec3",
    ),
    (
        15,
        "015_security_findings.sql",
        "7879015459b88037962c1867af8ec208a9f21f27a1a17eaf51a8a599234a1c0bc1c4fe5edabb398daa41c8c44e91cc1d",
    ),
    (
        16,
        "016_drop_retired_tables.sql",
        "fd2be635fb10ce24b3c6fe62573fe782019ddfc355a0965780eb9908287129684c8fb23cfe4f4d5ae515fc4b260fc5d2",
    ),
    (
        17,
        "017_alert_triage.sql",
        "a214a7d4469d8f03ddaf33e2f3172bc104a6ce0de70e0645b6e7e159713f326bc698567d8e208da6d1dfae0c1e647d40",
    ),
    (
        18,
        "018_agent_github_read_only.sql",
        "a0bda150bdbd9a60dd1a2c045b2c8638587afd13cc6828e5ef4b0db754e7c988089b558fd827d6d83778f45b59314287",
    ),
    (
        19,
        "019_workflow_changes.sql",
        "c11a7d9324f80bb897dd54795703cd4a7a4983b2aa91588b48afb3a5b73f32eb65c1fc85e2a02954ead91f0e3a7abc17",
    ),
    (
        20,
        "020_queue_done.sql",
        "edf5c4c47e2d5307ae20901fd14d4b18a25bc8d4da9f770bb3b2d5cbfd3b59f8bbf74fbe0c85bcbea33dd83251df0d0b",
    ),
    (
        21,
        "021_lanes.sql",
        "326ab2043582186d5a378a0bcecb11cb922e71009d8c54051088f3a9b3c38e2012598e5c0a2ce5861d0ee1b596f7fb2b",
    ),
    (
        22,
        "022_lanes_kill.sql",
        "7bd897b2c8296b88f9c448709e16f7c4b15a325961d2236f5c21b3cd1f2e2998034067368e1138e4a8dd1e483acca222",
    ),
    (
        23,
        "023_owner_action_state.sql",
        "b660743fd07894f116ea33be3428a10f936707b3d88a1832fdf6ba968915bc22515f358a5c33f77d70022bced08e333a",
    ),
    (
        24,
        "024_agent_github_tokens_dropped.sql",
        "86c960982d41ecebe6f3e26463666a80bfe23d3c82e299a883313095d1183d0418148478826baf3516e4c8126b7248ab",
    ),
    (
        27,
        "027_displays.sql",
        "1de597e1ff701a0f7e51032aca12aae1d1aab49b6eafe82d431dabffd019312445bcec5222cf54fa426e951d9491a6c2",
    ),
    (
        28,
        "028_token_withdrawals.sql",
        "70b1224d993bd7b638be3fd9bec6d79e8a01781b2250330cdd76fdbbb11db5c87471c7a95b26b892f634f55f369eb49d",
    ),
    (
        29,
        "029_day_notes.sql",
        "dee02ceb8b91e1bf62e5f7080557c7d52e56d1770c68ef6beaa9e1cdbe8e6212cbd28d2687de6be25b8026c2e68f2705",
    ),
];

/// The migrations an older version can live with: they only create what is
/// missing, so that version ignores them and they can run a second time.
pub const STEP_BACK: &[i64] = &[29, 30];

/// Let an older version start on this database: forget the migrations after
/// `to` and keep their tables with everything in them (REQ-STORE-005). Returns
/// the forgotten ones. Refused when one of them changed what an older version
/// reads.
pub async fn step_back(path: &Path, to: i64) -> anyhow::Result<Vec<i64>> {
    use sqlx::{sqlite::SqliteConnectOptions, Connection, SqliteConnection};
    let options = SqliteConnectOptions::new()
        .filename(path)
        .create_if_missing(false)
        .busy_timeout(std::time::Duration::from_secs(10));
    let mut c = SqliteConnection::connect_with(&options).await?;
    let after: Vec<i64> = sqlx::query_scalar(
        "SELECT version FROM _sqlx_migrations WHERE version > ? ORDER BY version",
    )
    .bind(to)
    .fetch_all(&mut c)
    .await?;
    if let Some(v) = after.iter().find(|v| !STEP_BACK.contains(v)) {
        anyhow::bail!(
            "migration {v:03} changed what an older version reads; going back behind it needs the backup"
        );
    }
    sqlx::query("DELETE FROM _sqlx_migrations WHERE version > ?")
        .bind(to)
        .execute(&mut c)
        .await?;
    c.close().await?;
    Ok(after)
}

/// Database connection pool.
#[derive(Clone)]
pub struct Database {
    pool: SqlitePool,
}

impl Database {
    /// Connect to the database, creating it if it doesn't exist.
    pub async fn connect(path: &Path) -> anyhow::Result<Self> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }

        let url = format!("sqlite://{}?mode=rwc", path.display());
        let pool = SqlitePoolOptions::new()
            .max_connections(5)
            .connect(&url)
            .await?;

        // Run migrations
        sqlx::migrate!("./migrations").run(&pool).await?;
        Ok(Self { pool })
    }

    /// The newest migration applied to this database, from sqlx's own
    /// record, for rehearsals and upgrade checks.
    pub async fn schema_version(&self) -> Option<i64> {
        sqlx::query_scalar::<_, Option<i64>>(
            "SELECT MAX(version) FROM _sqlx_migrations WHERE success = 1",
        )
        .fetch_one(&self.pool)
        .await
        .ok()
        .flatten()
    }

    /// Get the connection pool.
    pub fn pool(&self) -> &SqlitePool {
        &self.pool
    }
}
