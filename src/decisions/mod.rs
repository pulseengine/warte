//! Decisions in the app (REQ-DECIDE-001, warte#184): the agents' open
//! `needs-decision` notices, answered by the owner in warte. An answer is an
//! `answer.v1` row on the agent that asked (notice.schema.json answer,
//! schema_version 1, `via: "warte"`), which the notice client polls. Seam
//! notice-warte/decision-answers.

pub mod recorded;
pub mod wait;

use serde::Serialize;
use serde_json::{json, Value};
use std::collections::BTreeMap;

pub const NOTE_MAX: usize = 2000;
pub const OPTION_ID_MAX: usize = 40;
pub const NOTICE_ID_MAX: usize = 80;

/// One open decision and the agents_data owner that asked it.
#[derive(Debug, Clone, Serialize)]
pub struct Decision {
    /// The agents row id the notice was posted under: the answer goes there.
    pub agent_row: String,
    pub notice: Value,
    /// Tagged with an always-open kind: listed first.
    pub urgent: bool,
}

/// The newest revision of each notice, with the agents row it came from.
fn newest(rows: &[(String, Value)]) -> BTreeMap<String, (String, Value)> {
    let mut out: BTreeMap<String, (String, Value)> = BTreeMap::new();
    for (agent, n) in rows {
        let Some(id) = n["id"].as_str() else { continue };
        let rev = n["revision"].as_u64().unwrap_or(0);
        if out
            .get(id)
            .is_none_or(|(_, o)| rev > o["revision"].as_u64().unwrap_or(0))
        {
            out.insert(id.to_string(), (agent.clone(), n.clone()));
        }
    }
    out
}

fn is_open(n: &Value) -> bool {
    n["kind"] == "needs-decision"
        && n["status"]
            .as_str()
            .is_none_or(|s| s == "open" || s == "queued")
}

fn answered(answers: &[Value], id: &str, rev: u64) -> bool {
    answers
        .iter()
        .any(|a| a["notice_id"] == id && a["revision"].as_u64() == Some(rev))
}

/// The open decisions: newest revision, still open, not yet answered at
/// that revision. Always-open first, then by flow, then oldest first.
pub fn open(rows: &[(String, Value)], answers: &[Value], always_open: &[String]) -> Vec<Decision> {
    let mut out: Vec<Decision> = newest(rows)
        .into_iter()
        .filter(|(_, (_, n))| is_open(n))
        .filter(|(id, (_, n))| !answered(answers, id, n["revision"].as_u64().unwrap_or(0)))
        .map(|(id, (agent_row, mut notice))| {
            let tagged = |k: &str| {
                notice["tags"]
                    .as_array()
                    .is_some_and(|t| t.iter().any(|x| x.as_str() == Some(k)))
            };
            let urgent = always_open.iter().any(|k| tagged(k));
            // a re-confirm shows the answer it re-asks about (pulseengine.eu#467)
            if tagged(RECONFIRM) {
                let rev = notice["revision"].as_u64().unwrap_or(0);
                let earlier = answers
                    .iter()
                    .filter(|a| {
                        a["notice_id"].as_str() == Some(id.as_str())
                            && a["revision"].as_u64().is_some_and(|r| r < rev)
                    })
                    .max_by_key(|a| a["revision"].as_u64().unwrap_or(0))
                    .cloned();
                if let Some(a) = earlier {
                    notice[EARLIER] = a;
                }
            }
            Decision {
                agent_row,
                notice,
                urgent,
            }
        })
        .collect();
    out.sort_by(|a, b| {
        (
            !a.urgent,
            a.notice["flow"].as_str().unwrap_or(""),
            a.notice["created_at"].as_str().unwrap_or(""),
        )
            .cmp(&(
                !b.urgent,
                b.notice["flow"].as_str().unwrap_or(""),
                b.notice["created_at"].as_str().unwrap_or(""),
            ))
    });
    out
}

const GONE: [&str; 3] = [
    "notice_id: no such decision",
    "notice_id: the decision is no longer open",
    "notice_id: already answered",
];

/// Whether an [`answer`] refusal means the decision cannot be answered at
/// all any more (closed, answered, unknown), not that the page must reload.
pub fn is_gone(e: &str) -> bool {
    GONE.contains(&e)
}

/// The tag of a revision that re-asks a quickly answered decision before an
/// irreversible step (pulseengine.eu#467).
pub const RECONFIRM: &str = "reconfirm";
/// Where [`open`] puts the earlier revision's answer on a re-confirm notice.
pub const EARLIER: &str = "warte_earlier_answer";

/// Reading speed for `expected_s` (pulseengine.eu#467): words shown / 200
/// per minute, at least [`MIN_EXPECTED_S`].
pub const WPM: u64 = 200;
pub const MIN_EXPECTED_S: u64 = 10;
/// Client numbers above these are clamped, never trusted as larger.
const MAX_READ_S: f64 = 86_400.0;
const MAX_VISITS: u64 = 1_000;

