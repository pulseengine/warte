//! Lanes and findings in warte's database (migration 021).

use super::{clean_streak, shadow_ids, Action, Ended, FindingStatus, LanesConfig, Report, Status};
use serde::Serialize;
use serde_json::{json, Value};
use sqlx::SqlitePool;

#[derive(Clone)]
pub struct Store {
    pool: SqlitePool,
    /// `[lanes] shadow_lanes`: the lanes whose findings block nothing.
    shadow: u32,
}

/// One lane.
#[derive(Debug, Clone, Serialize, PartialEq, sqlx::FromRow)]
pub struct Lane {
    pub id: i64,
    pub repo: String,
    pub pr: i64,
    pub head_sha: String,
    pub head_ref: String,
    pub base_ref: String,
    pub status: String,
    pub created_at: i64,
    pub started_at: Option<i64>,
    pub ended_at: Option<i64>,
    pub model: Option<String>,
    pub tokens: Option<i64>,
    pub minutes: Option<i64>,
}

macro_rules! lane_cols {
    () => {
        "id, repo, pr, head_sha, head_ref, base_ref, status, created_at, started_at, ended_at, model, tokens, minutes"
    };
}

/// One finding, every field. Callers decide what a reader may see.
#[derive(Debug, Clone, Serialize, PartialEq, sqlx::FromRow)]
pub struct Finding {
    pub id: i64,
    pub lane_id: i64,
    pub repo: String,
    pub severity: String,
    pub class: String,
    pub summary: String,
    pub repro: String,
    pub confidential: bool,
    pub status: String,
    pub created_at: i64,
    pub accepted_at: Option<i64>,
    pub fix_commit: Option<String>,
    pub fix_test: Option<String>,
    pub red_run: Option<i64>,
    pub green_run: Option<i64>,
    pub fixed_at: Option<i64>,
    pub reopened: i64,
    /// Whether it holds the repository's releases now.
    #[sqlx(skip)]
    pub blocking: bool,
}

macro_rules! finding_cols {
    () => {
        "id, lane_id, repo, severity, class, summary, repro, confidential, status, created_at, accepted_at, fix_commit, fix_test, red_run, green_run, fixed_at, reopened"
    };
}

impl Finding {
    /// The finding as anyone signed in but the owner may see it: a
    /// confidential one keeps its id, repository, severity and state only.
    pub fn public_view(&self) -> Value {
        if self.confidential {
            json!({
                "id": self.id, "lane_id": self.lane_id, "repo": self.repo,
                "severity": self.severity, "status": self.status,
                "confidential": true, "reopened": self.reopened, "blocking": self.blocking,
            })
        } else {
            serde_json::to_value(self).unwrap_or(Value::Null)
        }
    }
}

/// Why a store change was refused.
#[derive(Debug, PartialEq, Eq)]
pub enum Refused {
    NotFound,
    /// Not in a state that allows it; the text says which.
    Conflict(String),
    Db,
}

fn db(_: sqlx::Error) -> Refused {
    Refused::Db
}

/// What a report changed.
#[derive(Debug, Default, Serialize, PartialEq)]
pub struct Reported {
    pub status: String,
    pub findings: Vec<i64>,
    pub reopened: Vec<i64>,
}

impl Store {
    pub fn new(pool: SqlitePool, shadow_lanes: u32) -> Self {
        Self {
            pool,
            shadow: shadow_lanes,
        }
    }

    // ---------- candidates ----------

    /// Whether warte has read this head's files already.
    pub async fn head_checked(&self, repo: &str, head: &str) -> bool {
        sqlx::query_as::<_, (i64,)>("SELECT 1 FROM lane_heads WHERE repo = ? AND head_sha = ?")
            .bind(repo)
            .bind(head)
            .fetch_optional(&self.pool)
            .await
            .ok()
            .flatten()
            .is_some()
    }

