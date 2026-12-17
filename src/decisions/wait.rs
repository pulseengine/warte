//! Wake a waiting agent session when one of its decisions is answered
//! (REQ-DECIDE-011, warte#291). The agent holds `POST
//! /api/agents/{name}/answers/wait` with its own token; the request returns
//! on the first `answer.v1` row after its cursor, at its timeout, or when
//! warte shuts down. It names the answered notices and nothing else: the
//! session still accepts each answer with its own rules (notice.py poll).

use crate::cli::AgentConn;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

/// The longest a wait is held, in seconds.
pub const MAX_WAIT_S: u64 = 600;
/// The hold when the request names none.
pub const DEFAULT_WAIT_S: u64 = 600;
/// Open waits one agent may hold; one more is refused with 429.
pub const MAX_PER_AGENT: usize = 2;
/// Open waits across all agents; one more is refused with 503.
pub const MAX_OPEN: usize = 256;
/// Exit status of `warte agent answers wait` at the timeout.
pub const EXIT_TIMEOUT: i32 = 3;
/// Rows read per query.
const PAGE: i64 = 50;
/// Longest flow name a wait filters on (the notice schema's flow limit).
const FLOW_MAX: usize = 80;

/// The open waits and the signal that wakes them.
#[derive(Default)]
pub struct Waiters {
    wake: tokio::sync::Notify,
    closing: AtomicBool,
    open: Mutex<BTreeMap<String, usize>>,
}

/// Why a wait was not taken.
#[derive(Debug, PartialEq, Eq)]
pub enum Full {
    /// This agent already holds [`MAX_PER_AGENT`] waits.
    Agent,
    /// warte holds [`MAX_OPEN`] waits.
    All,
}

/// One open wait; dropping it frees the place.
pub struct Slot<'a> {
    w: &'a Waiters,
    agent: String,
}

impl Drop for Slot<'_> {
    fn drop(&mut self) {
        if let Ok(mut m) = self.w.open.lock() {
            if let Some(n) = m.get_mut(&self.agent) {
                *n -= 1;
                if *n == 0 {
                    m.remove(&self.agent);
                }
            }
        }
    }
}

impl Waiters {
    /// Take a place for `agent`, or say why there is none.
    pub fn take(&self, agent: &str) -> Result<Slot<'_>, Full> {
        let mut m = self.open.lock().map_err(|_| Full::All)?;
        if m.values().sum::<usize>() >= MAX_OPEN {
            return Err(Full::All);
        }
        let n = m.entry(agent.to_string()).or_insert(0);
        if *n >= MAX_PER_AGENT {
            return Err(Full::Agent);
        }
        *n += 1;
        Ok(Slot {
            w: self,
            agent: agent.to_string(),
        })
    }

    /// An answer row was written: every open wait looks again.
    pub fn wake(&self) {
        self.wake.notify_waiters();
    }

    /// warte is shutting down: every open wait ends now, and new ones too.
    pub fn close(&self) {
        self.closing.store(true, Ordering::SeqCst);
        self.wake.notify_waiters();
    }

    fn is_closing(&self) -> bool {
        self.closing.load(Ordering::SeqCst)
    }

    /// Open waits, for tests and the memory note.
    pub fn open(&self) -> usize {
        self.open.lock().map(|m| m.values().sum()).unwrap_or(0)
    }
}

/// The request body. Every field is optional.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WaitRequest {
    /// Only answers to notices of this flow.
    #[serde(default)]
    pub flow: Option<String>,
    /// The cursor a previous wait returned; without it, the newest answer
    /// at the call is the baseline.
    #[serde(default)]
    pub since: Option<String>,
    /// Seconds to hold, at most [`MAX_WAIT_S`].
    #[serde(default)]
    pub wait: Option<u64>,
}

impl WaitRequest {
    /// The request's own faults, named.
    pub fn check(&self) -> Result<(), String> {
        if let Some(f) = &self.flow {
            if f.is_empty() || f.len() > FLOW_MAX || f.chars().any(char::is_control) {
                return Err(format!(
                    "flow: 1 to {FLOW_MAX} characters, no control characters"
                ));
            }
        }
        if let Some(c) = &self.since {
            if parse_cursor(c).is_none() {
                return Err("since: a cursor a previous wait returned".into());
            }
        }
        if self.wait == Some(0) {
            return Err(format!("wait: 1 to {MAX_WAIT_S} seconds"));
        }
        Ok(())
    }

