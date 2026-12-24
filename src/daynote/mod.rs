//! The briefing both ways (REQ-DAYNOTE-001..003): the day note and the shared
//! goal go from the owner to every agent, the week answers come back.
//!
//! "Briefing" is the owner's word and the page's; in the code it is the day
//! note, because [`crate::briefing`] is the automatic report.
//!
//! What goes out: whatever the owner wrote, and what the owner said yes to.
//! An agent's note goes out by itself only when `[day_note] without_ok` was
//! on when it was written; an agent's goal never does. The author comes from
//! the sign-in or the token, never from the text. Rows are only added.

pub mod client;
pub mod collect;
pub mod page;
pub mod routes;

use crate::names::Names;
use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;
use std::collections::{BTreeMap, BTreeSet};

pub const LINES_MAX: usize = 5;
pub const LINE_MAX: usize = 200;
pub const ANSWER_MAX: usize = 600;
/// Hours a note is valid after it went out.
pub const VALID_H: i64 = 36;
pub const VALID_H_MAX: i64 = 96;
/// An agent is asked when it gave a sign of life this recently.
pub const ALIVE_S: i64 = 7 * 86_400;
/// A round takes answers this long, or until the next one.
pub const ROUND_S: i64 = 7 * 86_400;
/// The earliest a new round may follow: a day before the old one ends, so a
/// weekly timer never misses by seconds.
pub const ASK_AGAIN_S: i64 = 6 * 86_400;
/// Said when it is too early.
pub const ASKED: &str =
    "asked less than 6 days ago: that round still takes answers, and a new one would close it";
/// Versions of its answers one agent may store in a round.
pub const ANSWERS_MAX: i64 = 10;
/// The inbox item that tells an agent the questions are open.
pub const INBOX_KIND: &str = "week-questions.v1";

/// The four questions, by the field an answer uses.
pub const QUESTIONS: [(&str, &str); 4] = [
    ("closer", "What brought us closer to the goal?"),
    ("next", "What comes next, and why?"),
    ("stop", "What should we stop?"),
    ("wrong", "Where are the owner or the coordinator wrong?"),
];