    /// File checks made in the hour before `now`, fleet-wide.
    pub async fn checks_last_hour(&self, now: i64) -> u32 {
        sqlx::query_as::<_, (i64,)>("SELECT COUNT(*) FROM lane_heads WHERE checked_at > ?")
            .bind(now - 3600)
            .fetch_one(&self.pool)
            .await
            .map(|(n,)| n.max(0) as u32)
            .unwrap_or(u32::MAX)
    }

    /// Record a head as checked, before its files are read: it counts
    /// against the hourly cap and is never read again, also when the read
    /// fails. Err when it could not be recorded: then it is not read.
    pub async fn record_check(
        &self,
        repo: &str,
        head: &str,
        pr: i64,
        now: i64,
    ) -> Result<(), sqlx::Error> {
        let r = sqlx::query(
            "INSERT OR IGNORE INTO lane_heads (repo, head_sha, pr, bump, checked_at) VALUES (?, ?, ?, 0, ?)",
        )
        .bind(repo)
        .bind(head)
        .bind(pr)
        .bind(now)
        .execute(&self.pool)
        .await?;
        if r.rows_affected() == 1 {
            Ok(())
        } else {
            Err(sqlx::Error::RowNotFound)
        }
    }

    /// What the read found.
    pub async fn set_bump(&self, repo: &str, head: &str, bump: bool) {
        let _ = sqlx::query("UPDATE lane_heads SET bump = ? WHERE repo = ? AND head_sha = ?")
            .bind(bump as i64)
            .bind(repo)
            .bind(head)
            .execute(&self.pool)
            .await;
    }

    /// Count one verification of a fix against the fleet-wide hourly limit
    /// ([`super::MAX_FIX_CHECKS_PER_HOUR`]), before any GitHub call. Err with
    /// the seconds to wait when the hour's attempts are used up, or when the
    /// count cannot be read (it fails closed).
    pub async fn fix_attempt(&self, now: i64) -> Result<(), i64> {
        let rows: Vec<(i64,)> =
            sqlx::query_as("SELECT at FROM lane_fix_checks WHERE at > ? ORDER BY at")
                .bind(now - 3600)
                .fetch_all(&self.pool)
                .await
                .map_err(|_| 60)?;
        if rows.len() as u32 >= super::MAX_FIX_CHECKS_PER_HOUR {
            let oldest = rows.first().map(|r| r.0).unwrap_or(now);
            return Err((oldest + 3600 - now).max(1));
        }
        sqlx::query("INSERT INTO lane_fix_checks (at) VALUES (?)")
            .bind(now)
            .execute(&self.pool)
            .await
            .map_err(|_| 60)?;
        Ok(())
    }

    /// The lanes of one pull request, newest first.
    pub async fn lanes_of_pr(&self, repo: &str, pr: i64) -> Vec<Lane> {
        sqlx::query_as::<_, Lane>(concat!(
            "SELECT ",
            lane_cols!(),
            " FROM lanes WHERE repo = ? AND pr = ? ORDER BY id DESC"
        ))
        .bind(repo)
        .bind(pr)
        .fetch_all(&self.pool)
        .await
        .unwrap_or_default()
    }

    /// The candidates skipped in a row since the repository's last lane that
    /// was queued or ran.
    pub async fn skipped_since_run(&self, repo: &str) -> u32 {
        let rows: Vec<(String,)> = sqlx::query_as(
            "SELECT status FROM lanes WHERE repo = ? AND status != 'withdrawn' ORDER BY id DESC",
        )
        .bind(repo)
        .fetch_all(&self.pool)
        .await
        .unwrap_or_default();
        rows.iter().take_while(|(s,)| s == "skipped").count() as u32
    }