    pub fn hold(&self) -> std::time::Duration {
        std::time::Duration::from_secs(self.wait.unwrap_or(DEFAULT_WAIT_S).min(MAX_WAIT_S))
    }
}

/// A position in an agent's answers: the last row seen, by capture time
/// then id. Text form `<captured_at>|<id>`; `|` alone is before every row.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Cursor {
    pub at: String,
    pub id: String,
}

impl std::fmt::Display for Cursor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}|{}", self.at, self.id)
    }
}

pub fn parse_cursor(c: &str) -> Option<Cursor> {
    let ok = c.len() <= 128
        && c.chars()
            .all(|ch| ch.is_ascii_alphanumeric() || "-:.+|".contains(ch));
    let (at, id) = c.split_once('|')?;
    (ok && !id.contains('|')).then(|| Cursor {
        at: at.into(),
        id: id.into(),
    })
}

/// One answered notice, as the wait names it.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Answered {
    /// The notice id, or `?` when the row's id is not one warte prints.
    pub notice_id: String,
}

/// What a wait returns.
#[derive(Debug, Serialize)]
pub struct Outcome {
    pub answers: Vec<Answered>,
    pub cursor: String,
    pub timed_out: bool,
}

/// Why a wait ended without an outcome.
#[derive(Debug)]
pub enum Ended {
    /// warte is shutting down.
    Closing,
    Db(sqlx::Error),
}

impl From<sqlx::Error> for Ended {
    fn from(e: sqlx::Error) -> Self {
        Ended::Db(e)
    }
}

/// A notice id warte prints: what notice.py writes, nothing else.
fn printable_id(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 80
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_.:".contains(c))
}

/// The agent rows as one bound JSON array, read back with `json_each`, so
/// every query is a fixed string.
fn row_list(rows: &BTreeSet<String>) -> String {
    serde_json::to_string(rows).unwrap_or_else(|_| "[]".into())
}

/// The newest answer row of these agent rows, or the start.
async fn latest(pool: &sqlx::SqlitePool, rows: &BTreeSet<String>) -> Result<Cursor, sqlx::Error> {
    Ok(sqlx::query_as::<_, (String, String)>(
        "SELECT captured_at, id FROM agent_data WHERE data_type = 'answer.v1' \
         AND agent_id IN (SELECT value FROM json_each(?)) \
         ORDER BY captured_at DESC, id DESC LIMIT 1",
    )
    .bind(row_list(rows))
    .fetch_optional(pool)
    .await?
    .map(|(at, id)| Cursor { at, id })
    .unwrap_or_default())
}

/// The flow of each of these agent rows' notices, by notice id.
async fn flows(
    pool: &sqlx::SqlitePool,
    rows: &BTreeSet<String>,
) -> Result<BTreeMap<String, String>, sqlx::Error> {
    let q = sqlx::query_as::<_, (String,)>(
        "SELECT content FROM agent_data WHERE data_type = 'notice.v1' \
         AND agent_id IN (SELECT value FROM json_each(?)) \
         ORDER BY captured_at DESC LIMIT 5000",
    )
    .bind(row_list(rows));
    let mut out = BTreeMap::new();
    for (c,) in q.fetch_all(pool).await? {
        let Ok(v) = serde_json::from_str::<serde_json::Value>(&c) else {
            continue;
        };
        if let (Some(id), Some(flow)) = (v["id"].as_str(), v["flow"].as_str()) {
            out.entry(id.to_string())
                .or_insert_with(|| flow.to_string());
        }
    }
    Ok(out)
}