/// `[day_note]`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DayNoteConfig {
    /// An agent holding `day_note:write` may send the daily lines and ask the
    /// weekly questions without the owner's OK. Off by default. A changed
    /// goal always waits for the owner.
    #[serde(default)]
    pub without_ok: bool,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NoteIn {
    pub lines: Vec<String>,
    #[serde(default)]
    pub valid_h: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GoalIn {
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Answers {
    pub closer: String,
    pub next: String,
    pub stop: String,
    pub wrong: String,
}

/// What the owner sends from the page.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(tag = "do", rename_all = "lowercase", deny_unknown_fields)]
pub enum OwnerIn {
    Note {
        lines: Vec<String>,
        #[serde(default)]
        valid_h: Option<i64>,
    },
    Goal {
        text: String,
    },
    Verdict {
        subject: String,
        version: i64,
        ok: bool,
    },
    Ask {},
}

fn line(what: &str, s: &str, max: usize) -> Result<String, String> {
    let s = s.trim();
    if s.is_empty() {
        return Err(format!("{what}: empty"));
    }
    if s.chars().count() > max {
        return Err(format!("{what}: at most {max} characters"));
    }
    if s.contains(['\n', '\r', '\t']) || warte_check::visible::first_hidden(s).is_some() {
        return Err(format!("{what}: one line of plain text"));
    }
    Ok(s.to_string())
}

impl NoteIn {
    pub fn check(&self) -> Result<(Vec<String>, i64), String> {
        if self.lines.is_empty() || self.lines.len() > LINES_MAX {
            return Err(format!("lines: 1 to {LINES_MAX}"));
        }
        let h = self.valid_h.unwrap_or(VALID_H);
        if !(1..=VALID_H_MAX).contains(&h) {
            return Err(format!("valid_h: 1 to {VALID_H_MAX}"));
        }
        let lines: Result<_, _> = self
            .lines
            .iter()
            .map(|l| line("lines", l, LINE_MAX))
            .collect();
        Ok((lines?, h))
    }
}

impl Answers {
    pub fn get(&self, field: &str) -> &str {
        match field {
            "closer" => &self.closer,
            "next" => &self.next,
            "stop" => &self.stop,
            _ => &self.wrong,
        }
    }

    pub fn check(&self) -> Result<(), String> {
        for (f, _) in QUESTIONS {
            let t = self.get(f);
            if t.trim().is_empty() {
                return Err(format!("{f}: empty; say \"nothing\" if so"));
            }
            if t.chars().count() > ANSWER_MAX {
                return Err(format!("{f}: at most {ANSWER_MAX} characters"));
            }
            if warte_check::visible::first_hidden(t).is_some() {
                return Err(format!("{f}: plain text"));
            }
        }
        Ok(())
    }
}

/// The owner's yes or no.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Verdict {
    pub ok: bool,
    pub at: i64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Note {
    pub version: i64,
    pub lines: Vec<String>,
    pub valid_h: i64,
    /// None: the owner.
    pub by: Option<String>,
    pub at: i64,
    pub without_ok: bool,
    pub verdict: Option<Verdict>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Goal {
    pub version: i64,
    pub text: String,
    pub by: Option<String>,
    pub at: i64,
    pub verdict: Option<Verdict>,
}

/// When something went out: at once from the owner, else with the owner's yes.
fn out(by: &Option<String>, at: i64, verdict: Option<Verdict>) -> Option<i64> {
    match (by, verdict) {
        (None, _) => Some(at),
        (_, Some(v)) if v.ok => Some(v.at),
        _ => None,
    }
}

/// Which agents' names a reader may see. An agent warte does not know, or
/// one of its rows with a repository off the list, is "an agent".
pub struct Authors {
    names: Names,
    repos: BTreeMap<String, Vec<Option<String>>>,
}

impl Authors {
    pub async fn load(pool: &SqlitePool, names: Names) -> Result<Authors, sqlx::Error> {
        let mut repos: BTreeMap<String, Vec<Option<String>>> = BTreeMap::new();
        let rows: Vec<(String, Option<String>)> = sqlx::query_as("SELECT name, repo FROM agents")
            .fetch_all(pool)
            .await?;
        for (name, repo) in rows {
            repos.entry(name).or_default().push(repo);
        }
        Ok(Authors { names, repos })
    }

    pub fn everyone() -> Authors {
        Authors {
            names: Names::All,
            repos: BTreeMap::new(),
        }
    }

    fn name<'a>(&self, agent: &'a str) -> &'a str {
        let shown = matches!(self.names, Names::All)
            || self.repos.get(agent).is_some_and(|rows| {
                rows.iter()
                    .all(|r| self.names.shows_agent(agent, r.as_deref()))
            });
        if shown {
            agent
        } else {
            "an agent"
        }
    }
}

/// The names in `lines` that are in `off`, in lower case. A name counts
/// wherever no letter or digit touches it, so `name.git` and `fix-name` do:
/// one mark too many is better than one missing.
pub fn named<'a>(lines: impl IntoIterator<Item = &'a str>, off: &BTreeSet<String>) -> Vec<String> {
    let lines: Vec<String> = lines.into_iter().map(str::to_ascii_lowercase).collect();
    let alone = |l: &str, name: &str| {
        l.match_indices(name).any(|(at, _)| {
            let before = l[..at].chars().next_back();
            let after = l[at + name.len()..].chars().next();
            ![before, after]
                .iter()
                .flatten()
                .any(char::is_ascii_alphanumeric)
        })
    };
    off.iter()
        .filter(|n| !n.is_empty() && lines.iter().any(|l| alone(l, n)))
        .cloned()
        .collect()
}

impl Note {
    pub fn out_at(&self) -> Option<i64> {
        let went = self.without_ok && self.verdict.is_none();
        out(&self.by, self.at, self.verdict).or(went.then_some(self.at))
    }

    pub fn valid_until(&self) -> Option<i64> {
        self.out_at().map(|t| t + self.valid_h * 3600)
    }

    /// Who stands behind it, for an agent: never the owner's login name, and
    /// an agent's only when the reader may see it (REQ-NAMES-002).
    pub fn author(&self, authors: &Authors) -> String {
        let Some(a) = &self.by else {
            return "the owner".into();
        };
        let a = authors.name(a);
        match self.verdict {
            Some(v) if v.ok => format!("{a}, approved by the owner"),
            _ => format!("{a}, sent without the owner's OK"),
        }
    }
}

