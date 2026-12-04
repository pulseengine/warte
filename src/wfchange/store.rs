//! Workflow change items, approval challenges, claims and the helper's log.

use rand::RngCore;
use sha2::{Digest, Sha256};
use sqlx::SqlitePool;

fn db(_: sqlx::Error) -> String {
    "the database refused the change".into()
}

/// Item states.
pub const SUBMITTED: &str = "submitted";
pub const APPROVED: &str = "approved";
pub const REFUSED: &str = "refused";
pub const PUSHED: &str = "pushed";
pub const MERGED: &str = "merged";
pub const RETURNED: &str = "returned";
/// States that count against the open limits.
pub const OPEN: &[&str] = &[SUBMITTED, APPROVED, PUSHED];

/// Claim lifetime before warte revokes the token itself.
pub const REVOKE_AFTER_S: i64 = 600;
/// GitHub's installation token lifetime.
pub const TOKEN_LIFE_S: i64 = 3600;
/// Approval challenges live this long.
pub const CHALLENGE_S: i64 = 300;
/// An approval this old can no longer be claimed.
pub const APPROVAL_MAX_AGE_S: i64 = 24 * 3600;

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct Item {
    pub id: i64,
    pub agent: String,
    pub repo: String,
    pub base_branch: String,
    pub base_sha: String,
    pub head_sha: String,
    pub bundle_digest: String,
    pub paths: String,
    pub delta: String,
    pub diff: String,
    pub state: String,
    pub reason: Option<String>,
    pub created_at: i64,
    pub approved_at: Option<i64>,
    pub approved_with: Option<String>,
    pub pushed_at: Option<i64>,
    pub pr: Option<i64>,
    pub merged_at: Option<i64>,
}

macro_rules! cols {
    () => {
        "id, agent, repo, base_branch, base_sha, head_sha, bundle_digest, paths, delta, diff, state, reason, created_at, approved_at, approved_with, pushed_at, pr, merged_at"
    };
}

pub struct NewItem<'a> {
    pub agent: &'a str,
    pub repo: &'a str,
    pub base_branch: &'a str,
    pub base_sha: &'a str,
    pub head_sha: &'a str,
    pub bundle: &'a [u8],
    pub paths: &'a str,
    pub delta: &'a str,
    pub diff: &'a str,
}

