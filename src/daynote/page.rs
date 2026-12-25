//! The Briefing page (REQ-DAYNOTE-001..003).

use super::collect::{AnswerState, GoalState, Row};
use super::{Answers, Authors, Goal, Note, Round, QUESTIONS};
use crate::dashboard::fleet::esc;
use crate::timefmt::{html as time, Fmt};
use std::collections::{BTreeMap, BTreeSet};

/// Entries of each collection on one page.
const PER_PAGE: i64 = 20;

type Given = Vec<(String, Answers, i64)>;

pub struct Page {
    pub goal: Option<Goal>,
    pub note: Option<Note>,
    pub waiting: (Option<Note>, Option<Goal>),
    pub notes: Vec<Note>,
    pub goals: Vec<Goal>,
    pub weeks: Vec<(Round, Given)>,
    /// Every agent's goal, release and answer; empty for other logins.
    pub agents: Vec<Row>,
    /// Set for the owner role: the buttons and the answers show.
    pub csrf: Option<String>,
    pub first: bool,
    pub without_ok: bool,
    /// What this reader may see of an author's name (REQ-NAMES-002).
    pub authors: Authors,
    /// Names off the public list, to mark in what waits for the owner. None
    /// when warte could not read them.
    pub off_list: Option<BTreeSet<String>>,
    pub now: i64,
}

pub async fn load(
    pool: &sqlx::SqlitePool,
    csrf: Option<String>,
    before: (i64, i64, i64),
    without_ok: bool,
    now: i64,
) -> Result<Page, sqlx::Error> {
    let owner = csrf.is_some();
    let mut weeks = vec![];
    if owner {
        for r in super::rounds(pool, before.2, PER_PAGE).await? {
            let a = super::answers(pool, r.round).await?;
            weeks.push((r, a));
        }
    }
    let mut p = Page {
        goal: super::current_goal(pool).await?,
        note: super::current_note(pool).await?,
        waiting: super::waiting(pool).await?,
        notes: super::notes(pool, before.0, PER_PAGE, !owner).await?,
        goals: super::goals(pool, before.1, PER_PAGE, !owner).await?,
        weeks,
        agents: if owner {
            super::collect::rows(pool, now).await?
        } else {
            vec![]
        },
        csrf,
        first: before == (i64::MAX, i64::MAX, i64::MAX),
        without_ok,
        authors: Authors::everyone(),
        off_list: None,
        now,
    };
    if !owner {
        // what the owner has not let out is not for other logins
        p.waiting = (None, None);
    }
    Ok(p)
}