impl Goal {
    pub fn out_at(&self) -> Option<i64> {
        out(&self.by, self.at, self.verdict)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Round {
    pub round: i64,
    pub asked: BTreeSet<String>,
    pub at: i64,
}

impl Round {
    pub fn open(&self, now: i64) -> bool {
        now - self.at < ROUND_S
    }
}

type NoteRow = (
    i64,
    String,
    i64,
    Option<String>,
    i64,
    i64,
    Option<i64>,
    Option<i64>,
);

fn verdict(ok: Option<i64>, at: Option<i64>) -> Option<Verdict> {
    Some(Verdict {
        ok: ok? != 0,
        at: at?,
    })
}

/// Notes before `before`, newest first; `out` leaves away what never went out.
pub async fn notes(
    pool: &SqlitePool,
    before: i64,
    n: i64,
    out: bool,
) -> Result<Vec<Note>, sqlx::Error> {
    let rows: Vec<NoteRow> = sqlx::query_as(
        "SELECT n.version, n.lines, n.valid_h, n.by_agent, n.at, n.without_ok, v.ok, v.at FROM day_notes n \
         LEFT JOIN day_verdicts v ON v.subject = 'note' AND v.version = n.version \
         WHERE n.version < ? AND (? = 0 OR n.by_agent IS NULL OR (n.without_ok = 1 AND v.ok IS NULL) OR v.ok = 1) ORDER BY n.version DESC LIMIT ?",
    )
    .bind(before)
    .bind(i64::from(out))
    .bind(n)
    .fetch_all(pool)
    .await?;
    Ok(rows.into_iter().map(note).collect())
}

fn note((version, lines, valid_h, by, at, w, ok, vat): NoteRow) -> Note {
    Note {
        version,
        lines: serde_json::from_str(&lines).unwrap_or_default(),
        valid_h,
        by,
        at,
        without_ok: w != 0,
        verdict: verdict(ok, vat),
    }
}

/// The newest note that went out.
pub async fn current_note(pool: &SqlitePool) -> Result<Option<Note>, sqlx::Error> {
    let row: Option<NoteRow> = sqlx::query_as(
        "SELECT n.version, n.lines, n.valid_h, n.by_agent, n.at, n.without_ok, v.ok, v.at FROM day_notes n \
         LEFT JOIN day_verdicts v ON v.subject = 'note' AND v.version = n.version \
         WHERE n.by_agent IS NULL OR (n.without_ok = 1 AND v.ok IS NULL) OR v.ok = 1 ORDER BY n.version DESC LIMIT 1",
    )
    .fetch_optional(pool)
    .await?;
    Ok(row.map(note))
}

type GoalRow = (i64, String, Option<String>, i64, Option<i64>, Option<i64>);

fn goal((version, text, by, at, ok, vat): GoalRow) -> Goal {
    Goal {
        version,
        text,
        by,
        at,
        verdict: verdict(ok, vat),
    }
}

pub async fn goals(
    pool: &SqlitePool,
    before: i64,
    n: i64,
    out: bool,
) -> Result<Vec<Goal>, sqlx::Error> {
    let rows: Vec<GoalRow> = sqlx::query_as(
        "SELECT g.version, g.text, g.by_agent, g.at, v.ok, v.at FROM day_goals g \
         LEFT JOIN day_verdicts v ON v.subject = 'goal' AND v.version = g.version \
         WHERE g.version < ? AND (? = 0 OR g.by_agent IS NULL OR v.ok = 1) ORDER BY g.version DESC LIMIT ?",
    )
    .bind(before)
    .bind(i64::from(out))
    .bind(n)
    .fetch_all(pool)
    .await?;
    Ok(rows.into_iter().map(goal).collect())
}

/// The goal in force: the newest the owner wrote or confirmed.
pub async fn current_goal(pool: &SqlitePool) -> Result<Option<Goal>, sqlx::Error> {
    let row: Option<GoalRow> = sqlx::query_as(
        "SELECT g.version, g.text, g.by_agent, g.at, v.ok, v.at FROM day_goals g \
         LEFT JOIN day_verdicts v ON v.subject = 'goal' AND v.version = g.version \
         WHERE g.by_agent IS NULL OR v.ok = 1 ORDER BY g.version DESC LIMIT 1",
    )
    .fetch_optional(pool)
    .await?;
    Ok(row.map(goal))
}

/// The newest note and goal when each still waits for the owner's word.
pub async fn waiting(pool: &SqlitePool) -> Result<(Option<Note>, Option<Goal>), sqlx::Error> {
    let n = notes(pool, i64::MAX, 1, false).await?.into_iter().next();
    let g = goals(pool, i64::MAX, 1, false).await?.into_iter().next();
    Ok((
        n.filter(|n| n.out_at().is_none() && n.verdict.is_none()),
        g.filter(|g| g.out_at().is_none() && g.verdict.is_none()),
    ))
}

/// Notes, and goals, one agent may write a day; no row is ever deleted.
pub const WRITES_MAX: i64 = 20;

/// The new version; None when the agent already wrote [`WRITES_MAX`] in a
/// day. The owner (`by` None) has no limit.
pub async fn add_note(
    pool: &SqlitePool,
    by: Option<&str>,
    lines: &[String],
    valid_h: i64,
    without_ok: bool,
    now: i64,
) -> Result<Option<i64>, sqlx::Error> {
    let r = sqlx::query(
        "INSERT INTO day_notes (lines, valid_h, by_agent, at, without_ok) SELECT ?1, ?2, ?3, ?4, ?5 \
         WHERE ?3 IS NULL OR (SELECT COUNT(*) FROM day_notes WHERE by_agent = ?3 AND at > ?4 - 86400) < ?6",
    )
    .bind(serde_json::to_string(lines).unwrap_or_default())
    .bind(valid_h)
    .bind(by)
    .bind(now)
    .bind(i64::from(by.is_some() && without_ok))
    .bind(WRITES_MAX)
    .execute(pool)
    .await?;
    Ok((r.rows_affected() == 1).then(|| r.last_insert_rowid()))
}

/// As [`add_note`], for a goal.
pub async fn add_goal(
    pool: &SqlitePool,
    by: Option<&str>,
    text: &str,
    now: i64,
) -> Result<Option<i64>, sqlx::Error> {
    let r = sqlx::query(
        "INSERT INTO day_goals (text, by_agent, at) SELECT ?1, ?2, ?3 \
         WHERE ?2 IS NULL OR (SELECT COUNT(*) FROM day_goals WHERE by_agent = ?2 AND at > ?3 - 86400) < ?4",
    )
    .bind(text)
    .bind(by)
    .bind(now)
    .bind(WRITES_MAX)
    .execute(pool)
    .await?;
    Ok((r.rows_affected() == 1).then(|| r.last_insert_rowid()))
}

/// The owner's yes or no to the version that waits now; false when that
/// version no longer waits (decided, or a newer one was written). One
/// statement, so a version written meanwhile is never approved unseen. A note
/// that went out without an OK can only be taken back.
pub async fn decide(
    pool: &SqlitePool,
    subject: &str,
    version: i64,
    ok: bool,
    now: i64,
) -> Result<bool, sqlx::Error> {
    let sql = match subject {
        "note" => {
            "INSERT INTO day_verdicts (subject, version, ok, at) SELECT 'note', version, ?2, ?3 FROM day_notes \
             WHERE version = ?1 AND by_agent IS NOT NULL \
             AND ((without_ok = 0 AND version = (SELECT MAX(version) FROM day_notes)) \
             OR (without_ok = 1 AND ?2 = 0)) ON CONFLICT DO NOTHING"
        }
        "goal" => {
            "INSERT INTO day_verdicts (subject, version, ok, at) SELECT 'goal', version, ?2, ?3 FROM day_goals \
             WHERE version = ?1 AND version = (SELECT MAX(version) FROM day_goals) \
             AND by_agent IS NOT NULL ON CONFLICT DO NOTHING"
        }
        _ => return Ok(false),
    };
    let r = sqlx::query(sql)
        .bind(version)
        .bind(i64::from(ok))
        .bind(now)
        .execute(pool)
        .await?;
    Ok(r.rows_affected() > 0)
}

/// Rounds before `before`, newest first.
pub async fn rounds(pool: &SqlitePool, before: i64, n: i64) -> Result<Vec<Round>, sqlx::Error> {
    let rows: Vec<(i64, String, i64)> = sqlx::query_as(
        "SELECT round, asked, at FROM week_rounds WHERE round < ? ORDER BY round DESC LIMIT ?",
    )
    .bind(before)
    .bind(n)
    .fetch_all(pool)
    .await?;
    Ok(rows
        .into_iter()
        .map(|(round, asked, at)| Round {
            round,
            asked: serde_json::from_str(&asked).unwrap_or_default(),
            at,
        })
        .collect())
}

/// Ask the weekly questions: who is asked is fixed here. None while the round
/// before is younger than [`ASK_AGAIN_S`], so a repeated ask never closes a
/// running round and hides its answers.
pub async fn ask(
    pool: &SqlitePool,
    by: Option<&str>,
    asked: &BTreeSet<String>,
    now: i64,
) -> Result<Option<i64>, sqlx::Error> {
    let r = sqlx::query(
        "INSERT INTO week_rounds (asked, by_agent, at) SELECT ?1, ?2, ?3 \
         WHERE NOT EXISTS (SELECT 1 FROM week_rounds WHERE at > ?3 - ?4)",
    )
    .bind(serde_json::to_string(asked).unwrap_or_default())
    .bind(by)
    .bind(now)
    .bind(ASK_AGAIN_S)
    .execute(pool)
    .await?;
    Ok((r.rows_affected() > 0).then(|| r.last_insert_rowid()))
}

/// The round `agent` still owes an answer to.
pub async fn owed(pool: &SqlitePool, agent: &str, now: i64) -> Result<Option<Round>, sqlx::Error> {
    let Some(r) = open_round(pool, now).await? else {
        return Ok(None);
    };
    let (n,): (i64,) =
        sqlx::query_as("SELECT COUNT(*) FROM week_answers WHERE round = ? AND agent = ?")
            .bind(r.round)
            .bind(agent)
            .fetch_one(pool)
            .await?;
    Ok((r.asked.contains(agent) && n == 0).then_some(r))
}

/// The newest round while it still takes answers.
pub async fn open_round(pool: &SqlitePool, now: i64) -> Result<Option<Round>, sqlx::Error> {
    Ok(rounds(pool, i64::MAX, 1)
        .await?
        .into_iter()
        .next()
        .filter(|r| r.open(now)))
}

/// None when this agent already stored [`ANSWERS_MAX`] versions. One
/// statement, so two at once cannot both be the last.
pub async fn add_answers(
    pool: &SqlitePool,
    round: i64,
    agent: &str,
    a: &Answers,
    now: i64,
) -> Result<Option<i64>, sqlx::Error> {
    let r = sqlx::query(
        "INSERT INTO week_answers (round, agent, answers, at) SELECT ?1, ?2, ?3, ?4 \
         WHERE (SELECT COUNT(*) FROM week_answers WHERE round = ?1 AND agent = ?2) < ?5",
    )
    .bind(round)
    .bind(agent)
    .bind(serde_json::to_string(a).unwrap_or_default())
    .bind(now)
    .bind(ANSWERS_MAX)
    .execute(pool)
    .await?;
    Ok((r.rows_affected() > 0).then(|| r.last_insert_rowid()))
}

/// The answers of a round, (agent, answers, when), each agent's newest first.
pub async fn answers(
    pool: &SqlitePool,
    round: i64,
) -> Result<Vec<(String, Answers, i64)>, sqlx::Error> {
    let rows: Vec<(String, String, i64)> = sqlx::query_as(
        "SELECT agent, answers, at FROM week_answers WHERE round = ? ORDER BY agent, id DESC",
    )
    .bind(round)
    .fetch_all(pool)
    .await?;
    Ok(rows
        .into_iter()
        .filter_map(|(a, t, at)| Some((a, serde_json::from_str(&t).ok()?, at)))
        .collect())
}

/// What an agent reads: the goal, the note, and whether it owes an answer.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Today {
    pub schema_version: u32,
    pub goal: Option<GoalOut>,
    pub note: Option<NoteOut>,
    /// The questions of the open round this agent has not answered.
    #[serde(default)]
    pub questions: Vec<String>,
    /// This agent's next release is unknown or finished, or its numbers are old.
    #[serde(default)]
    pub release_wanted: bool,
    /// warte does not know yet that this agent printed the goal in force.
    #[serde(default)]
    pub goal_unseen: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GoalOut {
    pub version: i64,
    pub text: String,
    pub since: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NoteOut {
    pub version: i64,
    pub author: String,
    pub lines: Vec<String>,
    pub out_at: i64,
    pub valid_until: i64,
}

pub async fn today(
    pool: &SqlitePool,
    agent: &str,
    names: &Names,
    now: i64,
) -> Result<Today, sqlx::Error> {
    let goal = current_goal(pool).await?.and_then(|g| {
        Some(GoalOut {
            version: g.version,
            since: g.out_at()?,
            text: g.text,
        })
    });
    let authors = Authors::load(pool, names.clone()).await?;
    let note = current_note(pool).await?.and_then(|n| {
        Some(NoteOut {
            version: n.version,
            author: n.author(&authors),
            out_at: n.out_at()?,
            valid_until: n.valid_until()?,
            lines: n.lines,
        })
    });
    let questions = match owed(pool, agent, now).await? {
        Some(_) => QUESTIONS.iter().map(|q| q.1.to_string()).collect(),
        None => vec![],
    };
    let release = collect::newest_release(pool, agent, now).await?;
    let read = collect::last_read(pool, agent).await?.map(|r| r.0);
    let goal_unseen = goal.as_ref().is_some_and(|g| Some(g.version) != read);
    Ok(Today {
        schema_version: 1,
        goal,
        note,
        questions,
        release_wanted: release.is_none_or(|r| r.old || r.done()),
        goal_unseen,
    })
}

/// The checked goal text.
pub fn goal_text(s: &str) -> Result<String, String> {
    line("goal", s, LINE_MAX)
}