/// What the page measured while the card was on screen: seconds it was
/// visible in a focused tab, seconds from first sight to the answer, and how
/// often it came into view.
#[derive(Debug, Clone, Copy, PartialEq, serde::Deserialize)]
pub struct ReadingIn {
    pub active_s: f64,
    pub span_s: f64,
    pub visits: u64,
}

/// Words a card shows: title, question, body, the recommendation's why,
/// and each option's label, description, pros and cons.
pub fn words_shown(n: &Value) -> u64 {
    let mut text = String::new();
    for k in ["title", "question", "body", "recommended_why"] {
        if let Some(s) = n[k].as_str() {
            text.push(' ');
            text.push_str(s);
        }
    }
    for o in n["options"].as_array().into_iter().flatten() {
        for k in ["label", "description"] {
            if let Some(s) = o[k].as_str() {
                text.push(' ');
                text.push_str(s);
            }
        }
        for k in ["pros", "cons"] {
            for s in o[k]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
            {
                text.push(' ');
                text.push_str(s);
            }
        }
    }
    text.split_whitespace().count() as u64
}

/// Seconds a careful read of the card takes.
pub fn expected_s(n: &Value) -> u64 {
    (words_shown(n) * 60).div_ceil(WPM).max(MIN_EXPECTED_S)
}

/// The `reading` object of an answer (pulseengine.eu#467). `read_at` is when
/// the card was first seen: the answer time less `span_s`.
pub fn reading(n: &Value, r: ReadingIn, now_s: i64) -> Value {
    let clamp = |x: f64| {
        if x.is_finite() {
            x.clamp(0.0, MAX_READ_S).round() as u64
        } else {
            0
        }
    };
    let active = clamp(r.active_s);
    let span = clamp(r.span_s).max(active);
    let expected = expected_s(n);
    let read_at = chrono::DateTime::from_timestamp(now_s - span as i64, 0)
        .map(|t| t.to_rfc3339_opts(chrono::SecondsFormat::Secs, true))
        .unwrap_or_default();
    json!({
        "read_at": read_at,
        "active_s": active,
        "span_s": span,
        "visits": r.visits.min(MAX_VISITS),
        "expected_s": expected,
        "quick": active < expected,
    })
}

/// The answer for `notice_id` at `revision` with `option_id`, or why not:
/// the notice must exist, be the newest revision, still be open and not
/// answered, and have offered the option. Returns the agents row to store it
/// on and the `answer.v1` content.
#[allow(clippy::too_many_arguments)] // each is a separate, validated part of the answer
pub fn answer(
    rows: &[(String, Value)],
    answers: &[Value],
    notice_id: &str,
    revision: u64,
    option_id: &str,
    note: Option<&str>,
    read: Option<ReadingIn>,
    now_rfc3339: &str,
) -> Result<(String, Value), String> {
    if notice_id.is_empty() || notice_id.len() > NOTICE_ID_MAX {
        return Err("notice_id: not a notice id".into());
    }
    if option_id.is_empty() || option_id.len() > OPTION_ID_MAX {
        return Err("option_id: not an option id".into());
    }
    if note.is_some_and(|n| n.chars().count() > NOTE_MAX) {
        return Err(format!("note: at most {NOTE_MAX} characters"));
    }
    let latest = newest(rows);
    let Some((agent_row, n)) = latest.get(notice_id) else {
        return Err(GONE[0].into());
    };
    if !is_open(n) {
        return Err(GONE[1].into());
    }
    if n["revision"].as_u64() != Some(revision) {
        return Err("revision: the decision changed; reload it".into());
    }
    if answered(answers, notice_id, revision) {
        return Err(GONE[2].into());
    }
    let offered = n["options"]
        .as_array()
        .is_some_and(|o| o.iter().any(|x| x["id"] == option_id));
    if !offered {
        return Err("option_id: the decision did not offer it".into());
    }
    let mut a = json!({
        "schema_version": 1,
        "notice_id": notice_id,
        "revision": revision,
        "option_id": option_id,
        "answered_at": now_rfc3339,
        "via": "warte",
    });
    if let Some(note) = note.filter(|n| !n.is_empty()) {
        a["note"] = Value::from(note);
    }
    // no measurement (an API or chat answer): no `reading`, which the
    // consumer treats as not quick
    if let (Some(r), Ok(t)) = (read, chrono::DateTime::parse_from_rfc3339(now_rfc3339)) {
        a["reading"] = reading(n, r, t.timestamp());
    }
    Ok((agent_row.clone(), a))
}