fn lines(l: &[String]) -> String {
    let l: String = l.iter().map(|x| format!("<li>{}</li>", esc(x))).collect();
    format!(r#"<ul class="dn-lines">{l}</ul>"#)
}

/// The author; the owner is "you" only on the owner's own page.
fn by(p: &Page, b: &Option<String>) -> String {
    match b {
        None if p.csrf.is_some() => "you".into(),
        None => "the owner".into(),
        Some(a) => esc(p.authors.name(a)),
    }
}

/// What the owner should know before a yes: who reads it, and which names in
/// it warte knows to be off the public list.
fn before_yes(p: &Page, text: &[&str]) -> String {
    let Some(off) = &p.off_list else {
        return r#"<p class="mark amber">warte could not check the names in this text. Look for names of private repositories yourself.</p><p class="dim">Every agent reads this and may pass it on.</p>"#.into();
    };
    let off = super::named(text.iter().copied(), off);
    let mark = match off.is_empty() {
        true => String::new(),
        false => format!(
            r#"<p class="mark amber">Not on the list of public repositories: {}.</p>"#,
            esc(&off.join(", "))
        ),
    };
    format!(
        r#"{mark}<p class="dim">Every agent reads this and may pass it on. warte marks only names of agents and of their repositories.</p>"#
    )
}

fn at(t: i64) -> String {
    time(t, Fmt::DateTime)
}

/// Yes and No for the version on screen.
fn verdict(subject: &str, version: i64, yes: &str, no: &str) -> String {
    format!(
        r#"<p class="dn-go"><button type="button" class="btn-small dn-yes" data-verdict="{subject}" data-version="{version}" data-ok="1">{yes}</button> <button type="button" class="btn-small" data-verdict="{subject}" data-version="{version}">{no}</button> <span class="dn-status" role="status"></span></p>"#
    )
}

fn goal(p: &Page) -> String {
    let mut h = match &p.goal {
        Some(g) => format!(
            r#"<p class="dn-goal">{}</p><p class="dim">In force since {}.</p>"#,
            esc(&g.text),
            at(g.out_at().unwrap_or(g.at))
        ),
        None => r#"<p class="empty">No shared goal is confirmed yet.</p>"#.into(),
    };
    if let Some(g) = &p.waiting.1 {
        h.push_str(&format!(
            r#"<div class="dn-wait"><h4>Proposed by {}, {}</h4><p class="dn-goal">{}</p>{}{}</div>"#,
            by(p, &g.by),
            at(g.at),
            esc(&g.text),
            before_yes(p, &[&g.text]),
            verdict("goal", g.version, "Make this the goal", "Keep the old one")
        ));
    }
    if p.csrf.is_some() {
        h.push_str(&format!(
            r#"<details class="dn-edit"><summary>Write the goal yourself</summary><form data-do="goal"><label>One sentence, at most {} characters<input type="text" name="text" maxlength="{0}" value="{}"></label><p class="dn-go"><button type="submit" class="btn-small">Set the goal</button> <span class="dn-status" role="status"></span></p></form></details>"#,
            super::LINE_MAX,
            p.goal.as_ref().map(|g| esc(&g.text)).unwrap_or_default()
        ));
    }
    format!(r#"<section class="panel dn"><h3>Shared goal</h3>{h}</section>"#)
}

fn note(p: &Page) -> String {
    let mut h = String::new();
    if let Some(n) = &p.waiting.0 {
        h.push_str(&format!(
            r#"<div class="dn-wait"><h4>Waits for you: written by {}, {}</h4>{}<p class="dim">No agent sees this before you send it.</p>{}{}</div>"#,
            by(p, &n.by),
            at(n.at),
            lines(&n.lines),
            before_yes(p, &n.lines.iter().map(String::as_str).collect::<Vec<_>>()),
            verdict("note", n.version, "Send to all agents", "Don't send")
        ));
    }
    match (&p.note, p.note.as_ref().and_then(|n| n.valid_until())) {
        (Some(n), Some(until)) => {
            let old = if p.now >= until {
                r#"<p class="mark amber">Outdated: agents are told to ask for the current one.</p>"#
            } else {
                ""
            };
            h.push_str(&format!(
                r#"<h4>What the agents read now</h4>{old}{}<p class="dim">Written by {}, sent {}, valid until {}.{}</p>"#,
                lines(&n.lines),
                by(p, &n.by),
                at(n.out_at().unwrap_or(n.at)),
                at(until),
                if n.without_ok { " It went out without the owner's OK." } else { "" },
            ));
            if n.without_ok && p.csrf.is_some() {
                h.push_str(&format!(
                    r#"<p class="dn-go"><button type="button" class="btn-small" data-verdict="note" data-version="{}">Take it back</button> <span class="dim">Agents then read the note before it. A session that has read this one keeps it until its next start.</span> <span class="dn-status" role="status"></span></p>"#,
                    n.version
                ));
            }
        }
        _ => h.push_str(r#"<p class="empty">No note has gone out yet.</p>"#),
    }
    if p.csrf.is_some() {
        let start = p.waiting.0.as_ref().or(p.note.as_ref());
        h.push_str(&format!(
            r#"<details class="dn-edit"><summary>Correct it or write a new one</summary><form data-do="note"><label>Up to {} lines of {} characters<textarea name="lines" rows="6">{}</textarea></label><p class="dim">It goes to all agents at once. The earlier version stays in the collection.</p><p class="dim">Agents pass on what they read here. Leave out names that must not appear in public, such as private repositories or machines; warte does not check for them.</p><p class="dn-go"><button type="submit" class="btn-small">Send to all agents</button> <span class="dn-status" role="status"></span></p></form></details>"#,
            super::LINES_MAX,
            super::LINE_MAX,
            start.map(|n| esc(&n.lines.join("\n"))).unwrap_or_default()
        ));
        h.push_str(if p.without_ok {
            r#"<p class="dim">Setting: the daily lines go out without your OK; a changed goal always waits for you.</p>"#
        } else {
            r#"<p class="dim">Setting: nothing goes out without your OK.</p>"#
        });
    }
    format!(r#"<section class="panel dn"><h3>Today</h3>{h}</section>"#)
}

/// The way back at a glance: one row per agent, what needs a look in amber.
fn agents(p: &Page) -> String {
    if p.csrf.is_none() || !p.first {
        return String::new();
    }
    let amber = |s: String| format!(r#"<span class="mark amber">{s}</span>"#);
    let row = |r: &Row| {
        let now = r.goal_now.unwrap_or(0);
        let goal = match (r.goal, r.goal_version) {
            (GoalState::NoGoal, _) => "no goal in force".into(),
            (GoalState::Current, _) => {
                format!("version {now}, read {}", at(r.goal_read_at.unwrap_or(0)))
            }
            (GoalState::Old, Some(v)) => amber(format!("still version {v}, now {now}")),
            _ => amber("not read yet".into()),
        };
        let release = match &r.next_release {
            None => amber("not reported".into()),
            Some(x) => {
                let s = format!(
                    "{}: {} of {} ready, {}",
                    esc(&x.release),
                    x.ready,
                    x.total,
                    at(x.at)
                );
                if x.old {
                    format!("{s} {}", amber("older than a week".into()))
                } else if x.done() {
                    format!("{s} {}", amber("complete: name the next one".into()))
                } else if x.total < 1 {
                    format!("{s} {}", amber("nothing planned but the goal".into()))
                } else {
                    s
                }
            }
        };
        let own = match r.next_release.as_ref().map(|x| (x, x.goal.as_ref())) {
            Some((x, Some(g))) => {
                let state = if x.reached_too_early() {
                    amber("reached, but items are open".into())
                } else if x.goal_reached {
                    "reached".into()
                } else if x.only_goal_open() {
                    "goal not confirmed yet".into()
                } else {
                    "not reached".into()
                };
                format!("{} ({state})", esc(g))
            }
            _ => amber("missing".into()),
        };
        let answer = match r.answer {
            AnswerState::NotAsked => "not asked".into(),
            AnswerState::Missing => amber("missing".into()),
            AnswerState::Answered => format!("answered {}", at(r.answered_at.unwrap_or(0))),
        };
        format!(
            r#"<tr><td data-label="Agent"><b>{}</b></td><td data-label="Goal">{goal}</td><td data-label="Next release">{release}</td><td data-label="Its own goal">{own}</td><td data-label="Week answer">{answer}</td></tr>"#,
            esc(&r.agent)
        )
    };
    let body = if p.agents.is_empty() {
        r#"<p class="empty">No agent gave a sign of life in the last 7 days.</p>"#.into()
    } else {
        format!(
            r#"<p>{} of {} need a look.</p><table class="data-table dn-table"><thead><tr><th>Agent</th><th>Goal it last read</th><th>Next release</th><th>Its own goal for it</th><th>Week answer</th></tr></thead><tbody>{}</tbody></table><p class="dim">Read means that a session of this agent printed the goal. The release numbers and the agent's own goal come from rivet in its repository, at the time shown; they are changed there. The goal is not counted in the numbers.</p>"#,
            p.agents.iter().filter(|r| r.needs_a_look()).count(),
            p.agents.len(),
            p.agents.iter().map(row).collect::<String>()
        )
    };
    format!(r#"<section class="panel dn"><h3>Agents</h3>{body}</section>"#)
}

fn week(r: &Round, given: &Given, now: i64, open: bool) -> String {
    let mut newest: BTreeMap<&str, Vec<&(String, Answers, i64)>> = BTreeMap::new();
    for a in given {
        newest.entry(&a.0).or_default().push(a);
    }
    let missing: BTreeSet<&str> = r
        .asked
        .iter()
        .map(String::as_str)
        .filter(|a| !newest.contains_key(a))
        .collect();
    let answers: String = newest
        .iter()
        .map(|(agent, v)| {
            let one = |x: &(String, Answers, i64)| -> String {
                QUESTIONS
                    .iter()
                    .map(|(f, q)| format!("<dt>{q}</dt><dd>{}</dd>", esc(x.1.get(f))))
                    .collect()
            };
            let earlier: String = v[1..]
                .iter()
                .map(|x| {
                    format!(
                        "<details><summary>Earlier version, {}</summary><dl>{}</dl></details>",
                        at(x.2),
                        one(x)
                    )
                })
                .collect();
            format!(
                r#"<details class="dn-agent"{}><summary><b>{}</b> <span class="dim">{}</span></summary><dl>{}</dl>{earlier}</details>"#,
                if open { " open" } else { "" },
                esc(agent),
                at(v[0].2),
                one(v[0])
            )
        })
        .collect();
    let missing = if missing.is_empty() {
        String::new()
    } else {
        format!(
            r#"<p class="dn-missing"><b>{}:</b> {}</p>"#,
            if r.open(now) {
                "Not answered yet"
            } else {
                "Not answered"
            },
            esc(&missing.into_iter().collect::<Vec<_>>().join(", "))
        )
    };
    format!(
        "<p>Asked {}. {} of {} answered.</p>{missing}{answers}",
        at(r.at),
        newest.len(),
        r.asked.len()
    )
}

fn weeks(p: &Page) -> String {
    if p.csrf.is_none() {
        return String::new();
    }
    let body = match p.weeks.first().filter(|_| p.first) {
        Some((r, g)) => week(r, g, p.now, true),
        None if !p.first => {
            r##"<p><button type="button" class="btn-small" hx-get="api/dashboard/day-note-partial" hx-target="#content" hx-swap="innerHTML">To the newest</button></p>"##.into()
        }
        None => r#"<p class="empty">The agents have not been asked yet.</p>"#.into(),
    };
    let q: String = QUESTIONS
        .iter()
        .map(|q| format!("<li>{}</li>", q.1))
        .collect();
    format!(
        r#"<section class="panel dn"><h3>Week answers</h3>{body}<details class="dn-edit"><summary>Ask the agents</summary><ol>{q}</ol><p class="dim">Asks every agent that gave a sign of life in the last 7 days. A session that has ended is not asked. At most once every 6 days.</p><form data-do="ask"><p class="dn-go"><button type="submit" class="btn-small">Ask now</button> <span class="dn-status" role="status"></span></p></form></details></section>"#
    )
}

fn state(out: Option<i64>, v: Option<super::Verdict>) -> &'static str {
    match (out, v) {
        (Some(_), _) => "sent",
        (None, Some(_)) => "not sent",
        (None, None) => "not decided",
    }
}

fn more(key: &str, last: Option<i64>, n: usize) -> String {
    match last {
        Some(v) if n as i64 == PER_PAGE => format!(
            r##"<p><button type="button" class="btn-small" hx-get="api/dashboard/day-note-partial?{key}={v}" hx-target="#content" hx-swap="innerHTML">Earlier</button></p>"##
        ),
        _ => String::new(),
    }
}

fn collection(p: &Page) -> String {
    let notes: String = p
        .notes
        .iter()
        .map(|n| {
            format!(
                r#"<details><summary>{} · version {} · {} · {}</summary>{}</details>"#,
                at(n.at),
                n.version,
                by(p, &n.by),
                if n.without_ok && n.verdict.is_some() {
                    "taken back"
                } else {
                    state(n.out_at(), n.verdict)
                },
                lines(&n.lines)
            )
        })
        .collect();
    let goals: String = p
        .goals
        .iter()
        .map(|g| {
            let s = match state(g.out_at(), g.verdict) {
                "sent" => "confirmed",
                "not sent" => "refused",
                s => s,
            };
            format!(
                "<li>{} · version {} · {} · {s}<br>{}</li>",
                at(g.at),
                g.version,
                by(p, &g.by),
                esc(&g.text)
            )
        })
        .collect();
    let weeks: String = p
        .weeks
        .iter()
        .skip(usize::from(p.first))
        .map(|(r, g)| {
            format!(
                "<details><summary>Week answers, asked {}</summary>{}</details>",
                at(r.at),
                week(r, g, p.now, false)
            )
        })
        .collect();
    let (none_note, none_goal) = if p.first {
        (
            r#"<p class="empty">None yet.</p>"#,
            r#"<li class="empty">None yet.</li>"#,
        )
    } else {
        (
            r#"<p class="empty">Nothing older.</p>"#,
            r#"<li class="empty">Nothing older.</li>"#,
        )
    };
    format!(
        r#"<section class="panel dn"><h3>Collection</h3><p class="dim">Everything stays as it was written; a correction is a new version.</p><h4>Notes</h4>{}{}<h4>Goals</h4><ul class="dn-goals">{}</ul>{}{}{}</section>"#,
        if notes.is_empty() { none_note } else { &notes },
        more("notes", p.notes.last().map(|n| n.version), p.notes.len()),
        if goals.is_empty() { none_goal } else { &goals },
        more("goals", p.goals.last().map(|g| g.version), p.goals.len()),
        if weeks.is_empty() {
            String::new()
        } else {
            format!("<h4>Earlier weeks</h4>{weeks}")
        },
        more("weeks", p.weeks.last().map(|w| w.0.round), p.weeks.len()),
    )
}

pub fn html(p: &Page) -> String {
    format!(
        r#"<div class="overview daynote" id="daynote" data-csrf="{}"><h2>Briefing</h2>{}{}{}{}{}<script>{}</script></div>"#,
        esc(p.csrf.as_deref().unwrap_or("")),
        goal(p),
        note(p),
        agents(p),
        weeks(p),
        collection(p),
        if p.csrf.is_some() { JS } else { "" }
    )
}

const JS: &str = r##"(function () {
  var root = document.getElementById("daynote");
  if (!root) return;
  function send(body, at) {
    var st = at.querySelector(".dn-status"), bs = root.querySelectorAll("button");
    bs.forEach(function (b) { b.disabled = true; });
    st.textContent = "sending…";
    // typed text that this press did not send; a reload would drop it
    function typed() {
      return Array.prototype.some.call(root.querySelectorAll("input,textarea"), function (f) { return !at.contains(f) && f.value !== f.defaultValue; });
    }
    function fail(t) { bs.forEach(function (b) { b.disabled = false; }); st.textContent = t; }
    fetch("api/day-note", {method: "POST", headers: {"Content-Type": "application/json", "X-Warte-CSRF": root.dataset.csrf}, body: JSON.stringify(body)})
      .then(function (r) {
        if (!r.ok) return r.text().then(function (t) { fail("Not saved: " + t); });
        st.textContent = "Saved.";
        if (!document.body.contains(root)) return; // another view is open
        if (typed()) {
          bs.forEach(function (b) { b.disabled = at.contains(b); });
          st.textContent = "Saved. The page shows it once your other text is sent.";
          return;
        }
        if (window.htmx) htmx.ajax("GET", "api/dashboard/day-note-partial", "#content");
      })
      .catch(function () { fail("Could not reach warte."); });
  }
  root.querySelectorAll("button[data-verdict]").forEach(function (b) {
    b.addEventListener("click", function () {
      send({do: "verdict", subject: b.dataset.verdict, version: Number(b.dataset.version), ok: b.dataset.ok === "1"}, b.parentNode);
    });
  });
  root.querySelectorAll("form[data-do]").forEach(function (f) {
    f.addEventListener("submit", function (e) {
      e.preventDefault();
      var body = {do: f.dataset.do};
      if (f.lines) body.lines = f.lines.value.split("\n").map(function (l) { return l.trim(); }).filter(Boolean);
      if (f.text) body.text = f.text.value;
      send(body, f);
    });
  });
})();"##;
