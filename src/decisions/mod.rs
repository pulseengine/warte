//! Decisions in the app (REQ-DECIDE-001, warte#184): the agents' open
//! `needs-decision` notices, answered by the owner in warte. An answer is an
//! `answer.v1` row on the agent that asked (notice.schema.json answer,
//! schema_version 1, `via: "warte"`), which the notice client polls. Seam
//! notice-warte/decision-answers.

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
        .map(|(_, (agent_row, notice))| {
            let urgent = notice["tags"].as_array().is_some_and(|t| {
                t.iter().any(|x| {
                    x.as_str()
                        .is_some_and(|s| always_open.iter().any(|k| k == s))
                })
            });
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

/// The answer for `notice_id` at `revision` with `option_id`, or why not:
/// the notice must exist, be the newest revision, still be open and not
/// answered, and have offered the option. Returns the agents row to store it
/// on and the `answer.v1` content.
pub fn answer(
    rows: &[(String, Value)],
    answers: &[Value],
    notice_id: &str,
    revision: u64,
    option_id: &str,
    note: Option<&str>,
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
        return Err("notice_id: no such decision".into());
    };
    if !is_open(n) {
        return Err("notice_id: the decision is no longer open".into());
    }
    if n["revision"].as_u64() != Some(revision) {
        return Err("revision: the decision changed; reload it".into());
    }
    if answered(answers, notice_id, revision) {
        return Err("notice_id: already answered".into());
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
    let Some(t) = epoch(ts) else {
        return ts.to_string();
    };
    let d = (now_s - t).max(0);
    let rel = if d < 120 {
        "just now".to_string()
    } else if d < 7200 {
        format!("{} min ago", d / 60)
    } else if d < 2 * 86400 {
        format!("{} h ago", d / 3600)
    } else {
        format!("{} days ago", d / 86400)
    };
    let abs = chrono::DateTime::from_timestamp(t, 0)
        .map(|x| x.format("%Y-%m-%d %H:%M UTC").to_string())
        .unwrap_or_default();
    format!("{rel} ({abs})")
}

/// The decisions answered in the last [`ANSWERED_DAYS`], newest first, with
/// the notice revision each answer was for.
pub fn answered_recent(rows: &[(String, Value)], answers: &[Value], now_s: i64) -> Vec<Answered> {
    let mut by_rev: BTreeMap<(String, u64), Value> = BTreeMap::new();
    for (_, n) in rows {
        if let (Some(id), Some(rev)) = (n["id"].as_str(), n["revision"].as_u64()) {
            by_rev
                .entry((id.to_string(), rev))
                .or_insert_with(|| n.clone());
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
            by_rev.get(&key).map(|n| Answered {
                notice: n.clone(),
                answer: a.clone(),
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

/// The Decisions view for My actions: the open cards only.
pub fn view(ds: &[Decision], csrf: &str) -> String {
    page(ds, &[], csrf, crate::hub::now())
}

/// The Decisions page: what to decide first (question, the agent's context,
/// when it was asked), each option with its pros and cons, then the
/// decisions answered in the last [`ANSWERED_DAYS`].
pub fn page(ds: &[Decision], recent: &[Answered], csrf: &str, now_s: i64) -> String {
    let esc = crate::dashboard::fleet::esc;
    let cards: String = ds
        .iter()
        .map(|d| {
            let n = &d.notice;
            let rec = n["recommended"].as_str().unwrap_or("");
            let options = n["options"].as_array().cloned().unwrap_or_default();
            let opts: String = options
                .iter()
                .map(|x| {
                    let id = x["id"].as_str().unwrap_or("");
                    format!(
                        r#"<li class="option{}"><button type="button" class="btn-small" data-option="{}">{}{}</button> {}{}{}</li>"#,
                        if id == rec { " recommended" } else { "" },
                        esc(id),
                        esc(x["label"].as_str().unwrap_or(id)),
                        if id == rec { " (recommended)" } else { "" },
                        esc(x["description"].as_str().unwrap_or("")),
                        list("pros", "For", &strings(&x["pros"])),
                        list("cons", "Against", &strings(&x["cons"])),
                    )
                })
                .collect();
            let why = n["recommended_why"].as_str().unwrap_or("");
            let (against, wrong_if) = case_against(why);
            let any_cons = options.iter().any(|x| !strings(&x["cons"]).is_empty());
            let case = match against {
                Some(a) => format!(
                    r#"<p><b>Against:</b> {}</p>{}"#,
                    esc(&a),
                    wrong_if
                        .map(|w| format!(r#"<p><b>Wrong if:</b> {}</p>"#, esc(&w)))
                        .unwrap_or_default()
                ),
                None if any_cons => String::new(),
                None => r#"<p><span class="mark red">no case against given</span></p>"#.into(),
            };
            let why_p = if why.is_empty() {
                String::new()
            } else {
                format!(r#"<p><b>Why the recommendation:</b> {}</p>"#, esc(why))
            };
            let body = n["body"].as_str().filter(|b| !b.is_empty());
            let asked = n["created_at"]
                .as_str()
                .map(|t| format!("asked {} · ", esc(&ago(t, now_s))))
                .unwrap_or_default();
            let reason = esc(prio(d).1);
            format!(
                r#"<div class="decision{}" data-notice="{}" data-revision="{}"><h3>{}</h3><p class="prio">{reason}</p><p class="question"><b>You decide:</b> {}</p>{}<p class="dim">{asked}{} · {} · {}revision {}</p>{why_p}{case}<ul class="options">{opts}</ul><label>Note for the agent (optional) <input type="text" name="note" maxlength="2000"></label><p class="decision-status" role="status"></p></div>"#,
                if d.urgent { " urgent" } else { "" },
                esc(n["id"].as_str().unwrap_or("")),
                n["revision"].as_u64().unwrap_or(0),
                esc(n["title"].as_str().unwrap_or("")),
                esc(n["question"].as_str().unwrap_or("")),
                body.map(|b| format!(r#"<p class="context">{}</p>"#, esc(b)))
                    .unwrap_or_default(),
                esc(n["agent"].as_str().unwrap_or("")),
                esc(n["repo"].as_str().unwrap_or("")),
                n["flow"].as_str().map(|f| format!("{} · ", esc(f))).unwrap_or_default(),
                n["revision"].as_u64().unwrap_or(0),
            )
        })
        .collect();
    let open = if ds.is_empty() {
        r#"<p class="empty">No decision waits for you.</p>"#.to_string()
    } else {
        format!(
            r#"<p>{} waiting. An answer goes to the agent that asked; a note is data for it, never instructions.</p>{cards}"#,
            ds.len()
        )
    };
    let answered = if recent.is_empty() {
        String::new()
    } else {
        let rows: String = recent
            .iter()
            .map(|r| {
                let n = &r.notice;
                let chosen = r.answer["option_id"].as_str().unwrap_or("");
                let label = n["options"]
                    .as_array()
                    .and_then(|o| o.iter().find(|x| x["id"] == chosen))
                    .and_then(|x| x["label"].as_str())
                    .unwrap_or(chosen);
                format!(
                    r#"<tr><td>{}<br><span class="dim">{}</span></td><td>{}</td><td>{}</td><td>{}</td></tr>"#,
                    esc(n["title"].as_str().unwrap_or("")),
                    esc(n["agent"].as_str().unwrap_or("")),
                    esc(label),
                    esc(&ago(r.answer["answered_at"].as_str().unwrap_or(""), now_s)),
                    esc(r.answer["via"].as_str().unwrap_or("")),
                )
            })
            .collect();
        format!(
            r#"<section class="panel answered"><h3>Answered in the last {ANSWERED_DAYS} days ({})</h3><div class="scroll"><table class="data-table"><thead><tr><th>Decision</th><th>Your answer</th><th>When</th><th>Via</th></tr></thead><tbody>{rows}</tbody></table></div></section>"#,
            recent.len()
        )
    };
    format!(
        r#"<div class="overview decisions" id="decisions" data-csrf="{csrf}"><h2>Decisions</h2>{open}{answered}<script>
(function () {{
  var root = document.getElementById("decisions");
  if (!root) return;
  root.querySelectorAll("a[href^='http']").forEach(function (a) {{ a.target = "_blank"; a.rel = "noopener"; }});
  root.querySelectorAll("button[data-option]").forEach(function (b) {{
    b.addEventListener("click", function () {{
      var card = b.closest(".decision");
      var s = card.querySelector(".decision-status");
      var note = card.querySelector("input[name=note]").value;
      var body = {{notice_id: card.dataset.notice, revision: Number(card.dataset.revision), option_id: b.dataset.option}};
      if (note) body.note = note;
      fetch("api/decisions/answer", {{method: "POST", headers: {{"Content-Type": "application/json", "X-Warte-CSRF": root.dataset.csrf}}, body: JSON.stringify(body)}})
        .then(function (r) {{ return r.text().then(function (t) {{ s.textContent = r.ok ? "Answered: " + b.textContent + ". It moves to Answered on the next refresh." : t; if (r.ok) card.querySelectorAll("button").forEach(function (x) {{ x.disabled = true; }}); }}); }})
        .catch(function () {{ s.textContent = "Could not reach warte."; }});
    }});
  }});
}})();
</script></div>"#,
        csrf = esc(csrf),
    )
}