/// The answers after `from`, filtered by flow, and the cursor past every
/// row looked at (a row of another flow is passed over, not returned again).
async fn fresh(
    pool: &sqlx::SqlitePool,
    rows: &BTreeSet<String>,
    from: &Cursor,
    flow: Option<&str>,
) -> Result<(Vec<Answered>, Cursor), sqlx::Error> {
    let list = row_list(rows);
    let mut cursor = from.clone();
    let mut found = vec![];
    let mut by_flow: Option<BTreeMap<String, String>> = None;
    loop {
        // LIMIT is PAGE (50)
        let page = sqlx::query_as::<_, (String, String, String)>(
            "SELECT captured_at, id, content FROM agent_data WHERE data_type = 'answer.v1' \
             AND agent_id IN (SELECT value FROM json_each(?)) \
             AND (captured_at > ? OR (captured_at = ? AND id > ?)) \
             ORDER BY captured_at, id LIMIT 50",
        )
        .bind(&list)
        .bind(&cursor.at)
        .bind(&cursor.at)
        .bind(&cursor.id)
        .fetch_all(pool)
        .await?;
        let full = page.len() as i64 == PAGE;
        for (at, id, content) in page {
            cursor = Cursor { at, id };
            let v: serde_json::Value = serde_json::from_str(&content).unwrap_or_default();
            let notice = v["notice_id"].as_str().unwrap_or("");
            if let Some(f) = flow {
                if by_flow.is_none() {
                    by_flow = Some(flows(pool, rows).await?);
                }
                if by_flow
                    .as_ref()
                    .and_then(|m| m.get(notice))
                    .map(String::as_str)
                    != Some(f)
                {
                    continue;
                }
            }
            found.push(Answered {
                notice_id: if printable_id(notice) {
                    notice.to_string()
                } else {
                    "?".into()
                },
            });
        }
        if !found.is_empty() || !full {
            return Ok((found, cursor));
        }
    }
}

/// Hold until an answer after the cursor arrives for one of `rows`, or the
/// hold ends. The wake is armed before each look, so an answer written
/// between the look and the sleep still ends the wait.
pub async fn wait(
    w: &Waiters,
    pool: &sqlx::SqlitePool,
    rows: &BTreeSet<String>,
    req: &WaitRequest,
) -> Result<Outcome, Ended> {
    let deadline = tokio::time::Instant::now() + req.hold();
    let mut cursor = match req.since.as_deref().and_then(parse_cursor) {
        Some(c) => c,
        None => latest(pool, rows).await?,
    };
    loop {
        let woken = w.wake.notified();
        tokio::pin!(woken);
        woken.as_mut().enable();
        if w.is_closing() {
            return Err(Ended::Closing);
        }
        let (answers, next) = fresh(pool, rows, &cursor, req.flow.as_deref()).await?;
        cursor = next;
        if !answers.is_empty() {
            return Ok(Outcome {
                answers,
                cursor: cursor.to_string(),
                timed_out: false,
            });
        }
        tokio::select! {
            _ = &mut woken => {}
            _ = tokio::time::sleep_until(deadline) => {
                return Ok(Outcome { answers: vec![], cursor: cursor.to_string(), timed_out: true });
            }
        }
    }
}