/// The case against a recommendation, from `recommended_why` (plugin 0.71.7):
/// the text after a clause starting `Against:` and after one starting
/// `Wrong if:`, matched case-sensitively at the start or after whitespace.
pub fn case_against(why: &str) -> (Option<String>, Option<String>) {
    fn at_clause(s: &str, label: &str) -> Option<usize> {
        s.match_indices(label)
            .map(|(i, _)| i)
            .find(|&i| i == 0 || s[..i].ends_with(char::is_whitespace))
    }
    let a = at_clause(why, "Against:");
    let w = at_clause(why, "Wrong if:");
    let part = |start: Option<usize>, label: &str, other: Option<usize>| {
        let i = start? + label.len();
        let end = other.filter(|&o| o > i).unwrap_or(why.len());
        let t = why[i..end].trim().to_string();
        (!t.is_empty()).then_some(t)
    };
    (part(a, "Against:", w), part(w, "Wrong if:", a))
}

/// The reasoning in `recommended_why` before its "Against:" or "Wrong if:"
/// clause, which are shown on their own lines (REQ-DECIDE-003).
pub fn why_head(why: &str) -> &str {
    let cut = ["Against:", "Wrong if:"]
        .iter()
        .filter_map(|label| {
            why.match_indices(label)
                .map(|(i, _)| i)
                .find(|&i| i == 0 || why[..i].ends_with(char::is_whitespace))
        })
        .min()
        .unwrap_or(why.len());
    why[..cut].trim()
}

/// A decision's rank (REQ-OWNERACT-005): P1 for an always-open kind, else P2.
pub fn prio(d: &Decision) -> (u8, &'static str) {
    if d.urgent {
        (1, "P1: an always-open kind (security or red main)")
    } else {
        (2, "P2: needs your decision")
    }
}

/// An answered decision for the "Answered" list: the notice at the answered
/// revision and the answer.
#[derive(Debug, Clone)]
pub struct Answered {
    pub notice: Value,
    pub answer: Value,
    /// The asking agent's row; None for a decision recorded from chat.
    pub agent_row: Option<String>,
}

/// How many days the Decisions view lists answered decisions.
pub const ANSWERED_DAYS: i64 = 14;

fn epoch(ts: &str) -> Option<i64> {
    chrono::DateTime::parse_from_rfc3339(ts)
        .ok()
        .map(|t| t.timestamp())
}

/// "3 h ago (2026-12-04 20:19 UTC)", or the raw text when it does not parse.
pub fn ago(ts: &str, now_s: i64) -> String {
    match epoch(ts) {
        Some(t) => ago_s(t, now_s),
        None => ts.to_string(),
    }
}

/// "3 h ago (2026-12-04 20:19 UTC)" for a Unix time in seconds.
pub fn ago_s(t: i64, now_s: i64) -> String {
    format!(
        "{} ({})",
        rel_ago(t, now_s),
        crate::timefmt::utc(t, crate::timefmt::Fmt::DateTime)
    )
}

/// "just now", "31 min ago", "3 h ago" or "4 days ago".
pub fn rel_ago(t: i64, now_s: i64) -> String {
    let d = (now_s - t).max(0);
    if d < 120 {
        "just now".to_string()
    } else if d < 7200 {
        format!("{} min ago", d / 60)
    } else if d < 2 * 86400 {
        format!("{} h ago", d / 3600)
    } else {
        format!("{} days ago", d / 86400)
    }
}

/// The decisions answered in the last [`ANSWERED_DAYS`], newest first, with
/// the notice revision each answer was for.
pub fn answered_recent(rows: &[(String, Value)], answers: &[Value], now_s: i64) -> Vec<Answered> {
    let mut by_rev: BTreeMap<(String, u64), (String, Value)> = BTreeMap::new();
    for (row, n) in rows {
        if let (Some(id), Some(rev)) = (n["id"].as_str(), n["revision"].as_u64()) {
            by_rev
                .entry((id.to_string(), rev))
                .or_insert_with(|| (row.clone(), n.clone()));
        }
    }
    let mut out: Vec<Answered> = answers
        .iter()
        .filter(|a| {
            a["answered_at"]
                .as_str()
                .and_then(epoch)
                .is_some_and(|t| now_s - t <= ANSWERED_DAYS * 86400)
        })
        .filter_map(|a| {
            let key = (
                a["notice_id"].as_str()?.to_string(),
                a["revision"].as_u64()?,
            );
            by_rev.get(&key).map(|(row, n)| Answered {
                notice: n.clone(),
                answer: a.clone(),
                agent_row: Some(row.clone()),
            })
        })
        .collect();
    out.sort_by(|a, b| {
        b.answer["answered_at"]
            .as_str()
            .unwrap_or("")
            .cmp(a.answer["answered_at"].as_str().unwrap_or(""))
    });
    out
}

/// A decision that closed without an answer given in warte (REQ-DECIDE-003):
/// withdrawn or superseded by its agent, answered outside warte, or a
/// revision nobody answered that a newer revision replaced.
#[derive(Debug, Clone)]
pub struct Closed {
    /// The notice at the revision that closed.
    pub notice: Value,
    /// What happened, in plain words.
    pub why: String,
    /// When: the `created_at` of the revision that closed or replaced it.
    pub at: String,
}

