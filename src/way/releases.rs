//! The Releases page: what each project does next, as its rivet files say
//! (REQ-RELEASES-001). Drawn from the reports the way page is drawn from.

use super::plan::{Open, Plan, Planned};
use super::report::{Report, Way};
use crate::dashboard::fleet::esc;
use chrono::{DateTime, Utc};

/// A report older than this many hours is marked.
const OLD_H: i64 = 24;

fn day(t: DateTime<Utc>) -> String {
    t.format("%-d %b %Y, %H:%M").to_string()
}

/// "1 entry", "3 entries".
fn count(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// The steps by the numbers the way gives them; one it does not know by its id.
fn steps(ids: &[String], way: Option<&Way>) -> String {
    let of = |id: &String| {
        let s = way.and_then(|w| w.steps.iter().find(|s| &s.id == id));
        esc(s.map_or(id.as_str(), |s| s.no.as_str()))
    };
    let named: Vec<String> = ids.iter().map(of).collect();
    let word = if named.len() == 1 { "step" } else { "steps" };
    format!("{word} {}", named.join(", "))
}

fn entry(o: &Open, way: Option<&Way>) -> String {
    let guards = match o.guards {
        true => r#" <span class="rl-guard">guards safety or security</span>"#,
        false => "",
    };
    let mut hangs = vec![];
    if !o.steps.is_empty() {
        hangs.push(format!("feeds {}", steps(&o.steps, way)));
    }
    if !o.needed_by.is_empty() {
        let n = count(o.needed_by.len(), "open entry links", "open entries link");
        hangs.push(format!("{n} to it"));
    }
    let hangs = match hangs.is_empty() {
        // no link is no proof that nothing hangs on it
        true => "not recorded what depends on it".to_string(),
        false => hangs.join("; "),
    };
    format!(
        r#"<li><b>{}</b>{guards}<span class="wy-src">{} · {} · {hangs}</span></li>"#,
        esc(&o.title),
        esc(&o.id),
        esc(&o.status)
    )
}

/// The goal in the project's own words, or that there is none.
fn goal(p: &Planned) -> String {
    match (p.goals, p.reached) {
        (0, _) => r#"<p class="rl-none">No goal written down.</p>"#.into(),
        (1, true) => format!(
            r#"<p class="rl-goal">{} <span class="rl-ok">reached</span></p>"#,
            esc(&p.goal)
        ),
        (1, false) => format!(r#"<p class="rl-goal">{}</p>"#, esc(&p.goal)),
        (n, _) => format!(r#"<p class="rl-none">{n} entries say that they are the goal.</p>"#),
    }
}

fn ready(p: &Planned) -> String {
    if p.total == 0 {
        return "no entries besides the goal".into();
    }
    let n = count(p.total, "entry", "entries");
    format!("{n}, {} ready", p.ready)
}

/// What a card keeps folded shut: the open entries and the counts beside them.
fn fold(title: &str, inner: &str) -> String {
    match inner.is_empty() {
        true => format!(r#"<p class="rl-n">{title}</p>"#),
        false => format!(
            r#"<details class="rl-later rl-all"><summary>{title}</summary>{inner}</details>"#
        ),
    }
}

/// The release worked on: its goal first, the entries folded with `loose`.
fn next(p: &Planned, way: Option<&Way>, loose: &str) -> String {
    let rows: String = p.open.iter().map(|o| entry(o, way)).collect();
    let rows = match rows.is_empty() {
        true => rows,
        false => format!(r#"<ul class="rl-open">{rows}</ul>"#),
    };
    let unnamed = p.total - p.ready - p.open.len();
    let cut = match unnamed {
        0 => String::new(),
        n => format!(r#"<p class="wy-src">{n} more are open and not listed here.</p>"#),
    };
    let feeds = match p.steps.is_empty() {
        true => "it feeds no step of the way".to_string(),
        false => format!("feeds {}", steps(&p.steps, way)),
    };
    let feeds = match p.goals {
        1 => format!(r#"<p class="rl-n">{feeds}</p>"#),
        _ => String::new(),
    };
    let done = match p.total {
        0 => 0,
        n => p.ready * 100 / n,
    };
    format!(
        r#"<div class="rl-now">{}</div><h4>Now: {}</h4>{feeds}<div class="rl-bar" aria-hidden="true"><i style="width:{done}%"></i></div>{}"#,
        goal(p),
        esc(&p.version),
        fold(&ready(p), &format!("{rows}{cut}{loose}"))
    )
}

fn later(list: &[Planned], word: &str) -> String {
    if list.is_empty() {
        return String::new();
    }
    let rows: String = list
        .iter()
        .map(|p| {
            format!(
                r#"<li><b>{}</b> <span class="wy-src">{}</span>{}</li>"#,
                esc(&p.version),
                ready(p),
                goal(p)
            )
        })
        .collect();
    format!(
        r#"<details class="rl-later"><summary>{word}: {}</summary><ul>{rows}</ul></details>"#,
        count(list.len(), "release", "releases")
    )
}

fn plan(p: &Plan, way: Option<&Way>) -> String {
    let newest = match p.newest.is_empty() {
        true => "No release is out yet.".to_string(),
        false => format!("Newest release out: {}.", esc(&p.newest)),
    };
    let mut loose = vec![];
    if p.unplanned > 0 {
        let n = count(p.unplanned, "open entry has", "open entries have");
        loose.push(format!("{n} no release"));
    }
    if p.behind > 0 {
        let n = count(p.behind, "entry is", "entries are");
        loose.push(format!("{n} still open in releases that are out"));
    }
    let loose = match loose.is_empty() {
        true => String::new(),
        false => format!(r#"<p class="rl-loose">{}.</p>"#, loose.join("; ")),
    };
    let (now, after) = match p.ahead.split_first() {
        Some((first, rest)) => (next(first, way, &loose), rest),
        None => {
            let other = match loose.is_empty() {
                true => String::new(),
                false => fold("Other open entries", &loose),
            };
            let none = r#"<h4>Now</h4><p class="rl-none">No release is planned.</p>"#;
            (format!("{none}{other}"), &p.ahead[..])
        }
    };
    let rule = match p.coverage {
        true => {
            r#"<p class="wy-src">This project also counts entries as ready by coverage, which only rivet can do: more may be ready than shown.</p>"#
        }
        false => "",
    };
    format!(
        r#"{now}{}{}{rule}<p class="wy-src">{newest}"#,
        later(after, "After that"),
        later(&p.unordered, "Not in order with the newest release")
    )
}

/// The page, from the last reports; `bad` are the projects not read.
pub fn page(reports: &[Report], bad: &[String], note: &str, now: DateTime<Utc>) -> String {
    let way = reports.iter().find_map(|r| r.way.as_ref());
    let mut notes = String::new();
    if !note.trim().is_empty() {
        notes += &format!(r#"<p class="wy-source">{}</p>"#, esc(note.trim()));
    }
    if !bad.is_empty() {
        notes += &format!(
            r#"<p class="wy-warn">Not read so far, so not on this page: {}. A first reading takes a few minutes; if it takes longer, the log says why.</p>"#,
            esc(&bad.join(", "))
        );
    }
    let cards: String = reports
        .iter()
        .map(|r| {
            let trouble = match (r.trouble.is_empty(), (now - r.sent_at).num_hours() >= OLD_H) {
                (false, _) => format!(
                    r#"<p class="wy-warn">Can't be read right now ({}). This is the last state.</p>"#,
                    esc(&r.trouble)
                ),
                (_, true) => {
                    r#"<p class="wy-warn">This is more than a day old.</p>"#.to_string()
                }
                _ => String::new(),
            };
            let unread = match r.unread {
                0 => String::new(),
                n => format!(
                    r#"<p class="wy-warn">{} of this project could not be read, so entries may be missing here.</p>"#,
                    count(n, "file or result", "files or results")
                ),
            };
            let body = match &r.plan {
                Some(p) => plan(p, way),
                None => r#"<p class="wy-warn">Its plan was not read yet.</p><p class="wy-src">"#.into(),
            };
            let commit: String = r.commit.chars().take(8).collect();
            let commit = match commit.is_empty() {
                true => String::new(),
                false => format!(", commit {}", esc(&commit)),
            };
            format!(
                r#"<section class="wy-box rl-card"><h3>{}</h3>{trouble}{unread}{body} Read {} UTC{commit}.</p></section>"#,
                esc(&r.project),
                day(r.sent_at)
            )
        })
        .collect();
    let cards = match cards.is_empty() {
        true => r#"<p class="empty">No project has been read yet.</p>"#.to_string(),
        false => format!(r#"<div class="rl-cards">{cards}</div>"#),
    };
    format!(
        r#"<div class="overview way releases"><h2 class="wy-h">What each project does next</h2>{notes}{cards}<p class="wy-src">Private, for the owner only. The plan is in each project's rivet files on its default branch; this page only shows it.</p></div>"#
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(s: &str) -> DateTime<Utc> {
        s.parse().unwrap()
    }

    fn report(plan: Option<Plan>) -> Report {
        let r = serde_json::json!({"schema_version": 1, "project": "app",
            "sent_at": "2026-12-20T08:00:00Z", "commit": "0123456789abcdef",
            "way": {"goal": "G", "to": "the robot", "steps":
                [{"id": "REQ-2", "no": "5a", "title": "S"}]}});
        let mut r: Report = serde_json::from_value(r).unwrap();
        r.plan = plan;
        r
    }

    fn open(n: usize) -> Open {
        Open {
            id: format!("A-{n}"),
            title: format!("Entry <{n}>"),
            status: "draft".into(),
            ..Open::default()
        }
    }

    fn html(r: Report) -> String {
        page(&[r], &[], "", at("2026-12-20T09:00:00Z"))
    }

    fn planned() -> Plan {
        let mut first = Planned {
            version: "v0.9.0".into(),
            goal: "It crosses the room".into(),
            goals: 1,
            ready: 1,
            total: 8,
            steps: vec!["REQ-2".into(), "REQ-7".into()],
            open: (0..7).map(open).collect(),
            ..Planned::default()
        };
        first.open[0].guards = true;
        first.open[0].needed_by = vec!["B-1".into()];
        first.open[0].steps = vec!["REQ-2".into()];
        let second = Planned {
            version: "v0.10.0".into(),
            total: 1,
            open: vec![open(9)],
            ..Planned::default()
        };
        Plan {
            newest: "v0.8.0".into(),
            ahead: vec![first, second],
            behind: 1,
            unplanned: 12,
            ..Plan::default()
        }
    }

    // rivet: verifies REQ-RELEASES-001
    #[test]
    fn a_card_says_what_is_next_what_is_open_and_what_hangs_on_it() {
        let p = html(report(Some(planned())));
        for part in [
            "Now: v0.9.0",
            "It crosses the room",
            "<summary>8 entries, 1 ready</summary>",
            "feeds steps 5a, REQ-7",
            "guards safety or security",
            "feeds step 5a; 1 open entry links to it",
            "After that: 1 release",
            "1 entry, 0 ready",
            "No goal written down.",
            "12 open entries have no release; 1 entry is still open in releases that are out.",
            "Newest release out: v0.8.0.",
            "Read 20 Dec 2026, 08:00 UTC, commit 01234567.",
        ] {
            assert!(p.contains(part), "{part}: {p}");
        }
        // no recorded link is no proof that nothing depends on it
        assert_eq!(p.matches("not recorded what depends on it").count(), 6);
        // the goal stands first; the entries and the loose counts are folded shut
        let (top, rest) = p
            .split_once(r#"<details class="rl-later rl-all">"#)
            .unwrap();
        let (inside, below) = rest.split_once("</details>").unwrap();
        assert!(top.find("It crosses the room") < top.find("Now: v0.9.0"));
        assert!(!top.contains("Entry ") && !top.contains("have no release"));
        assert_eq!(inside.matches("Entry ").count(), 7, "{p}");
        assert!(inside.contains("12 open entries have no release"));
        assert!(below.contains("After that: 1 release"), "{p}");
        assert!(
            p.contains("Entry &lt;0&gt;") && !p.contains("Entry <"),
            "{p}"
        );
    }

    // rivet: verifies REQ-RELEASES-001
    #[test]
    fn what_could_not_be_read_never_looks_like_nothing_planned() {
        let none = "No release is planned.";
        assert!(html(report(Some(Plan::default()))).contains(none));
        let some = Plan {
            unplanned: 3,
            ..Plan::default()
        };
        let p = html(report(Some(some)));
        assert!(p.contains("Other open entries</summary>") && p.contains(none));
        let p = html(report(None));
        assert!(p.contains("Its plan was not read yet.") && !p.contains(none));
        let mut r = report(Some(Plan::default()));
        (r.unread, r.trouble) = (2, "GitHub answered 502".into());
        let p = html(r);
        assert!(p.contains("2 files or results of this project could not be read"));
        assert!(p.contains("read right now (GitHub answered 502). This is the last state."));
        let p = page(&[], &["tool".into()], "", at("2026-12-20T09:00:00Z"));
        assert!(
            p.contains("Not read so far, so not on this page: tool."),
            "{p}"
        );
        let late = page(
            &[report(Some(planned()))],
            &[],
            "",
            at("2026-12-21T08:00:00Z"),
        );
        assert!(late.contains("more than a day old"), "{late}");
        let mut p = planned();
        p.coverage = true;
        assert!(html(report(Some(p))).contains("more may be ready than shown"));
    }

    // rivet: verifies REQ-RELEASES-001
    #[test]
    fn a_long_list_names_what_it_leaves_out_and_two_goals_are_said() {
        let mut p = planned();
        (p.ahead[0].total, p.ahead[0].goals) = (300, 2);
        let html = html(report(Some(p)));
        assert!(
            html.contains("292 more are open and not listed here."),
            "{html}"
        );
        assert!(
            html.contains("2 entries say that they are the goal."),
            "{html}"
        );
        assert!(!html.contains("feeds steps"), "whose steps is not known");
    }
}
