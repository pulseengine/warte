//! Decisions the owner answered outside warte, recorded afterwards
//! (REQ-DECIDE-005). The owner answers some decisions in chat, to the
//! coordinator; the coordinator reads the answer back and the owner confirms.
//! An agent with the `decisions:record` right records that answer here, so
//! every decision is visible in warte.
//!
//! A record only reports an answer the owner already gave. It never opens,
//! answers or changes a decision in warte, and the view marks it as
//! "answered in chat, recorded by <agent>".

use super::Answered;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

/// The agent_data kind a record is stored under.
pub const KIND: &str = "decision-recorded.v1";

/// The only channel recorded so far.
pub const VIA_CHAT: &str = "chat (coordinator)";

const ID_MAX: usize = 64;
const QUESTION_MAX: usize = 300;
const OPTION_MAX: usize = 200;
const OPTIONS_MAX: usize = 10;
const ANSWER_MAX: usize = 2000;
const SESSION_MAX: usize = 100;
/// A recorded answer may be at most this old, the same window as Answered.
const MAX_AGE_S: i64 = super::ANSWERED_DAYS * 86400;
/// Clock skew allowed for a decided_at in the future.
const SKEW_S: i64 = 60;

/// What the recording agent sends. The recorder is the token's agent, never
/// a field: an unknown field such as `recorded_by` is refused.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Record {
    pub schema_version: u32,
    /// The recorder's own id for the record, so a retried backfill is stored
    /// once: letters, digits, `-`, `_` and `.`.
    pub id: String,
    pub question: String,
    /// The options the owner was offered; may be empty for an open question.
    #[serde(default)]
    pub options: Vec<String>,
    /// The owner's answer, in the owner's words.
    pub answer: String,
    /// When the owner answered (RFC 3339).
    pub decided_at: String,
    /// Where the owner answered: [`VIA_CHAT`].
    pub via: String,
    /// The session that read the answer back to the owner.
    pub readback_session: String,
}

fn text(field: &str, s: &str, max: usize, lines: bool) -> Result<(), String> {
    if s.trim().is_empty() {
        return Err(format!("{field}: empty"));
    }
    if s.chars().count() > max {
        return Err(format!("{field}: at most {max} characters"));
    }
    if s.chars().any(|c| c.is_control() && !(lines && c == '\n')) {
        return Err(format!("{field}: no control characters"));
    }
    Ok(())
}

impl Record {
    /// At intake only: every text must show in full to the owner
    /// (REQ-SEC-007). A record stored before this stays in the list.
    pub fn check_visible(&self) -> Result<(), String> {
        let one = [
            ("question", &self.question),
            ("answer", &self.answer),
            ("readback_session", &self.readback_session),
        ];
        let options = self.options.iter().map(|o| ("options", o));
        for (field, s) in one.into_iter().chain(options) {
            if let Some(c) = warte_check::visible::first_hidden(s) {
                return Err(format!(
                    "{field}: {} does not show to the owner; remove it",
                    warte_check::visible::code(c)
                ));
            }
        }
        Ok(())
    }

    /// The intake rules, at `now` (unix seconds).
    pub fn check(&self, now: i64) -> Result<(), String> {
        if self.schema_version != 1 {
            return Err("schema_version: this warte reads 1".into());
        }
        if self.id.is_empty()
            || self.id.len() > ID_MAX
            || !self
                .id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
        {
            return Err(format!("id: 1 to {ID_MAX} letters, digits, -, _ or ."));
        }
        text("question", &self.question, QUESTION_MAX, false)?;
        if self.options.len() > OPTIONS_MAX {
            return Err(format!("options: at most {OPTIONS_MAX}"));
        }
        for o in &self.options {
            text("options", o, OPTION_MAX, false)?;
        }
        text("answer", &self.answer, ANSWER_MAX, true)?;
        if self.via != VIA_CHAT {
            return Err(format!("via: \"{VIA_CHAT}\""));
        }
        text(
            "readback_session",
            &self.readback_session,
            SESSION_MAX,
            false,
        )?;
        let Ok(at) = chrono::DateTime::parse_from_rfc3339(&self.decided_at) else {
            return Err("decided_at: an RFC 3339 time".into());
        };
        let at = at.timestamp();
        if at > now + SKEW_S {
            return Err("decided_at: in the future".into());
        }
        if at < now - MAX_AGE_S {
            return Err(format!(
                "decided_at: older than {} days",
                super::ANSWERED_DAYS
            ));
        }
        Ok(())
    }

    /// The record as an answered decision, for the Answered list: the
    /// question as its title, the answer as the chosen option.
    pub fn answered(&self, recorder: &str) -> Answered {
        Answered {
            agent_row: None,
            notice: json!({
                "title": self.question,
                "agent": recorder,
                "options": [{"id": "recorded", "label": self.answer}],
            }),
            answer: json!({
                "option_id": "recorded",
                "answered_at": self.decided_at,
                "via": format!("answered in {}, recorded by {recorder}", self.via),
                "recorded": true,
                "offered": self.options,
                "readback_session": self.readback_session,
            }),
        }
    }
}

/// The records stored within the Answered window, as answered decisions:
/// `rows` are (agent row, stored content), `names` maps agent rows to names.
/// A row that no longer passes the rules is skipped; of two rows with the
/// same recorder and id the first kept is shown.
pub fn answered(
    rows: &[(String, Value)],
    names: &std::collections::BTreeMap<String, String>,
    now: i64,
) -> Vec<Answered> {
    let mut seen = std::collections::BTreeSet::new();
    rows.iter()
        .filter_map(|(row, v)| {
            let r: Record = serde_json::from_value(v.clone()).ok()?;
            let at = chrono::DateTime::parse_from_rfc3339(&r.decided_at).ok()?;
            if now - at.timestamp() > MAX_AGE_S || r.check(at.timestamp()).is_err() {
                return None;
            }
            if !seen.insert((row.clone(), r.id.clone())) {
                return None;
            }
            let who = names.get(row).map(String::as_str).unwrap_or("an agent");
            Some(r.answered(who))
        })
        .collect()
}

/// `warte agent decision record`: the intake rules here first, so the
/// session learns why at once, and again in warte, which is the one that
/// counts.
pub async fn client(cmd: crate::cli::DecisionCommands) -> i32 {
    let crate::cli::DecisionCommands::Record {
        id,
        question,
        options,
        answer,
        decided_at,
        readback_session,
        conn,
    } = cmd;
    let r = Record {
        schema_version: 1,
        id,
        question,
        options,
        answer,
        decided_at,
        via: VIA_CHAT.into(),
        readback_session,
    };
    if let Err(e) = r
        .check(chrono::Utc::now().timestamp())
        .and_then(|()| r.check_visible())
    {
        eprintln!("warte agent decision record: {e}");
        return 1;
    }
    let body = serde_json::to_value(&r).unwrap_or(Value::Null);
    match crate::routing::client::post(conn, "decisions/recorded", body).await {
        Ok(v) => {
            println!(
                "{} {}",
                v["id"].as_str().unwrap_or(""),
                v["status"].as_str().unwrap_or("")
            );
            0
        }
        Err((code, why)) => {
            eprintln!("warte agent decision record: {why}");
            code
        }
    }
}