/// The decisions that closed without a warte answer in the last
/// [`ANSWERED_DAYS`], newest first. Read from the notice rows alone: the
/// newest revision's status (`withdrawn`, `superseded`, or `answered` with no
/// answer row), and the newest earlier revision when it went unanswered.
pub fn closed_recent(rows: &[(String, Value)], answers: &[Value], now_s: i64) -> Vec<Closed> {
    let recent = |ts: &str| epoch(ts).is_some_and(|t| now_s - t <= ANSWERED_DAYS * 86400);
    let mut out = Vec::new();
    for (id, (_, n)) in newest(rows) {
        if n["kind"] != "needs-decision" {
            continue;
        }
        let rev = n["revision"].as_u64().unwrap_or(0);
        let at = n["created_at"].as_str().unwrap_or("").to_string();
        if !recent(&at) {
            continue;
        }
        let status = n["status"].as_str().unwrap_or("open");
        let why = match status {
            "withdrawn" => Some("withdrawn by the agent".to_string()),
            "superseded" => Some("superseded by the agent".to_string()),
            "answered" if !answered(answers, &id, rev) => {
                let chosen = n["answer"]["option_id"].as_str().map(|o| {
                    n["options"]
                        .as_array()
                        .and_then(|x| x.iter().find(|x| x["id"] == o))
                        .and_then(|x| x["label"].as_str())
                        .unwrap_or(o)
                        .to_string()
                });
                Some(match chosen {
                    Some(c) => format!("answered outside warte: {c}"),
                    None => "answered outside warte".to_string(),
                })
            }
            _ => None,
        };
        let gone = matches!(status, "withdrawn" | "superseded");
        if let Some(why) = why {
            out.push(Closed {
                notice: n.clone(),
                why,
                at: at.clone(),
            });
        }
        if rev > 1 && !gone {
            let prev = rows
                .iter()
                .map(|(_, o)| o)
                .filter(|o| o["id"] == id.as_str())
                .filter(|o| o["revision"].as_u64().is_some_and(|r| r < rev))
                .max_by_key(|o| o["revision"].as_u64().unwrap_or(0));
            if let Some(p) = prev {
                let pr = p["revision"].as_u64().unwrap_or(0);
                if !answered(answers, &id, pr) {
                    out.push(Closed {
                        notice: p.clone(),
                        why: format!("replaced by revision {rev}"),
                        at,
                    });
                }
            }
        }
    }
    out.sort_by(|a, b| b.at.cmp(&a.at));
    out
}

fn strings(v: &Value) -> Vec<String> {
    match v {
        Value::Array(a) => a
            .iter()
            .filter_map(|x| x.as_str().map(String::from))
            .collect(),
        Value::String(s) if !s.is_empty() => vec![s.clone()],
        _ => Vec::new(),
    }
}

fn list(class: &str, label: &str, items: &[String]) -> String {
    let esc = crate::dashboard::fleet::esc;
    if items.is_empty() {
        return String::new();
    }
    let li: String = items
        .iter()
        .map(|x| format!("<li>{}</li>", esc(x)))
        .collect();
    format!(r#"<div class="{class}"><b>{label}</b><ul>{li}</ul></div>"#)
}

/// A decision older than this many days carries the amber "check it still
/// applies" badge. It is never hidden for its age.
pub const OUTDATED_DAYS: i64 = 7;

/// "just now", "12 min ago", "5 h ago", "3 d ago".
fn rel(d: i64) -> String {
    let d = d.max(0);
    if d < 120 {
        "just now".to_string()
    } else if d < 7200 {
        format!("{} min ago", d / 60)
    } else if d < 2 * 86400 {
        format!("{} h ago", d / 3600)
    } else {
        format!("{} d ago", d / 86400)
    }
}

fn utc(t: i64) -> String {
    chrono::DateTime::from_timestamp(t, 0)
        .map(|x| x.format("%Y-%m-%d %H:%M UTC").to_string())
        .unwrap_or_default()
}

/// When the decision was first asked: `opened_at` (revision 1's time, carried
/// through revisions), else `created_at`.
fn asked_at(n: &Value) -> Option<i64> {
    n["opened_at"]
        .as_str()
        .and_then(epoch)
        .or_else(|| n["created_at"].as_str().and_then(epoch))
}

/// What a Decisions view shows: the open decisions, what was answered and
/// what closed without an answer, and when each asking agent was last seen.
pub struct Board<'a> {
    pub open: &'a [Decision],
    pub answered: &'a [Answered],
    pub closed: &'a [Closed],
    /// The asking agents' last sign of life (epoch seconds), by agents row id.
    pub last_seen: &'a BTreeMap<String, i64>,
    /// Pickups by (agents row, key) (REQ-OWNERACT-024).
    pub picked: &'a BTreeMap<(String, String), i64>,
    pub csrf: &'a str,
    pub now_s: i64,
}

