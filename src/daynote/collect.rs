//! One place for the way back (REQ-DAYNOTE-004): per agent the goal it last
//! read, its next release as rivet counts it, and its answer of the newest
//! round. What is old, unread or missing is said, never left out.

use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;
use std::collections::BTreeSet;

/// A reported release older than this is marked old, and the agent is asked
/// for it again at its next start.
pub const RELEASE_OLD_S: i64 = 7 * 86_400;
/// In rivet, the title of the one artifact of a release with this tag is the
/// project's own goal sentence for it.
pub const GOAL_TAG: &str = "release-goal";
/// Unchanged numbers are stored again only after this long.
const SAME_S: i64 = 86_400;

/// What `warte agent next-release` sends: a release as `rivet release list`
/// counts it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReleaseIn {
    pub release: String,
    /// Both without the goal itself, which rivet counts as an item.
    pub ready: i64,
    pub total: i64,
    /// The project's own goal sentence, from rivet; None when it has none.
    #[serde(default)]
    pub goal: Option<String>,
    /// rivet has the goal as verified or accepted.
    #[serde(default)]
    pub goal_reached: bool,
}

impl ReleaseIn {
    pub fn check(&self) -> Result<ReleaseIn, String> {
        if self.ready < 0 || self.ready > self.total {
            return Err("ready: 0 up to total".into());
        }
        Ok(ReleaseIn {
            release: super::line("release", &self.release, 60)?,
            goal: match &self.goal {
                Some(g) => Some(super::line("goal", g, super::LINE_MAX)?),
                None => None,
            },
            ..*self
        })
    }

    /// Take the goal out of the numbers and show it on its own. `tagged` is
    /// `rivet list` of this release's artifacts with [`GOAL_TAG`], whatever
    /// their type; `status` is `rivet release status`, whose open items say
    /// whether rivet counted the goal as ready, by each project's own rule.
    /// The text says why the goal is missing, if it is.
    pub fn split_goal(&mut self, tagged: &str, status: &str) -> Result<Option<String>, String> {
        #[derive(Deserialize)]
        struct Artifact {
            id: String,
            #[serde(default)]
            title: String,
            #[serde(default)]
            status: Option<String>,
        }
        #[derive(Deserialize)]
        struct Tagged {
            artifacts: Vec<Artifact>,
        }
        #[derive(Deserialize)]
        struct Status {
            not_verified: Vec<Artifact>,
            /// Items of linked projects: `rivet list` names them too, the
            /// numbers do not count them.
            #[serde(default)]
            external: Vec<Artifact>,
        }
        let bad = |e: serde_json::Error| format!("rivet's answer did not parse: {e}");
        let mut goals = serde_json::from_str::<Tagged>(tagged)
            .map_err(bad)?
            .artifacts;
        let open = serde_json::from_str::<Status>(status).map_err(bad)?;
        goals.retain(|g| !open.external.iter().any(|e| e.id == g.id));
        let is_open = |g: &&Artifact| open.not_verified.iter().any(|o| o.id == g.id);
        self.total -= goals.len() as i64;
        self.ready -= goals.iter().filter(|g| !is_open(g)).count() as i64;
        let why = match goals.as_slice() {
            [g] => {
                self.goal = Some(g.title.clone());
                self.goal_reached =
                    matches!(g.status.as_deref(), Some("verified") | Some("accepted"));
                None
            }
            [] => Some(format!(
                "no artifact of this release has the tag {GOAL_TAG}"
            )),
            more => Some(format!(
                "{} artifacts of this release have the tag {GOAL_TAG}; one is allowed",
                more.len()
            )),
        };
        *self = self.check()?;
        Ok(why)
    }