pub fn digest(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

#[derive(Clone)]
pub struct Store {
    pool: SqlitePool,
}

impl Store {
    pub fn new(pool: SqlitePool) -> Self {
        Store { pool }
    }

    /// (open in the fleet, open for `repo`).
    pub async fn open_counts(&self, repo: &str) -> (usize, usize) {
        let rows: Vec<(String,)> = sqlx::query_as(
            "SELECT repo FROM wf_items WHERE state IN ('submitted','approved','pushed')",
        )
        .fetch_all(&self.pool)
        .await
        .unwrap_or_default();
        let mine = rows
            .iter()
            .filter(|(r,)| r.eq_ignore_ascii_case(repo))
            .count();
        (rows.len(), mine)
    }

    pub async fn insert(&self, n: &NewItem<'_>, now: i64) -> Result<i64, String> {
        let r = sqlx::query(
            "INSERT INTO wf_items (agent, repo, base_branch, base_sha, head_sha, bundle, bundle_digest, paths, delta, diff, state, created_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 'submitted', ?)",
        )
        .bind(n.agent)
        .bind(n.repo)
        .bind(n.base_branch)
        .bind(n.base_sha)
        .bind(n.head_sha)
        .bind(n.bundle)
        .bind(digest(n.bundle))
        .bind(n.paths)
        .bind(n.delta)
        .bind(n.diff)
        .bind(now)
        .execute(&self.pool)
        .await
        .map_err(db)?;
        Ok(r.last_insert_rowid())
    }

    pub async fn get(&self, id: i64) -> Option<Item> {
        sqlx::query_as::<_, Item>(concat!("SELECT ", cols!(), " FROM wf_items WHERE id = ?"))
            .bind(id)
            .fetch_optional(&self.pool)
            .await
            .ok()
            .flatten()
    }

    pub async fn bundle(&self, id: i64) -> Option<Vec<u8>> {
        sqlx::query_as::<_, (Vec<u8>,)>("SELECT bundle FROM wf_items WHERE id = ?")
            .bind(id)
            .fetch_optional(&self.pool)
            .await
            .ok()
            .flatten()
            .map(|(b,)| b)
    }

    /// Items in the given states, oldest first.
    pub async fn in_states(&self, states: &[&str]) -> Vec<Item> {
        let all: Vec<Item> = sqlx::query_as::<_, Item>(concat!(
            "SELECT ",
            cols!(),
            " FROM wf_items ORDER BY id DESC LIMIT 500"
        ))
        .fetch_all(&self.pool)
        .await
        .unwrap_or_default();
        let mut v: Vec<Item> = all
            .into_iter()
            .filter(|i| states.contains(&i.state.as_str()))
            .collect();
        v.reverse();
        v
    }

    /// Moves an item from `from` to `to` only if it is still in `from`.
    pub async fn transition(&self, id: i64, from: &str, to: &str, reason: Option<&str>) -> bool {
        sqlx::query("UPDATE wf_items SET state = ?, reason = COALESCE(?, reason) WHERE id = ? AND state = ?")
            .bind(to)
            .bind(reason)
            .bind(id)
            .bind(from)
            .execute(&self.pool)
            .await
            .map(|r| r.rows_affected() == 1)
            .unwrap_or(false)
    }

    pub async fn approve(&self, id: i64, with: &str, now: i64) -> bool {
        sqlx::query("UPDATE wf_items SET state = 'approved', approved_at = ?, approved_with = ? WHERE id = ? AND state = 'submitted'")
            .bind(now)
            .bind(with)
            .bind(id)
            .execute(&self.pool)
            .await
            .map(|r| r.rows_affected() == 1)
            .unwrap_or(false)
    }

    pub async fn pushed(&self, id: i64, pr: Option<i64>, now: i64) -> bool {
        sqlx::query("UPDATE wf_items SET state = 'pushed', pushed_at = ?, pr = COALESCE(?, pr) WHERE id = ? AND state = 'approved'")
            .bind(now)
            .bind(pr)
            .bind(id)
            .execute(&self.pool)
            .await
            .map(|r| r.rows_affected() == 1)
            .unwrap_or(false)
    }

    pub async fn set_pr(&self, id: i64, pr: i64) {
        let _ = sqlx::query("UPDATE wf_items SET pr = ? WHERE id = ?")
            .bind(pr)
            .bind(id)
            .execute(&self.pool)
            .await;
    }

    pub async fn merged(&self, id: i64, now: i64) -> bool {
        sqlx::query(
            "UPDATE wf_items SET state = 'merged', merged_at = ? WHERE id = ? AND state = 'pushed'",
        )
        .bind(now)
        .bind(id)
        .execute(&self.pool)
        .await
        .map(|r| r.rows_affected() == 1)
        .unwrap_or(false)
    }

    /// A new single-use challenge bound to the item's head and bundle digest.
    pub async fn challenge(&self, item: &Item, now: i64) -> Result<Vec<u8>, String> {
        let mut c = [0u8; 32];
        rand::thread_rng().fill_bytes(&mut c);
        sqlx::query("INSERT INTO wf_challenges (challenge, item, head_sha, bundle_digest, expires_at) VALUES (?, ?, ?, ?, ?)")
            .bind(hex(&c))
            .bind(item.id)
            .bind(&item.head_sha)
            .bind(&item.bundle_digest)
            .bind(now + CHALLENGE_S)
            .execute(&self.pool)
            .await
            .map_err(db)?;
        Ok(c.to_vec())
    }

    /// Takes a challenge once: (item, head, digest) when unused and unexpired.
    pub async fn take_challenge(&self, c: &[u8], now: i64) -> Option<(i64, String, String)> {
        let row: Option<(i64, String, String)> = sqlx::query_as(
            "UPDATE wf_challenges SET used = 1 WHERE challenge = ? AND used = 0 AND expires_at > ? RETURNING item, head_sha, bundle_digest",
        )
        .bind(hex(c))
        .bind(now)
        .fetch_optional(&self.pool)
        .await
        .ok()
        .flatten();
        row
    }

    pub async fn counter(&self, cred: &str) -> u32 {
        sqlx::query_as::<_, (i64,)>("SELECT count FROM wf_credentials WHERE id = ?")
            .bind(cred)
            .fetch_optional(&self.pool)
            .await
            .ok()
            .flatten()
            .map(|(c,)| u32::try_from(c).unwrap_or(0))
            .unwrap_or(0)
    }

    pub async fn set_counter(&self, cred: &str, count: u32) {
        let _ = sqlx::query("INSERT INTO wf_credentials (id, count) VALUES (?, ?) ON CONFLICT(id) DO UPDATE SET count = excluded.count")
            .bind(cred)
            .bind(i64::from(count))
            .execute(&self.pool)
            .await;
    }

    /// Records a claim; false when this step of the item was claimed before.
    pub async fn claim(&self, item: i64, step: &str, now: i64) -> bool {
        sqlx::query("INSERT INTO wf_claims (item, step, minted_at) VALUES (?, ?, ?)")
            .bind(item)
            .bind(step)
            .bind(now)
            .execute(&self.pool)
            .await
            .is_ok()
    }

    pub async fn revoked(&self, item: i64, step: &str, by: &str, now: i64) {
        let _ = sqlx::query("UPDATE wf_claims SET revoked_at = ?, revoked_by = ? WHERE item = ? AND step = ? AND revoked_by IS NULL")
            .bind(now)
            .bind(by)
            .bind(item)
            .bind(step)
            .execute(&self.pool)
            .await;
    }

    /// Claims inside the token's hour whose revocation nobody confirmed and
    /// that raised no alarm yet: (item, step, minted_at).
    pub async fn unconfirmed(&self, now: i64) -> Vec<(i64, String, i64)> {
        sqlx::query_as(
            "SELECT item, step, minted_at FROM wf_claims WHERE revoked_by IS NULL AND alarmed = 0 AND minted_at > ?",
        )
        .bind(now - TOKEN_LIFE_S)
        .fetch_all(&self.pool)
        .await
        .unwrap_or_default()
    }

    /// Claims whose token may still be live: (item, step, minted_at).
    pub async fn live_claims(&self, now: i64) -> Vec<(i64, String, i64)> {
        sqlx::query_as("SELECT item, step, minted_at FROM wf_claims WHERE minted_at > ?")
            .bind(now - TOKEN_LIFE_S)
            .fetch_all(&self.pool)
            .await
            .unwrap_or_default()
    }

    pub async fn mark_alarmed(&self, item: i64, step: &str) {
        let _ = sqlx::query("UPDATE wf_claims SET alarmed = 1 WHERE item = ? AND step = ?")
            .bind(item)
            .bind(step)
            .execute(&self.pool)
            .await;
    }

    /// The newest hash of the helper's log, or 64 zeros.
    pub async fn log_head(&self) -> String {
        sqlx::query_as::<_, (String,)>("SELECT hash FROM wf_log ORDER BY seq DESC LIMIT 1")
            .fetch_optional(&self.pool)
            .await
            .ok()
            .flatten()
            .map(|(h,)| h)
            .unwrap_or_else(|| "0".repeat(64))
    }

    /// Appends records that must extend the current head: each hash is
    /// sha256(prev_hash || record). Refuses the whole batch otherwise.
    pub async fn append_log(
        &self,
        item: i64,
        records: &[(String, String)],
        now: i64,
    ) -> Result<(), String> {
        let mut tx = self.pool.begin().await.map_err(db)?;
        let mut prev: String =
            sqlx::query_as::<_, (String,)>("SELECT hash FROM wf_log ORDER BY seq DESC LIMIT 1")
                .fetch_optional(&mut *tx)
                .await
                .map_err(db)?
                .map(|(h,)| h)
                .unwrap_or_else(|| "0".repeat(64));
        for (record, hash) in records {
            if chain(&prev, record) != *hash {
                return Err("the log does not extend warte's anchor".into());
            }
            sqlx::query(
                "INSERT INTO wf_log (item, prev_hash, hash, record, at) VALUES (?, ?, ?, ?, ?)",
            )
            .bind(item)
            .bind(&prev)
            .bind(hash)
            .bind(record)
            .bind(now)
            .execute(&mut *tx)
            .await
            .map_err(db)?;
            prev = hash.clone();
        }
        tx.commit().await.map_err(db)
    }

    /// A critical security finding raised by warte itself, shown in the night
    /// glance and as a P1 chore like any host's.
    pub async fn alarm(&self, rule: &str, subject: &str, now: i64) {
        let at = chrono::DateTime::from_timestamp(now, 0)
            .unwrap_or_default()
            .to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
        let _ = sqlx::query(
            "INSERT INTO security_findings (host, source, rule, subject, severity, first_seen, last_seen, count) VALUES ('warte', 'other', ?, ?, 'critical', ?, ?, 1) ON CONFLICT(host, source, rule, subject) DO UPDATE SET last_seen = excluded.last_seen, count = count + 1",
        )
        .bind(rule)
        .bind(subject)
        .bind(&at)
        .bind(&at)
        .execute(&self.pool)
        .await;
        tracing::error!(rule, subject, "workflow push alarm");
    }
}

/// The log chain: sha256 over the previous hash and the record, hex.
pub fn chain(prev: &str, record: &str) -> String {
    let mut h = Sha256::new();
    h.update(prev.as_bytes());
    h.update(record.as_bytes());
    hex(&h.finalize())
}