/// One open decision as a compact card (REQ-DECIDE-003): title, agent, repo
/// and age in the header, the question, the options as buttons; everything
/// else folded into Details.
fn card(d: &Decision, last_seen: &BTreeMap<String, i64>, now_s: i64) -> String {
    let esc = crate::dashboard::fleet::esc;
    let n = &d.notice;
    let rev = n["revision"].as_u64().unwrap_or(0);
    let rec = n["recommended"].as_str().unwrap_or("");
    let options = n["options"].as_array().cloned().unwrap_or_default();
    let label_of = |x: &Value| {
        x["label"]
            .as_str()
            .unwrap_or(x["id"].as_str().unwrap_or(""))
            .to_string()
    };
    let buttons: String = options
        .iter()
        .map(|x| {
            let id = x["id"].as_str().unwrap_or("");
            let label = label_of(x);
            format!(
                r#"<button type="button" class="btn-small d-opt{}" data-option="{}" data-label="{}" title="{}">{}{}</button>"#,
                if id == rec { " primary" } else { "" },
                crate::dashboard::fleet::esc_exact(id),
                esc(&label),
                esc(x["description"].as_str().unwrap_or("")),
                esc(&label),
                if id == rec { " (recommended)" } else { "" },
            )
        })
        .collect();
    let opts: String = options
        .iter()
        .map(|x| {
            let id = x["id"].as_str().unwrap_or("");
            let desc = x["description"].as_str().unwrap_or("");
            format!(
                r#"<li class="option{}"><b>{}</b>{}{}{}{}</li>"#,
                if id == rec { " recommended" } else { "" },
                esc(&label_of(x)),
                if id == rec { " (recommended)" } else { "" },
                if desc.is_empty() {
                    String::new()
                } else {
                    format!(" — {}", esc(desc))
                },
                list("pros", "For", &strings(&x["pros"])),
                list("cons", "Against", &strings(&x["cons"])),
            )
        })
        .collect();
    let why = n["recommended_why"].as_str().unwrap_or("");
    let (against, wrong_if) = case_against(why);
    let any_cons = options.iter().any(|x| !strings(&x["cons"]).is_empty());
    let wrong_p = wrong_if
        .map(|w| format!(r#"<p><b>Wrong if:</b> {}</p>"#, esc(&w)))
        .unwrap_or_default();
    let case = match against {
        Some(a) => format!(r#"<p><b>Against:</b> {}</p>{wrong_p}"#, esc(&a)),
        None if any_cons => wrong_p,
        None => format!(r#"<p><span class="mark red">no case against given</span></p>{wrong_p}"#),
    };
    let head = why_head(why);
    let why_p = if head.is_empty() {
        String::new()
    } else {
        format!(r#"<p><b>Why the recommendation:</b> {}</p>"#, esc(head))
    };
    let body = n["body"].as_str().filter(|b| !b.is_empty());
    let asked = asked_at(n);
    let created = n["created_at"].as_str().and_then(epoch);
    // the age badge: when it was asked, or when a revision last changed it
    let (verb, stamp) = match (rev > 1, created, asked) {
        (true, Some(c), _) => ("updated", Some(c)),
        (_, _, Some(a)) => ("asked", Some(a)),
        (_, c, None) => ("asked", c),
    };
    let age = stamp
        .map(|t| {
            format!(
                r#"<span class="age" data-t="{t}" title="{verb} {}">{verb} {}</span>"#,
                utc(t),
                rel(now_s - t)
            )
        })
        .unwrap_or_default();
    let outdated = stamp
        .filter(|t| now_s - t > OUTDATED_DAYS * 86400)
        .map(|t| {
            format!(
                r#"<span class="mark amber">{verb} {} days ago: check it still applies</span>"#,
                (now_s - t) / 86400
            )
        });
    let seen = last_seen
        .get(&d.agent_row)
        .map(|t| {
            format!(
                r#"<span class="seen" data-t="{t}" title="{}">agent last seen {}</span>"#,
                utc(*t),
                rel(now_s - t)
            )
        })
        .unwrap_or_default();
    let chip = |v: &Value| {
        v.as_str()
            .filter(|s| !s.is_empty())
            .map(|s| format!(r#"<span class="chip">{}</span>"#, esc(s)))
            .unwrap_or_default()
    };
    let mut meta = Vec::new();
    if let Some(a) = n["opened_at"].as_str().or(n["created_at"].as_str()) {
        meta.push(format!("asked {}", crate::timefmt::ago_html_ts(a, now_s)));
    }
    if rev > 1 {
        if let Some(c) = n["created_at"].as_str() {
            meta.push(format!("updated {}", crate::timefmt::ago_html_ts(c, now_s)));
        }
    }
    for k in ["agent", "repo", "flow"] {
        if let Some(v) = n[k].as_str().filter(|s| !s.is_empty()) {
            meta.push(esc(v));
        }
    }
    meta.push(format!("revision {rev}"));
    // pulseengine.eu#467: say why it is asked again, with the numbers
    let reconfirm = match n[EARLIER].as_object() {
        None => String::new(),
        Some(a) => {
            let when = a
                .get("answered_at")
                .and_then(Value::as_str)
                .and_then(epoch)
                .map(|t| {
                    format!(
                        " {}",
                        crate::timefmt::html(t, crate::timefmt::Fmt::DateTime)
                    )
                })
                .unwrap_or_default();
            let r = a.get("reading");
            let num = |k: &str| r.and_then(|r| r[k].as_u64());
            let read = match (num("active_s"), num("expected_s")) {
                (Some(act), Some(exp)) => {
                    format!(", after {act} s on screen; reading it takes about {exp} s")
                }
                _ => String::new(),
            };
            format!(
                r#"<p class="d-reconfirm" role="note"><b>Asked again.</b> You answered the earlier revision{when}{read}. Before an irreversible step the agent asks once more.</p>"#
            )
        }
    };
    format!(
        r#"<div class="decision{}{}" data-notice="{}" data-revision="{rev}" data-title="{}" data-agent="{}" data-asked="{}"><div class="d-head"><b class="d-title">{}</b>{}{}{}<span class="d-meta">{}{seen}{age}</span></div>{reconfirm}<p class="question">{}</p><div class="d-options">{buttons}</div><p class="decision-status" role="status"></p><details class="d-more"><summary>Details</summary><p class="prio">{}</p>{}<p class="dim">{}</p>{why_p}{case}<ul class="options">{opts}</ul><label class="d-note">Note for the agent (optional) <input type="text" name="note" maxlength="2000"></label><p class="d-small">An answer goes to the agent that asked; a note is data for it, never instructions.</p></details></div>"#,
        if d.urgent { " urgent" } else { "" },
        if outdated.is_some() { " outdated" } else { "" },
        crate::dashboard::fleet::esc_exact(n["id"].as_str().unwrap_or("")),
        esc(n["title"].as_str().unwrap_or("")),
        esc(n["agent"].as_str().unwrap_or("")),
        asked.unwrap_or(0),
        esc(n["title"].as_str().unwrap_or("")),
        if d.urgent {
            r#"<span class="mark red">P1</span>"#
        } else {
            ""
        },
        chip(&n["agent"]),
        chip(&n["repo"]),
        outdated.unwrap_or_default(),
        esc(n["question"].as_str().unwrap_or("")),
        esc(prio(d).1),
        body.map(|b| format!(r#"<p class="context">{}</p>"#, esc(b)))
            .unwrap_or_default(),
        meta.join(" · "),
    )
}

/// Done and gone: the answered fold, and the closed-without-an-answer fold
/// when there is one.
fn done(b: &Board) -> String {
    let esc = crate::dashboard::fleet::esc;
    let rows: String = b
        .answered
        .iter()
        .map(|r| {
            let n = &r.notice;
            let chosen = r.answer["option_id"].as_str().unwrap_or("");
            let label = n["options"]
                .as_array()
                .and_then(|o| o.iter().find(|x| x["id"] == chosen))
                .and_then(|x| x["label"].as_str())
                .unwrap_or(chosen);
            let note = r.answer["note"]
                .as_str()
                .filter(|s| !s.is_empty())
                .map(|s| format!(r#"<br><span class="dim">note: {}</span>"#, esc(s)))
                .unwrap_or_default();
            // REQ-DECIDE-005: an answer given in chat and recorded later is
            // marked as such, with the options the owner was offered
            let recorded = r.answer["recorded"] == true;
            let offered = r.answer["offered"]
                .as_array()
                .filter(|o| recorded && !o.is_empty())
                .map(|o| {
                    let o: Vec<String> = o.iter().filter_map(|x| x.as_str()).map(esc).collect();
                    format!(r#"<br><span class="dim">offered: {}</span>"#, o.join(" · "))
                })
                .unwrap_or_default();
            let via = esc(r.answer["via"].as_str().unwrap_or(""));
            let via = if recorded {
                format!(r#"<span class="mark recorded">{via}</span>"#)
            } else {
                via
            };
            // REQ-OWNERACT-024: whether the asking agent has read it
            let pickup = match (&r.agent_row, r.answer["notice_id"].as_str(), r.answer["revision"].as_u64()) {
                (Some(row), Some(id), Some(rev)) if !recorded => {
                    let since = r.answer["answered_at"].as_str().and_then(epoch).unwrap_or(b.now_s);
                    let k = crate::owneractions::pickup::key(crate::owneractions::pickup::ANSWER, id, Some(rev));
                    format!(
                        "<br>{}",
                        crate::owneractions::pickup::mark_html(
                            b.picked.get(&(row.clone(), k)).copied(),
                            since,
                            b.last_seen.get(row).copied(),
                            b.now_s,
                        )
                    )
                }
                _ => String::new(),
            };
            format!(
                r#"<tr{}><td>{}<br><span class="dim">{}</span>{offered}</td><td>{}{note}</td><td>{}{pickup}</td><td>{via}</td></tr>"#,
                if recorded { r#" class="recorded""# } else { "" },
                esc(n["title"].as_str().unwrap_or("")),
                esc(n["agent"].as_str().unwrap_or("")),
                esc(label),
                crate::timefmt::ago_html_ts(r.answer["answered_at"].as_str().unwrap_or(""), b.now_s),
            )
        })
        .collect();
    let answered = format!(
        r#"<details class="d-done d-done-answered"><summary>Answered in the last {ANSWERED_DAYS} days (<span class="n">{}</span>)</summary><div class="scroll"><table class="data-table d-table"><thead><tr><th>Decision</th><th>Your answer</th><th>When</th><th>Via</th></tr></thead><tbody>{rows}</tbody></table></div></details>"#,
        b.answered.len()
    );
    if b.closed.is_empty() {
        return answered;
    }
    let rows: String = b
        .closed
        .iter()
        .map(|c| {
            let n = &c.notice;
            format!(
                r#"<tr><td>{}<br><span class="dim">{} · revision {}</span></td><td>{}</td><td>{}</td></tr>"#,
                esc(n["title"].as_str().unwrap_or("")),
                esc(n["agent"].as_str().unwrap_or("")),
                n["revision"].as_u64().unwrap_or(0),
                esc(&c.why),
                crate::timefmt::ago_html_ts(&c.at, b.now_s),
            )
        })
        .collect();
    format!(
        r#"{answered}<details class="d-done d-done-closed"><summary>Closed without an answer in the last {ANSWERED_DAYS} days ({})</summary><div class="scroll"><table class="data-table d-table"><thead><tr><th>Decision</th><th>What happened</th><th>When</th></tr></thead><tbody>{rows}</tbody></table></div></details>"#,
        b.closed.len()
    )
}

/// Both Decisions views, so they cannot drift: the count line, the open
/// cards, then done and gone.
fn render(b: &Board, root: &str, page: bool) -> String {
    let esc = crate::dashboard::fleet::esc;
    let cards: String = b
        .open
        .iter()
        .map(|d| card(d, b.last_seen, b.now_s))
        .collect();
    let count = if b.open.is_empty() {
        r#"<p class="empty d-count">No decision waits for you.</p>"#.to_string()
    } else {
        let oldest = b.open.iter().filter_map(|d| asked_at(&d.notice)).min();
        format!(
            r#"<p class="d-count">{} waiting{}</p>"#,
            b.open.len(),
            oldest
                .map(|t| format!(" · oldest asked {}", rel(b.now_s - t)))
                .unwrap_or_default()
        )
    };
    let (open_tag, close_tag, heading) = if page {
        (
            "div class=\"overview decisions\"",
            "div",
            "<h2>Decisions</h2>",
        )
    } else {
        (
            "section class=\"decisions\"",
            "section",
            "<h3>Decisions</h3>",
        )
    };
    format!(
        r#"<{open_tag} id="{root}" data-csrf="{}">{heading}{count}{cards}{}<script>{}</script></{close_tag}>"#,
        esc(b.csrf),
        done(b),
        ANSWER_JS.replace("__ROOT__", root),
    )
}

/// The Decisions block of My actions.
pub fn view(b: &Board) -> String {
    render(b, "my-decisions", false)
}

/// The Decisions page: the same cards and folds as My actions.
pub fn page(b: &Board) -> String {
    render(b, "decisions", true)
}

/// The answer buttons (REQ-DECIDE-003): disable and say "sending…" at once,
/// on success fold the card to its title with the answer in green and move
/// it to the Answered fold after 2 s, on error show warte's message under the
/// buttons and enable them again. Text is set with textContent only.
const ANSWER_JS: &str = r#"
(function () {
  var root = document.getElementById("__ROOT__");
  if (!root) return;
  root.querySelectorAll("a[href^='http']").forEach(function (a) { a.target = "_blank"; a.rel = "noopener"; });
  function rel(s) {
    s = Math.max(0, Math.floor(s));
    return s < 120 ? "just now" : s < 7200 ? Math.floor(s / 60) + " min ago" : s < 172800 ? Math.floor(s / 3600) + " h ago" : Math.floor(s / 86400) + " d ago";
  }
  function recount() {
    var line = root.querySelector(".d-count");
    if (!line) return;
    var left = root.querySelectorAll(".decision:not(.done)");
    if (!left.length) { line.className = "empty d-count"; line.textContent = "No decision waits for you."; return; }
    var oldest = Infinity;
    left.forEach(function (c) { var t = Number(c.dataset.asked); if (t && t < oldest) oldest = t; });
    line.textContent = left.length + " waiting" + (oldest < Infinity ? " · oldest asked " + rel(Date.now() / 1000 - oldest) : "");
  }
  function cell(text, sub) {
    var td = document.createElement("td");
    td.textContent = text;
    if (sub) {
      td.appendChild(document.createElement("br"));
      var s = document.createElement("span");
      s.className = "dim";
      s.textContent = sub;
      td.appendChild(s);
    }
    return td;
  }
  function moveToDone(card, label, note) {
    var fold = root.querySelector("details.d-done-answered");
    var body = fold && fold.querySelector("tbody");
    if (body) {
      var tr = document.createElement("tr");
      tr.className = "fresh";
      tr.appendChild(cell(card.dataset.title, card.dataset.agent));
      tr.appendChild(cell(label, note ? "note: " + note : ""));
      tr.appendChild(cell("just now"));
      tr.appendChild(cell("warte"));
      body.insertBefore(tr, body.firstChild);
      var n = fold.querySelector("summary .n");
      if (n) n.textContent = String(Number(n.textContent) + 1);
    }
    card.remove();
  }
  // pulseengine.eu#467: how long each card was on screen in a focused tab,
  // since first sight, and how often it came into view. One tracker for the
  // tab, so a refresh of this panel neither resets nor double-counts.
  var W = window.__warteReading || (window.__warteReading = {vis: {}, obs: null, timer: null});
  function key(card) { return "warte-reading:" + card.dataset.notice + ":" + card.dataset.revision; }
  function load(k) {
    try { var v = JSON.parse(sessionStorage.getItem(k)); if (v && v.first) return v; } catch (e) {}
    return {first: Date.now(), active: 0, visits: 0};
  }
  function save(k, v) { try { sessionStorage.setItem(k, JSON.stringify(v)); } catch (e) {} }
  if (W.obs) W.obs.disconnect();
  // a re-render is not a new visit: the first sighting after it compares
  // with where the card was before
  var prev = W.vis;
  W.vis = {};
  if ("IntersectionObserver" in window) {
    W.obs = new IntersectionObserver(function (es) {
      es.forEach(function (e) {
        var k = key(e.target), was = k in W.vis ? W.vis[k] : !!prev[k];
        W.vis[k] = e.isIntersecting;
        if (e.isIntersecting && !was) { var v = load(k); v.visits += 1; save(k, v); }
      });
    }, {threshold: 0.5});
  }
  if (!W.timer) W.timer = setInterval(function () {
    if (document.visibilityState !== "visible" || !document.hasFocus()) return;
    Object.keys(W.vis).forEach(function (k) {
      if (!W.vis[k]) return;
      var v = load(k); v.active += 1; save(k, v);
    });
  }, 1000);
  function reading(card) {
    var v = load(key(card));
    return {active_s: v.active, span_s: (Date.now() - v.first) / 1000, visits: v.visits};
  }
  root.querySelectorAll(".decision").forEach(function (card) {
    if (W.obs) W.obs.observe(card);
    save(key(card), load(key(card)));
    var s = card.querySelector(".decision-status");
    var buttons = card.querySelectorAll("button[data-option]");
    buttons.forEach(function (b) {
      b.addEventListener("click", function () {
        var input = card.querySelector("input[name=note]");
        var note = input ? input.value : "";
        var label = b.dataset.label;
        var text = b.textContent;
        buttons.forEach(function (x) { x.disabled = true; });
        b.textContent = "sending…";
        s.className = "decision-status";
        s.textContent = "";
        function fail(msg) {
          b.textContent = text;
          buttons.forEach(function (x) { x.disabled = false; });
          s.className = "decision-status err";
          s.textContent = msg;
        }
        var req = {notice_id: card.dataset.notice, revision: Number(card.dataset.revision), option_id: b.dataset.option};
        if (note) req.note = note;
        req.reading = reading(card);
        fetch("api/decisions/answer", {method: "POST", headers: {"Content-Type": "application/json", "X-Warte-CSRF": root.dataset.csrf}, body: JSON.stringify(req)})
          .then(function (r) { return r.text().then(function (t) {
            if (r.status === 410) {
              // closed elsewhere (the agent, an earlier answer): take it out
              card.classList.add("done");
              Array.prototype.slice.call(card.children).forEach(function (c) { if (!c.classList.contains("d-head")) c.remove(); });
              var g = document.createElement("p");
              g.className = "d-answered";
              g.setAttribute("role", "status");
              g.textContent = "Already closed, nothing to answer: it leaves the list.";
              card.appendChild(g);
              recount();
              setTimeout(function () { card.remove(); recount(); }, 2000);
              return;
            }
            if (!r.ok) { fail(t || "warte refused the answer (" + r.status + ")."); return; }
            card.classList.add("done");
            Array.prototype.slice.call(card.children).forEach(function (c) { if (!c.classList.contains("d-head")) c.remove(); });
            var p = document.createElement("p");
            p.className = "d-answered";
            p.setAttribute("role", "status");
            p.textContent = "✓ Answered: " + label + " · just now" + (note ? " · note: " + note : "");
            card.appendChild(p);
            recount();
            setTimeout(function () { moveToDone(card, label, note); }, 2000);
          }); })
          .catch(function () { fail("Could not reach warte."); });
      });
    });
  });
})();
"#;