    /// The entry `name` of `rivet release list --format json`.
    pub fn from_rivet(json: &str, name: &str) -> Result<ReleaseIn, String> {
        #[derive(Deserialize)]
        struct Entry {
            release: String,
            ready: i64,
            total: i64,
            cuttable: bool,
        }
        #[derive(Deserialize)]
        struct List {
            releases: Vec<Entry>,
        }
        let l: List =
            serde_json::from_str(json).map_err(|e| format!("rivet's answer did not parse: {e}"))?;
        if let Some(e) = l.releases.iter().find(|e| e.release == name) {
            return ReleaseIn {
                release: e.release.clone(),
                ready: e.ready,
                total: e.total,
                goal: None,
                goal_reached: false,
            }
            .check();
        }
        let open: Vec<&str> = l
            .releases
            .iter()
            .filter(|e| !e.cuttable)
            .map(|e| e.release.as_str())
            .collect();
        Err(format!(
            "rivet knows no release {name} here; not finished: {}",
            if open.is_empty() {
                "none".into()
            } else {
                open.join(", ")
            }
        ))
    }
}

/// How the goal an agent last read compares with the one in force.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum GoalState {
    /// No goal is in force, so there is nothing to read.
    NoGoal,
    Current,
    /// It read another version.
    Old,
    Unread,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AnswerState {
    NotAsked,
    Answered,
    Missing,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Release {
    pub release: String,
    pub ready: i64,
    pub total: i64,
    /// The project's own goal sentence for it; None: missing.
    pub goal: Option<String>,
    pub goal_reached: bool,
    pub at: i64,
    pub old: bool,
}

impl Release {
    /// Everything in it is ready, the goal too: cut it, or name the next one.
    pub fn done(&self) -> bool {
        self.total > 0 && self.ready >= self.total && self.goal_reached
    }

    /// Only the last step before the tag is missing: confirming the goal.
    pub fn only_goal_open(&self) -> bool {
        self.total > 0 && self.ready >= self.total && self.goal.is_some() && !self.goal_reached
    }

    /// The goal is the last step before the tag, so it cannot come first.
    pub fn reached_too_early(&self) -> bool {
        self.goal_reached && self.ready < self.total
    }

    fn needs_a_look(&self) -> bool {
        self.old || self.done() || self.total < 1 || self.goal.is_none() || self.reached_too_early()
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Row {
    pub agent: String,
    pub goal: GoalState,
    /// The version in force.
    pub goal_now: Option<i64>,
    /// The version it last read, and when it read it first.
    pub goal_version: Option<i64>,
    pub goal_read_at: Option<i64>,
    /// None: it reported none.
    pub next_release: Option<Release>,
    pub answer: AnswerState,
    pub answered_at: Option<i64>,
}

impl Row {
    pub fn needs_a_look(&self) -> bool {
        matches!(self.goal, GoalState::Old | GoalState::Unread)
            || self.next_release.as_ref().is_none_or(Release::needs_a_look)
            || self.answer == AnswerState::Missing
    }
}

/// Keep which goal version `agent` printed; a row only for a change.
pub async fn seen(pool: &SqlitePool, agent: &str, goal: i64, now: i64) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO day_reads (agent, goal, at) SELECT ?1, ?2, ?3 WHERE ?2 IS NOT (SELECT goal FROM day_reads WHERE agent = ?1 ORDER BY id DESC LIMIT 1)",
    )
    .bind(agent)
    .bind(goal)
    .bind(now)
    .execute(pool)
    .await?;
    Ok(())
}

/// Changes of its release one agent may report a day; no row is ever deleted.
pub const REPORTS_MAX: i64 = 20;

/// Keep a reported release; the same numbers again only once a day. False
/// when the agent already had [`REPORTS_MAX`] rows in a day.
pub async fn report(
    pool: &SqlitePool,
    agent: &str,
    r: &ReleaseIn,
    now: i64,
) -> Result<bool, sqlx::Error> {
    let kept = sqlx::query(
        "INSERT INTO day_releases (agent, release, ready, total, at, goal, goal_reached) SELECT ?1, ?2, ?3, ?4, ?5, ?7, ?8 \
         WHERE NOT EXISTS (SELECT 1 FROM day_releases WHERE agent = ?1 AND release = ?2 \
         AND ready = ?3 AND total = ?4 AND goal IS ?7 AND goal_reached = ?8 AND at > ?5 - ?6 \
         AND id = (SELECT MAX(id) FROM day_releases WHERE agent = ?1)) \
         AND (SELECT COUNT(*) FROM day_releases WHERE agent = ?1 AND at > ?5 - 86400) < ?9",
    )
    .bind(agent)
    .bind(&r.release)
    .bind(r.ready)
    .bind(r.total)
    .bind(now)
    .bind(SAME_S)
    .bind(&r.goal)
    .bind(r.goal_reached)
    .bind(REPORTS_MAX)
    .execute(pool)
    .await?;
    if kept.rows_affected() == 1 {
        return Ok(true);
    }
    let n: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM day_releases WHERE agent = ? AND at > ?")
        .bind(agent)
        .bind(now - 86_400)
        .fetch_one(pool)
        .await?;
    Ok(n < REPORTS_MAX)
}

/// The goal version `agent` printed last, and when.
pub async fn last_read(pool: &SqlitePool, agent: &str) -> Result<Option<(i64, i64)>, sqlx::Error> {
    sqlx::query_as("SELECT goal, at FROM day_reads WHERE agent = ? ORDER BY id DESC LIMIT 1")
        .bind(agent)
        .fetch_optional(pool)
        .await
}

pub async fn newest_release(
    pool: &SqlitePool,
    agent: &str,
    now: i64,
) -> Result<Option<Release>, sqlx::Error> {
    let r: Option<(String, i64, i64, Option<String>, bool, i64)> = sqlx::query_as(
        "SELECT release, ready, total, goal, goal_reached, at FROM day_releases WHERE agent = ? ORDER BY id DESC LIMIT 1",
    )
    .bind(agent)
    .fetch_optional(pool)
    .await?;
    Ok(
        r.map(|(release, ready, total, goal, goal_reached, at)| Release {
            release,
            ready,
            total,
            goal,
            goal_reached,
            at,
            old: now - at >= RELEASE_OLD_S,
        }),
    )
}

/// One row per agent that gave a sign of life in the last 7 days or was asked
/// in the newest round, those that need a look first.
pub async fn rows(pool: &SqlitePool, now: i64) -> Result<Vec<Row>, sqlx::Error> {
    let since = chrono::DateTime::from_timestamp(now - super::ALIVE_S, 0)
        .unwrap_or_default()
        .to_rfc3339();
    let mut names: BTreeSet<String> =
        sqlx::query_scalar("SELECT name FROM agents WHERE last_heartbeat >= ?")
            .bind(since)
            .fetch_all(pool)
            .await?
            .into_iter()
            .collect();
    names.remove(crate::alerts::AGENT);
    let round = super::rounds(pool, i64::MAX, 1).await?.into_iter().next();
    let given = match &round {
        Some(r) => super::answers(pool, r.round).await?,
        None => vec![],
    };
    names.extend(round.iter().flat_map(|r| r.asked.iter().cloned()));
    let in_force = super::current_goal(pool).await?.map(|g| g.version);
    let mut rows = vec![];
    for agent in names {
        let read = last_read(pool, &agent).await?;
        let goal = match (in_force, read) {
            (None, _) => GoalState::NoGoal,
            (Some(_), None) => GoalState::Unread,
            (Some(g), Some((v, _))) if v == g => GoalState::Current,
            _ => GoalState::Old,
        };
        let answered_at = given.iter().find(|a| a.0 == agent).map(|a| a.2);
        let asked = round.as_ref().is_some_and(|r| r.asked.contains(&agent));
        rows.push(Row {
            goal,
            goal_now: in_force,
            goal_version: read.map(|r| r.0),
            goal_read_at: read.map(|r| r.1),
            next_release: newest_release(pool, &agent, now).await?,
            answer: match (asked, answered_at) {
                (_, Some(_)) => AnswerState::Answered,
                (true, None) => AnswerState::Missing,
                (false, None) => AnswerState::NotAsked,
            },
            answered_at,
            agent,
        });
    }
    rows.sort_by_key(|r| !r.needs_a_look());
    Ok(rows)
}