    /// The repository's clean streak (see [`super::clean_streak`]).
    pub async fn streak(&self, repo: &str) -> u32 {
        let rows: Vec<(i64, String, i64)> = sqlx::query_as(
            "SELECT id, status, ended_at FROM lanes WHERE repo = ? AND status IN ('done', 'capped', 'read-only') AND ended_at IS NOT NULL ORDER BY ended_at DESC, id DESC",
        )
        .bind(repo)
        .fetch_all(&self.pool)
        .await
        .unwrap_or_default();
        let accepted: Vec<(i64, Option<i64>, Option<i64>)> = sqlx::query_as(
            "SELECT lane_id, reopened_lane, accepted_at FROM lane_findings WHERE repo = ? AND accepted_at IS NOT NULL",
        )
        .bind(repo)
        .fetch_all(&self.pool)
        .await
        .unwrap_or_default();
        let last_accept = accepted.iter().filter_map(|a| a.2).max();
        let ended: Vec<Ended> = rows
            .iter()
            .filter_map(|(id, st, at)| {
                Some(Ended {
                    status: Status::parse(st)?,
                    ended_at: *at,
                    accepted: accepted.iter().any(|(l, r, _)| l == id || *r == Some(*id)),
                })
            })
            .collect();
        clean_streak(&ended, last_accept)
    }