/// `warte agent answers wait`: exit 0 with the answered notice ids and the
/// cursor, 3 at the timeout with the cursor, 2 when warte cannot be reached,
/// refuses the token or the arguments are invalid, 1 when warte refuses the
/// wait (unknown agent, too many waits).
pub async fn client(
    mut conn: AgentConn,
    flow: Option<String>,
    timeout: u64,
    since: Option<String>,
    format: &str,
) -> i32 {
    const ME: &str = "warte agent answers wait";
    let req = WaitRequest {
        flow,
        since,
        wait: Some(timeout),
    };
    if let Err(e) = req.check() {
        eprintln!("{ME}: {e}");
        return 2;
    }
    conn.fill(|k| std::env::var(k).ok());
    let base = match conn.base() {
        Ok(b) => b.trim_end_matches('/').to_string(),
        Err(e) => {
            eprintln!("{ME}: {e}");
            return 2;
        }
    };
    let token =
        match crate::ghtoken::read_warte_token(conn.token.clone(), conn.token_file.as_deref()) {
            Ok(t) => t,
            Err(e) => {
                eprintln!("{ME}: {e}");
                return 2;
            }
        };
    let Some(agent) = crate::ghtoken::token_agent(&token) else {
        eprintln!("{ME}: the warte token is not a warte1 token");
        return 2;
    };
    // the request outlives the hold: a slow answer is not a dead warte
    let http = match crate::routing::client::http_for(&conn, req.hold().as_secs() + 30) {
        Ok(h) => h,
        Err(e) => {
            eprintln!("{ME}: {e}");
            return 2;
        }
    };
    let body = serde_json::json!({
        "flow": req.flow,
        "since": req.since,
        "wait": req.wait,
    });
    let r = match http
        .post(format!("{base}/api/agents/{agent}/answers/wait"))
        .bearer_auth(&token)
        .json(&body)
        .send()
        .await
    {
        Ok(r) => r,
        Err(e) => {
            eprintln!("{ME}: warte could not be reached: {e}");
            return 2;
        }
    };
    let status = r.status().as_u16();
    let text = r.text().await.unwrap_or_default();
    match status {
        200 => {}
        401 | 403 => {
            eprintln!("{ME}: warte refused the token ({status})");
            return 2;
        }
        503 => {
            eprintln!("{ME}: warte is restarting or full; retry");
            return 2;
        }
        _ => {
            eprintln!("{ME}: warte answered {status}: {}", text.trim());
            return 1;
        }
    }
    let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) else {
        eprintln!("{ME}: warte's answer did not parse");
        return 2;
    };
    let ids: Vec<&str> = v["answers"]
        .as_array()
        .map(|a| a.iter().filter_map(|x| x["notice_id"].as_str()).collect())
        .unwrap_or_default();
    let cursor = v["cursor"].as_str().unwrap_or("");
    if format == "json" {
        println!(
            "{}",
            serde_json::json!({"answers": ids, "cursor": cursor, "timed_out": ids.is_empty()})
        );
    } else {
        for id in &ids {
            println!("answer {id}");
        }
        println!("cursor {cursor}");
    }
    if ids.is_empty() {
        EXIT_TIMEOUT
    } else {
        0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cursor_round_trips_and_odd_text_is_refused() {
        let c = Cursor {
            at: "2026-12-17T05:10:11.123456+00:00".into(),
            id: "0193f2a1-7b2c-7d3e-8f40-123456789abc".into(),
        };
        assert_eq!(parse_cursor(&c.to_string()), Some(c));
        assert_eq!(parse_cursor("|"), Some(Cursor::default()));
        for bad in ["", "no-bar", "a|b|c", "a b|c", "a|c;drop", &"x|".repeat(70)] {
            assert_eq!(parse_cursor(bad), None, "{bad}");
        }
    }

    #[test]
    fn each_agent_holds_two_waits_and_a_dropped_one_frees_its_place() {
        let w = Waiters::default();
        let a = w.take("a").unwrap();
        let _b = w.take("a").unwrap();
        assert_eq!(w.take("a").err(), Some(Full::Agent));
        let _other = w.take("b").unwrap();
        drop(a);
        // the place freed by `a` is taken and, dropped at once, freed again
        assert!(w.take("a").is_ok());
        assert_eq!(w.open(), 2);
    }

    #[test]
    fn only_notice_ids_warte_writes_are_printed() {
        assert!(printable_id("20261217T045329-0a68c7"));
        for bad in ["", "a b", "x\ny", "\u{1b}[2J", &"a".repeat(81)] {
            assert!(!printable_id(bad), "{bad:?}");
        }
    }

    #[test]
    fn a_request_names_its_own_faults() {
        let ok = WaitRequest::default();
        assert!(ok.check().is_ok());
        assert_eq!(ok.hold().as_secs(), DEFAULT_WAIT_S);
        let long = WaitRequest {
            wait: Some(10_000),
            ..Default::default()
        };
        assert_eq!(long.hold().as_secs(), MAX_WAIT_S);
        for bad in [
            WaitRequest {
                wait: Some(0),
                ..Default::default()
            },
            WaitRequest {
                flow: Some(String::new()),
                ..Default::default()
            },
            WaitRequest {
                flow: Some("a\u{7}b".into()),
                ..Default::default()
            },
            WaitRequest {
                since: Some("nope".into()),
                ..Default::default()
            },
        ] {
            assert!(bad.check().is_err(), "{bad:?}");
        }
    }
}