    /// A new lane for a candidate, queued or skipped by the cadence; its id.
    #[allow(clippy::too_many_arguments)]
    pub async fn insert_lane(
        &self,
        repo: &str,
        pr: i64,
        head: &str,
        head_ref: &str,
        base_ref: &str,
        status: Status,
        now: i64,
    ) -> Option<i64> {
        let r = sqlx::query(
            "INSERT INTO lanes (repo, pr, head_sha, head_ref, base_ref, status, created_at, ended_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(repo)
        .bind(pr)
        .bind(head)
        .bind(head_ref)
        .bind(base_ref)
        .bind(status.as_str())
        .bind(now)
        .bind((status == Status::Skipped).then_some(now))
        .execute(&self.pool)
        .await
        .ok()?;
        Some(r.last_insert_rowid())
    }

    /// A new head on a pull request whose lane has not started: the lane
    /// moves to it, or is withdrawn when the new head is no candidate.
    pub async fn move_queued(&self, id: i64, head: Option<(&str, &str)>, now: i64) -> bool {
        let r = match head {
            Some((sha, head_ref)) => {
                sqlx::query("UPDATE lanes SET head_sha = ?, head_ref = ? WHERE id = ? AND status = 'queued'")
                    .bind(sha)
                    .bind(head_ref)
                    .bind(id)
                    .execute(&self.pool)
                    .await
            }
            None => {
                sqlx::query("UPDATE lanes SET status = 'withdrawn', ended_at = ? WHERE id = ? AND status = 'queued'")
                    .bind(now)
                    .bind(id)
                    .execute(&self.pool)
                    .await
            }
        };
        r.is_ok_and(|r| r.rows_affected() == 1)
    }

    // ---------- the runner ----------

    pub async fn get(&self, id: i64) -> Option<Lane> {
        sqlx::query_as::<_, Lane>(concat!("SELECT ", lane_cols!(), " FROM lanes WHERE id = ?"))
            .bind(id)
            .fetch_optional(&self.pool)
            .await
            .ok()
            .flatten()
    }

    pub async fn running(&self) -> Option<Lane> {
        sqlx::query_as::<_, Lane>(concat!(
            "SELECT ",
            lane_cols!(),
            " FROM lanes WHERE status = 'running' ORDER BY id LIMIT 1"
        ))
        .fetch_optional(&self.pool)
        .await
        .ok()
        .flatten()
    }

    /// Queued lanes, oldest first.
    pub async fn queued(&self) -> Vec<Lane> {
        sqlx::query_as::<_, Lane>(concat!(
            "SELECT ",
            lane_cols!(),
            " FROM lanes WHERE status = 'queued' ORDER BY id LIMIT 200"
        ))
        .fetch_all(&self.pool)
        .await
        .unwrap_or_default()
    }

    /// Lanes running past `max_minutes` + 5 become capped; how many.
    pub async fn sweep(&self, cfg: &LanesConfig, now: i64) -> u64 {
        let limit = now - (i64::from(cfg.max_minutes) + super::GRACE_MIN) * 60;
        sqlx::query(
            "UPDATE lanes SET status = 'capped', ended_at = ? WHERE status = 'running' AND started_at < ?",
        )
        .bind(now)
        .bind(limit)
        .execute(&self.pool)
        .await
        .map(|r| r.rows_affected())
        .unwrap_or(0)
    }

    pub async fn polled(&self, now: i64) {
        let _ = sqlx::query(
            "INSERT INTO lanes_runner (id, last_poll) VALUES (1, ?) ON CONFLICT(id) DO UPDATE SET last_poll = excluded.last_poll",
        )
        .bind(now)
        .execute(&self.pool)
        .await;
    }

    pub async fn last_poll(&self) -> Option<i64> {
        sqlx::query_as::<_, (i64,)>("SELECT last_poll FROM lanes_runner WHERE id = 1")
            .fetch_optional(&self.pool)
            .await
            .ok()
            .flatten()
            .map(|(t,)| t)
    }

    /// Mark a queued lane running; refused while another runs.
    pub async fn start(&self, id: i64, now: i64) -> Result<Lane, Refused> {
        let l = self.get(id).await.ok_or(Refused::NotFound)?;
        if l.status != "queued" {
            return Err(Refused::Conflict(format!(
                "the lane is {}, not queued",
                l.status
            )));
        }
        if let Some(r) = self.running().await {
            return Err(Refused::Conflict(format!("lane {} is running", r.id)));
        }
        let r = sqlx::query(
            "UPDATE lanes SET status = 'running', started_at = ? WHERE id = ? AND status = 'queued' AND NOT EXISTS (SELECT 1 FROM lanes WHERE status = 'running')",
        )
        .bind(now)
        .bind(id)
        .execute(&self.pool)
        .await
        .map_err(db)?;
        if r.rows_affected() != 1 {
            return Err(Refused::Conflict("the lane changed meanwhile".into()));
        }
        self.get(id).await.ok_or(Refused::NotFound)
    }

    /// The repository's findings marked fixed since its last started lane
    /// (other than `except`), for the next lane to probe again.
    pub async fn fixed_since_last_lane(&self, repo: &str, except: i64) -> Vec<Finding> {
        let last: Option<(Option<i64>,)> = sqlx::query_as(
            "SELECT MAX(started_at) FROM lanes WHERE repo = ? AND id != ? AND started_at IS NOT NULL",
        )
        .bind(repo)
        .bind(except)
        .fetch_optional(&self.pool)
        .await
        .ok()
        .flatten();
        let since = last.and_then(|(t,)| t).unwrap_or(i64::MIN);
        sqlx::query_as::<_, Finding>(concat!(
            "SELECT ",
            finding_cols!(),
            " FROM lane_findings WHERE repo = ? AND status = 'fixed' AND fixed_at >= ? ORDER BY id"
        ))
        .bind(repo)
        .bind(since)
        .fetch_all(&self.pool)
        .await
        .unwrap_or_default()
    }

    /// End a running lane with its report, once. A lane warte capped for
    /// running too long still takes its report; it stays capped.
    pub async fn report(
        &self,
        id: i64,
        r: &Report,
        cfg: &LanesConfig,
        now: i64,
    ) -> Result<Reported, Refused> {
        // The update is conditional on the status just read: if the sweep
        // capped the lane in between, it is read again and stays capped.
        let mut attempt = 0;
        let (l, status, mut tx) = loop {
            let l = self.get(id).await.ok_or(Refused::NotFound)?;
            let reported: (i64,) = sqlx::query_as("SELECT reported FROM lanes WHERE id = ?")
                .bind(id)
                .fetch_one(&self.pool)
                .await
                .map_err(db)?;
            if reported.0 != 0 {
                return Err(Refused::Conflict("the lane has its report already".into()));
            }
            let status = match l.status.as_str() {
                // the wall clock is warte's: past max_minutes since start the
                // lane is capped, whatever the runner says it used
                "running" if overran(&l, cfg, now) => Status::Capped,
                "running" => r.outcome(cfg),
                "capped" => Status::Capped,
                s => return Err(Refused::Conflict(format!("the lane is {s}, not running"))),
            };
            let mut tx = self.pool.begin().await.map_err(db)?;
            let u = sqlx::query(
                "UPDATE lanes SET status = ?, ended_at = COALESCE(ended_at, ?), reported = 1, model = ?, tokens = ?, minutes = ?, executions = ? WHERE id = ? AND reported = 0 AND status = ?",
            )
            .bind(status.as_str())
            .bind(now)
            .bind(&r.model)
            .bind(r.tokens.min(i64::MAX as u64) as i64)
            .bind(i64::from(r.minutes))
            .bind(serde_json::to_string(&r.executions).unwrap_or_default())
            .bind(id)
            .bind(&l.status)
            .execute(&mut *tx)
            .await
            .map_err(db)?;
            if u.rows_affected() == 1 {
                break (l, status, tx);
            }
            drop(tx);
            attempt += 1;
            if attempt >= 3 {
                return Err(Refused::Conflict("the lane changed meanwhile".into()));
            }
        };
        let mut out = Reported {
            status: status.as_str().into(),
            ..Default::default()
        };
        for f in &r.findings {
            let (class, summary) = (f.class.trim(), f.summary.trim());
            let again: Option<(i64,)> = sqlx::query_as(
                "SELECT id FROM lane_findings WHERE repo = ? AND class = ? AND summary = ? AND status = 'fixed' ORDER BY id LIMIT 1",
            )
            .bind(&l.repo)
            .bind(class)
            .bind(summary)
            .fetch_optional(&mut *tx)
            .await
            .map_err(db)?;
            if let Some((fid,)) = again {
                reopen(&mut tx, fid, id, now).await?;
                out.reopened.push(fid);
                continue;
            }
            let ins = sqlx::query(
                "INSERT INTO lane_findings (lane_id, repo, severity, class, summary, repro, confidential, status, created_at) VALUES (?, ?, ?, ?, ?, ?, ?, 'open', ?)",
            )
            .bind(id)
            .bind(&l.repo)
            .bind(f.severity.as_str())
            .bind(class)
            .bind(summary)
            .bind(&f.repro)
            .bind(f.confidential as i64)
            .bind(now)
            .execute(&mut *tx)
            .await
            .map_err(db)?;
            out.findings.push(ins.last_insert_rowid());
        }
        for c in r.rechecks.iter().filter(|c| !c.red_then_green) {
            let hit: Option<(i64,)> = sqlx::query_as(
                "SELECT id FROM lane_findings WHERE id = ? AND repo = ? AND status = 'fixed'",
            )
            .bind(c.finding_id)
            .bind(&l.repo)
            .fetch_optional(&mut *tx)
            .await
            .map_err(db)?;
            if hit.is_some() && !out.reopened.contains(&c.finding_id) {
                reopen(&mut tx, c.finding_id, id, now).await?;
                out.reopened.push(c.finding_id);
            }
        }
        tx.commit().await.map_err(db)?;
        Ok(out)
    }

    // ---------- findings ----------

    pub async fn finding(&self, id: i64) -> Option<Finding> {
        let f = sqlx::query_as::<_, Finding>(concat!(
            "SELECT ",
            finding_cols!(),
            " FROM lane_findings WHERE id = ?"
        ))
        .bind(id)
        .fetch_optional(&self.pool)
        .await
        .ok()
        .flatten()?;
        let mut v = vec![f];
        self.mark_blocking(&mut v).await;
        v.pop()
    }

    /// Findings of these repositories (all when None), newest first.
    pub async fn findings(&self, repos: Option<&[String]>, limit: i64) -> Vec<Finding> {
        let all: Vec<Finding> = sqlx::query_as::<_, Finding>(concat!(
            "SELECT ",
            finding_cols!(),
            " FROM lane_findings ORDER BY id DESC LIMIT ?"
        ))
        .bind(limit)
        .fetch_all(&self.pool)
        .await
        .unwrap_or_default()
        .into_iter()
        .filter(|f| repos.is_none_or(|rs| rs.contains(&f.repo)))
        .collect();
        let mut all = all;
        self.mark_blocking(&mut all).await;
        all
    }

    /// Per repository, what its lanes cost and found (REQ-LANE-006): lanes
    /// run (ended done, capped or read-only), the tokens they reported,
    /// findings accepted (and not rejected since), reopened after fixed, and
    /// the clean streak. Sorted by repository.
    pub async fn repo_stats(&self) -> Vec<super::views::RepoStats> {
        let lanes: Vec<(String, i64, i64)> = sqlx::query_as(
            "SELECT repo, COUNT(*), COALESCE(SUM(tokens), 0) FROM lanes WHERE status IN ('done', 'capped', 'read-only') GROUP BY repo ORDER BY repo",
        )
        .fetch_all(&self.pool)
        .await
        .unwrap_or_default();
        let found: Vec<(String, i64, i64)> = sqlx::query_as(
            "SELECT repo, SUM(CASE WHEN accepted_at IS NOT NULL AND status != 'rejected' THEN 1 ELSE 0 END), COALESCE(SUM(reopened), 0) FROM lane_findings GROUP BY repo",
        )
        .fetch_all(&self.pool)
        .await
        .unwrap_or_default();
        let mut out = vec![];
        for (repo, n, tokens) in lanes {
            let (accepted, reopened) = found
                .iter()
                .find(|f| f.0 == repo)
                .map(|f| (f.1, f.2))
                .unwrap_or((0, 0));
            let streak = self.streak(&repo).await;
            out.push(super::views::RepoStats {
                repo,
                lanes: n,
                tokens,
                accepted,
                reopened,
                streak,
            });
        }
        out
    }

    /// The fleet's numbers for the 4-week kill criteria (REQ-LANE-007).
    /// None when they cannot be read.
    pub async fn totals(&self, since: i64) -> Option<super::kill::Totals> {
        // the clock starts at the first lane to end in any state
        let (first_end,): (Option<i64>,) = sqlx::query_as(
            "SELECT MIN(ended_at) FROM lanes WHERE status IN ('done', 'capped', 'read-only') AND ended_at IS NOT NULL",
        )
        .fetch_one(&self.pool)
        .await
        .ok()?;
        // the numbers are the rolling 4 weeks: lanes that ended since
        // `since`, findings accepted or rejected since `since`
        let (lanes,): (Option<i64>,) = sqlx::query_as(
            "SELECT SUM(CASE WHEN status IN ('done', 'capped') THEN 1 ELSE 0 END) FROM lanes WHERE ended_at IS NOT NULL AND ended_at >= ?",
        )
        .bind(since)
        .fetch_one(&self.pool)
        .await
        .ok()?;
        let (accepted,): (Option<i64>,) = sqlx::query_as(
            "SELECT COUNT(*) FROM lane_findings WHERE accepted_at IS NOT NULL AND accepted_at >= ? AND status != 'rejected'",
        )
        .bind(since)
        .fetch_one(&self.pool)
        .await
        .ok()?;
        let (rejected,): (Option<i64>,) = sqlx::query_as(
            "SELECT COUNT(*) FROM lane_findings f WHERE f.status = 'rejected' AND EXISTS (SELECT 1 FROM lane_finding_events e WHERE e.finding_id = f.id AND e.to_status = 'rejected' AND e.at >= ?)",
        )
        .bind(since)
        .fetch_one(&self.pool)
        .await
        .ok()?;
        Some(super::kill::Totals {
            lanes: lanes.unwrap_or(0),
            accepted: accepted.unwrap_or(0),
            rejected: rejected.unwrap_or(0),
            first_end,
        })
    }

    /// Record that the kill flag of `window` was posted; false when it was
    /// already (or the record failed): then nothing is posted.
    pub async fn claim_kill_window(&self, window: i64, now: i64) -> bool {
        sqlx::query("INSERT OR IGNORE INTO lane_kill_flags (period, posted_at) VALUES (?, ?)")
            .bind(window)
            .bind(now)
            .execute(&self.pool)
            .await
            .is_ok_and(|r| r.rows_affected() == 1)
    }

    /// The lanes, newest first.
    pub async fn lanes(&self, limit: i64) -> Vec<Lane> {
        sqlx::query_as::<_, Lane>(concat!(
            "SELECT ",
            lane_cols!(),
            " FROM lanes ORDER BY id DESC LIMIT ?"
        ))
        .bind(limit)
        .fetch_all(&self.pool)
        .await
        .unwrap_or_default()
    }

    /// The shadow lanes of `repo`.
    async fn shadow_of(&self, repo: &str, shadow: u32) -> Result<Vec<i64>, sqlx::Error> {
        let rows: Vec<(i64, String)> = sqlx::query_as(
            "SELECT id, status FROM lanes WHERE repo = ? AND status IN ('done', 'capped', 'read-only') AND ended_at IS NOT NULL ORDER BY ended_at, id",
        )
        .bind(repo)
        .fetch_all(&self.pool)
        .await?;
        let ended: Vec<(i64, Status)> = rows
            .into_iter()
            .filter_map(|(id, s)| Some((id, Status::parse(&s)?)))
            .collect();
        Ok(shadow_ids(&ended, shadow))
    }

    async fn mark_blocking(&self, fs: &mut [Finding]) {
        let shadow = self.shadow;
        // None: the shadow lanes could not be read; the finding counts as
        // blocking (fail closed)
        let mut cache: std::collections::HashMap<String, Option<Vec<i64>>> = Default::default();
        for f in fs.iter_mut() {
            let st = FindingStatus::parse(&f.status).unwrap_or(FindingStatus::Open);
            if st != FindingStatus::Accepted || f.severity != "high" {
                continue;
            }
            if !cache.contains_key(&f.repo) {
                let s = self.shadow_of(&f.repo, shadow).await.ok();
                cache.insert(f.repo.clone(), s);
            }
            let in_shadow = cache[&f.repo]
                .as_ref()
                .is_some_and(|s| s.contains(&f.lane_id));
            f.blocking = super::blocks(st, &f.severity, in_shadow);
        }
    }

    /// Does `repo` hold its releases: an accepted high finding from a lane
    /// past the shadow? `repo` is a normalised owner/name ([`super::norm_repo`])
    /// or a bare lowercase name that matches any account's repository of that
    /// name (as admission names repositories). A database error holds the
    /// release: it fails closed.
    pub async fn release_blocked(&self, repo: &str) -> bool {
        let rows: Vec<(String, i64)> = match sqlx::query_as(
            "SELECT repo, lane_id FROM lane_findings WHERE status = 'accepted' AND severity = 'high'",
        )
        .fetch_all(&self.pool)
        .await
        {
            Ok(r) => r,
            Err(e) => {
                tracing::warn!(error = %e, "lanes: release check failed; holding");
                return true;
            }
        };
        for (r, lane) in rows {
            let same = if repo.contains('/') {
                r == repo
            } else {
                r.rsplit('/').next() == Some(repo)
            };
            if !same {
                continue;
            }
            match self.shadow_of(&r, self.shadow).await {
                Ok(s) if s.contains(&lane) => {}
                Ok(_) => return true,
                Err(e) => {
                    tracing::warn!(error = %e, "lanes: release check failed; holding");
                    return true;
                }
            }
        }
        false
    }

    /// Move a finding by `action`; `fixed` carries its verified evidence.
    pub async fn transition(
        &self,
        id: i64,
        action: Action,
        by: &str,
        evidence: Option<&super::Evidence>,
        now: i64,
    ) -> Result<Finding, Refused> {
        let f = self.finding(id).await.ok_or(Refused::NotFound)?;
        let from = FindingStatus::parse(&f.status).ok_or(Refused::Db)?;
        let to = action
            .next(from)
            .ok_or_else(|| Refused::Conflict(format!("the finding is {}", from.as_str())))?;
        let mut tx = self.pool.begin().await.map_err(db)?;
        let r = match (action, evidence) {
            (Action::Fixed, Some(e)) => sqlx::query(
                "UPDATE lane_findings SET status = ?, fix_commit = ?, fix_test = ?, red_run = ?, green_run = ?, fixed_at = ? WHERE id = ? AND status = ?",
            )
            .bind(to.as_str())
            .bind(e.commit.to_ascii_lowercase())
            .bind(&e.test)
            .bind(e.red_run.min(i64::MAX as u64) as i64)
            .bind(e.green_run.min(i64::MAX as u64) as i64)
            .bind(now)
            .bind(id)
            .bind(from.as_str()),
            (Action::Fixed, None) => return Err(Refused::Conflict("fixed needs its evidence".into())),
            (Action::Accept, _) => sqlx::query(
                "UPDATE lane_findings SET status = ?, accepted_at = ? WHERE id = ? AND status = ?",
            )
            .bind(to.as_str())
            .bind(now)
            .bind(id)
            .bind(from.as_str()),
            _ => sqlx::query("UPDATE lane_findings SET status = ? WHERE id = ? AND status = ?")
                .bind(to.as_str())
                .bind(id)
                .bind(from.as_str()),
        }
        .execute(&mut *tx)
        .await
        .map_err(db)?;
        if r.rows_affected() != 1 {
            return Err(Refused::Conflict("the finding changed meanwhile".into()));
        }
        event(&mut tx, id, from.as_str(), to.as_str(), by, now).await?;
        tx.commit().await.map_err(db)?;
        self.finding(id).await.ok_or(Refused::NotFound)
    }

    /// Every change of one finding, oldest first: (at, from, to, by).
    pub async fn events(&self, id: i64) -> Vec<(i64, String, String, String)> {
        sqlx::query_as(
            "SELECT at, from_status, to_status, by FROM lane_finding_events WHERE finding_id = ? ORDER BY rowid",
        )
        .bind(id)
        .fetch_all(&self.pool)
        .await
        .unwrap_or_default()
    }
}

async fn event(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    id: i64,
    from: &str,
    to: &str,
    by: &str,
    now: i64,
) -> Result<(), Refused> {
    sqlx::query(
        "INSERT INTO lane_finding_events (finding_id, at, from_status, to_status, by) VALUES (?, ?, ?, ?, ?)",
    )
    .bind(id)
    .bind(now)
    .bind(from)
    .bind(to)
    .bind(by)
    .execute(&mut **tx)
    .await
    .map_err(db)?;
    Ok(())
}

/// A fixed finding found again: accepted again, it blocks again and counts
/// as reopened after fixed.
async fn reopen(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    id: i64,
    lane: i64,
    now: i64,
) -> Result<(), Refused> {
    sqlx::query(
        "UPDATE lane_findings SET status = 'accepted', accepted_at = ?, reopened = reopened + 1, reopened_lane = ? WHERE id = ? AND status = 'fixed'",
    )
    .bind(now)
    .bind(lane)
    .bind(id)
    .execute(&mut **tx)
    .await
    .map_err(db)?;
    event(tx, id, "fixed", "accepted", &format!("lane {lane}"), now).await
}

/// Has a running lane run past `max_minutes` by warte's clock?
fn overran(l: &Lane, cfg: &LanesConfig, now: i64) -> bool {
    l.started_at
        .is_some_and(|s| now - s > i64::from(cfg.max_minutes) * 60)
}
