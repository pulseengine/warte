//! The page "The way" (REQ-WAY-001): the far goal, the steps, the releases
//! that feed them, the recorded files, what moved, what holds up the rest and
//! where the effort went. One list of steps is the rising line on a wide
//! screen and a plain list on a phone.

use super::report::{Entry, Report, Step, Way, Week};
use super::{state, Outcome, Place, Record, Stage, State};
use crate::dashboard::fleet::esc;
use chrono::{DateTime, Utc};
use std::collections::BTreeMap;

/// A report older than this is marked.
const OLD_H: i64 = 24;
/// Rows in "What moved": shown at once, and with the folded ones.
const MOVED_FIRST: usize = 4;
const MOVED_MAX: usize = 24;
/// How many entries that were not understood are listed per project.
const PROBLEMS_MAX: usize = 20;

fn day(t: DateTime<Utc>) -> String {
    t.format("%-d %b").to_string()
}

fn full_day(t: DateTime<Utc>) -> String {
    t.format("%-d %B %Y").to_string()
}

fn place(p: Place) -> (&'static str, &'static str) {
    match p {
        Place::Computer => ("at-computer", "computer"),
        Place::Emulator => ("at-emulator", "emulator"),
        Place::Practice => ("at-practice", "practice board"),
        Place::Board => ("at-board", "real board"),
    }
}

/// Where a record says it ran: a known place in its words, any other as it is.
fn ran_on(r: &Record) -> String {
    match Place::parse(&r.environment) {
        Some(p) => place(p).1.into(),
        None if r.environment.trim().is_empty() => "place not recorded".into(),
        None if r.environment == "board" => "board, which one is not recorded".into(),
        None => esc(&r.environment),
    }
}

/// The same as a tag, in the place's colour only when the record also names
/// its version (REQ-WAY-002).
fn tag(r: &Record) -> String {
    let class = r.proven_place().map_or("none", |p| place(p).0);
    format!(r#"<span class="wy-tag {class}">{}</span>"#, ran_on(r))
}

/// A version nobody can look up in the project is said to be one, and so is
/// one that could not be looked for: the result keeps its colour (REQ-WAY-005).
fn off_main(e: &Entry) -> &'static str {
    let c = e.record.commit.trim();
    let commit = (7..=64).contains(&c.len()) && c.bytes().all(|b| b.is_ascii_hexdigit());
    match e.on_main {
        Some(false) => {
            r#" · <span class="wy-old">this version isn't in the project's main branch</span>"#
        }
        None if commit => {
            r#" · <span class="wy-old">couldn't check whether this version is in the project's main branch</span>"#
        }
        _ => "",
    }
}

/// The date of a record, its commit where one is recorded, and a mark on an
/// older version. What is missing is said in the fold-out ([`rests`]).
fn when(e: &Entry) -> String {
    let commit: String = e.record.commit.trim().chars().take(8).collect();
    let commit = match commit.as_str() {
        "" => String::new(),
        c => format!(" · {}", esc(c)),
    };
    let old = match e.in_newest {
        Some(false) => r#" · <span class="wy-old">older version</span>"#,
        _ => "",
    };
    format!("{}{commit}{old}{}", day(e.record.at), off_main(e))
}

/// Why a result lends no colour although it names place and commit.
fn doubt(e: &Entry) -> String {
    match e.record.doubt.trim() {
        "" => String::new(),
        d => format!(
            r#"<span class="wy-src wy-lim wy-doubt">No colour: {}.</span>"#,
            esc(d)
        ),
    }
}

/// What a result does not show, as its own line.
/// What a run says of itself, always in sight: a known fault may stand there.
fn figures(e: &Entry) -> String {
    match e.figures.trim() {
        "" => String::new(),
        f => format!(" ({})", esc(f)),
    }
}

fn limits(e: &Entry) -> String {
    let said = match e.limits.trim() {
        "" => String::new(),
        l => format!(r#"<span class="wy-src wy-lim">{}</span>"#, esc(l)),
    };
    doubt(e) + &said
}

/// The run file on GitHub, and the CI run that confirms the result.
fn source(e: &Entry) -> String {
    let mut s = String::new();
    if e.link.starts_with("https://") {
        s += &format!(
            r#" · <a href="{}" target="_blank" rel="noopener">record</a>"#,
            esc(&e.link)
        );
    }
    if e.seen_run.is_some() {
        s += " · confirmed by its CI run";
    } else if e.run_unknown {
        s += " · its CI run could not be checked";
    }
    s
}

/// The date, commit and version of a record: every state shows them.
fn rests(e: &Entry) -> String {
    let commit = match e.record.commit.trim() {
        "" => "commit not recorded".to_string(),
        c => esc(&c.chars().take(8).collect::<String>()),
    };
    let version = match e.in_newest {
        Some(true) => "",
        Some(false) => r#" · <span class="wy-old">older version</span>"#,
        None => " · version not compared",
    };
    let off = off_main(e);
    format!("{} · {commit}{version}{off}{}", day(e.record.at), source(e))
}

const NUMBERS: [&str; 13] = [
    "none", "one", "two", "three", "four", "five", "six", "seven", "eight", "nine", "ten",
    "eleven", "twelve",
];

fn number(n: usize) -> String {
    NUMBERS.get(n).map_or(n.to_string(), |w| w.to_string())
}

fn upper(s: &str) -> String {
    let mut c = s.chars();
    let first = c.next().map(|f| f.to_uppercase().to_string());
    first.unwrap_or_default() + c.as_str()
}

/// The sentence on top, counted from the states.
fn headline(way: &Way, states: &[State]) -> String {
    let of = |s: Stage| states.iter().filter(|x| x.stage == s).count();
    let (n, failing) = (states.len(), of(Stage::Failing));
    let begun = n - of(Stage::Never);
    let has = |k: usize| if k == 1 { "has" } else { "have" };
    // no word on "passed": a step as a whole is not judged yet (REQ-WAY-007)
    if begun == 0 {
        return format!(
            "None of the {} steps to {} has begun yet.",
            number(n),
            way.to
        );
    }
    let mut s = format!(
        "{} of the {} steps to {} {} begun",
        upper(&number(begun)),
        number(n),
        way.to,
        has(begun)
    );
    s += &match failing {
        0 => String::new(),
        1 if begun == 1 => "; it failed its last test".into(),
        f => format!(
            "; {} of them failed {} last test",
            number(f),
            if f == 1 { "its" } else { "their" }
        ),
    };
    s += ".";
    s
}

/// The circle of a step: dashed when nothing ran, half when begun, full with a
/// ring when its last test failed.
fn circle(s: &State) -> String {
    let class = match s.stage {
        Stage::Never => "never",
        Stage::Begun => "begun",
        Stage::Failing => "begun failing",
    };
    let at = s.place.map(|p| format!(" {}", place(p).0));
    let at = at.unwrap_or_default();
    format!(r#"<i class="wy-dot {class}{at}" aria-hidden="true"></i>"#)
}

fn in_words(s: &State, e: Option<&Entry>, unsure: bool, rest: fn(&Entry) -> String) -> String {
    let Some(e) = e else {
        return if unsure { UNREAD } else { "no evidence" }.into();
    };
    // the place, the date and the version are of one and the same result
    let at = ran_on(&e.record);
    // a failure somewhere else than where the colour comes from
    let far = match s.coloured_by {
        Some(r) if r.proven_place() != e.record.proven_place() => {
            let commit: String = r.commit.trim().chars().take(8).collect();
            format!(
                r#"<span class="wy-src wy-lim">A part of it ran on {} · {} · {}</span>"#,
                ran_on(r),
                day(r.at),
                esc(&commit)
            )
        }
        _ => String::new(),
    };
    let word = match s.stage {
        Stage::Never => "no evidence",
        Stage::Begun if s.all_green => {
            "measured; whether the whole step counts as passed isn't judged yet"
        }
        Stage::Begun => "begun",
        Stage::Failing => r#"<b class="wy-bad">failed</b>"#,
    };
    format!("{word} · {at} · {}{}{far}", rest(e), limits(e))
}

/// Why a step that has begun has no colour, in a few words.
fn missing(s: &State, r: &Record) -> &'static str {
    match (s.stage, s.place) {
        (Stage::Begun | Stage::Failing, None) if r.proven_place().is_none() => {
            if r.environment == "board" {
                ", which board is not recorded"
            } else if Place::parse(&r.environment).is_none() {
                ", place not recorded"
            } else if r.commit.trim().is_empty() {
                ", version not recorded"
            } else {
                ", does not count yet"
            }
        }
        _ => "",
    }
}

/// A step without a record, while something that may hold one is unread.
const UNREAD: &str = r#"<span class="wy-old">couldn't be read</span>"#;

/// Whether `r` may hold a record of `step` that the page does not know.
fn may_hold(r: &Report, step: &Step) -> bool {
    let feeds = r.feeds.as_ref();
    (r.unread > 0 || !r.trouble.is_empty()) && feeds.is_none_or(|f| f.contains(&step.id))
}

/// The same in a few words, for the wide picture.
fn short(s: &State, e: Option<&Entry>, unsure: bool) -> String {
    let Some(e) = e else {
        return if unsure { UNREAD } else { "no evidence" }.into();
    };
    let old = match e.in_newest {
        Some(false) => r#" <span class="wy-old">older version</span>"#,
        _ => "",
    };
    let bad = match s.stage {
        Stage::Failing => r#"<b class="wy-bad">failed</b>, "#,
        Stage::Begun if s.all_green => "measured, ",
        Stage::Begun => "a part, ",
        Stage::Never => "",
    };
    // two short lines of its own; the whole sentence is in the list below
    let off = match e.on_main {
        _ if off_main(e).is_empty() => "",
        Some(_) => r#"<br><span class="wy-old">not in the main branch</span>"#,
        None => r#"<br><span class="wy-old">main branch not checked</span>"#,
    };
    format!(
        "{bad}{}{old}{}{off}",
        day(e.record.at),
        missing(s, &e.record)
    )
}

/// The text of [`short`] without its marks, a break as a space.
fn plain(html: &str) -> String {
    let mut out = String::new();
    for part in html.replace("<br>", " ").split('<') {
        out += part.split_once('>').map_or(part, |(_, text)| text);
    }
    out
}

/// How many lines a label takes at about 15 characters a line.
fn lines(label: &str) -> usize {
    let mut n = 1;
    let mut at = 0;
    for w in label.split(' ').map(|w| w.chars().count()) {
        if at > 0 && at + 1 + w > 15 {
            n += 1;
            at = w;
        } else {
            at += w + usize::from(at > 0);
        }
    }
    n
}

const W: f64 = 1360.0;
/// Heights in the picture: the goal's band, and where "Now" begins.
const GOAL: f64 = 100.0;
const NOW: f64 = 444.0;
const HIGH: f64 = 638.0;

struct Spot {
    x: f64,
    y: f64,
}

/// Where the steps stand: evenly, each a little higher than the one before.
fn spots(steps: usize, later: usize) -> (Vec<Spot>, Vec<Spot>) {
    let n = steps.max(2) as f64;
    let gap = (840.0 / (n - 1.0)).min(170.0);
    let rise = 104.0 / (n - 1.0);
    let of = |i: usize| Spot {
        x: 90.0 + gap * i as f64,
        y: 304.0 - rise * i as f64,
    };
    let last = of(steps.saturating_sub(1));
    let free = (1290.0 - last.x) / (later as f64 + 1.0);
    let after = (1..=later).map(|i| Spot {
        x: last.x + free * i as f64,
        y: last.y - 20.0 * i as f64,
    });
    ((0..steps).map(of).collect(), after.collect())
}

/// The text up to the end of its first sentence, and whether more follows.
fn first_sentence(s: &str) -> (&str, bool) {
    let s = s.trim();
    match s.find(". ") {
        Some(i) => (&s[..=i], true),
        None => (s, false),
    }
}

/// The text with a full stop, where it does not end in a mark already.
fn stopped(s: &str) -> String {
    let s = s.trim();
    let dot = if s.is_empty() || s.ends_with(['.', '!', '?', '"', ')']) {
        ""
    } else {
        "."
    };
    format!("{}{dot}", esc(s))
}

/// Names as a list in a sentence: "a", "a and b", "a, b and c".
fn and(names: &[&str]) -> String {
    match names {
        [] => String::new(),
        [one] => esc(one),
        [first @ .., last] => format!("{} and {}", esc(&first.join(", ")), esc(last)),
    }
}

fn picture(
    way: &Way,
    states: &[(State, Option<&Entry>)],
    unsure: &[&str],
    reports: &[Report],
) -> String {
    let (at, after) = spots(way.steps.len(), way.later.len());
    let pct = |x: f64| format!("{:.2}%", x / W * 100.0);
    let working: Vec<_> = reports
        .iter()
        .filter_map(|r| Some((r, r.release.as_ref()?)))
        .collect();
    let feeds = |r: &super::report::Release| -> Vec<usize> {
        let of = |id: &String| way.steps.iter().position(|s| &s.id == id);
        r.steps.iter().filter_map(of).collect()
    };
    let (mut near, other): (Vec<_>, Vec<_>) =
        working.iter().partition(|(_, r)| !feeds(r).is_empty());
    // from left to right as on the way, so that few lines cross
    near.sort_by_key(|(_, r)| feeds(r).into_iter().min());
    let slot = 1000.0 / near.len().max(1) as f64;
    let centre = |i: usize| 24.0 + slot * (i as f64 + 0.5);
    let wide = (slot - 24.0).min(340.0);
    // a card has room for five lines on the narrowest such screen; a longer
    // goal stands whole in the list below, never cut off in the middle
    let room = ((wide * 0.9 - 26.0) / 6.4 * 4.5) as usize;
    let long = |goal: &str| goal.trim().chars().count() > room;

    let mut svg = format!(
        r#"<svg class="wy-lines" viewBox="0 0 {W} {HIGH}" preserveAspectRatio="none" aria-hidden="true"><g fill="none" vector-effect="non-scaling-stroke">"#
    );
    for (i, (_, r)) in near.iter().enumerate() {
        for k in feeds(r) {
            let (c, s) = (centre(i), &at[k]);
            let label = format!("{} {}", way.steps[k].no, way.steps[k].title);
            let (state, e) = &states[k];
            let below = lines(&plain(&short(
                state,
                *e,
                unsure.contains(&way.steps[k].no.as_str()),
            )));
            let from = s.y + 34.0 + (lines(&label) + below) as f64 * 16.5;
            svg += &format!(
                r#"<path class="wy-feed" d="M{c:.0} {:.0} C {c:.0} {:.0}, {x:.0} {:.0}, {x:.0} {from:.0}"/>"#,
                NOW + 34.0,
                NOW + 4.0,
                NOW + 16.0,
                x = s.x,
            );
        }
    }
    if let (Some(a), Some(b)) = (at.first(), at.last()) {
        svg += &format!(
            r#"<path class="wy-road" d="M{:.0} {:.0} L{:.0} {:.0}"/><path class="wy-road open" d="M{:.0} {:.0}"#,
            a.x, a.y, b.x, b.y, b.x, b.y
        );
        for p in &after {
            svg += &format!(" L{:.0} {:.0}", p.x, p.y);
        }
        svg += r#" L1290 62"/>"#;
    }
    svg += "</g></svg>";

    let hold = way.hold.as_ref().map(|h| h.step.as_str());
    let steps: String = way
        .steps
        .iter()
        .zip(states)
        .zip(&at)
        .map(|((step, (s, e)), p)| {
            let flag = if hold == Some(step.id.as_str()) {
                r#"<span class="wy-flag">Holds up the rest</span>"#
            } else {
                ""
            };
            format!(
                r#"<li style="left:{};top:{:.0}px" title="{}">{}<div class="wy-label">{flag}<span class="wy-name"><b>{}</b> {}</span><span class="wy-short">{}</span><span class="wy-rests">{}</span></div></li>"#,
                pct(p.x),
                p.y,
                esc(&step.id),
                circle(s),
                esc(&step.no),
                esc(&step.title),
                short(s, *e, unsure.contains(&step.no.as_str())),
                in_words(s, *e, unsure.contains(&step.no.as_str()), when)
            )
        })
        .collect();
    let each: String = way
        .steps
        .iter()
        .zip(states)
        .map(|(step, (s, e))| {
            format!(
                "<li><b>{}</b> {}: {}</li>",
                esc(&step.no),
                esc(&step.title),
                in_words(s, *e, unsure.contains(&step.no.as_str()), rests)
            )
        })
        .collect();
    let later: String = way
        .later
        .iter()
        .zip(&after)
        .map(|(t, p)| {
            format!(
                r#"<li class="later" style="left:{};top:{:.0}px"><i class="wy-dot never small" aria-hidden="true"></i><div class="wy-label"><span class="wy-name">{}</span><span class="wy-plan">not planned yet</span></div></li>"#,
                pct(p.x),
                p.y,
                esc(t)
            )
        })
        .collect();
    let now: String = near
        .iter()
        .enumerate()
        .map(|(i, (r, rel))| {
            let nos: Vec<&str> = feeds(rel).iter().map(|k| way.steps[*k].no.as_str()).collect();
            format!(
                r#"<li style="left:{};width:{}"><b>{} {}</b><span>{}</span><span class="wy-for">for {} {}</span></li>"#,
                pct(centre(i) - wide / 2.0),
                pct(wide),
                esc(&r.project),
                esc(&rel.version),
                if long(&rel.goal) {
                    "Its goal is in the list below.".into()
                } else {
                    esc(&rel.goal)
                },
                if nos.len() == 1 { "step" } else { "steps" },
                esc(&nos.join(" and "))
            )
        })
        .collect();
    let none: Vec<&str> = reports
        .iter()
        .filter(|r| r.release.is_none())
        .map(|r| r.project.as_str())
        .collect();
    let none = match none.len() {
        0 => String::new(),
        _ => format!(" No release from {} is recorded here.", and(&none)),
    };
    let rest = match other.len() {
        0 => "Every release recorded here feeds a step.".to_string(),
        n => format!(
            "<b>{} other {}</b> reported a release that feeds no step: {}.",
            upper(&number(n)),
            if n == 1 { "project" } else { "projects" },
            esc(&other
                .iter()
                .map(|(r, _)| r.project.as_str())
                .collect::<Vec<_>>()
                .join(", "))
        ),
    };
    let proof = match way.first_proof.trim() {
        "" => String::new(),
        p => format!(" First proof: <b>{}</b>", stopped(first_sentence(p).0)),
    };
    // the picture has room for the first sentence; the whole text is below
    let whole = match first_sentence(&way.first_proof) {
        (_, true) => format!(
            "<p>The far goal: {} First proof: {}</p>",
            stopped(&way.goal),
            stopped(&way.first_proof)
        ),
        _ => String::new(),
    };
    let goals: String = near
        .iter()
        .filter(|(_, rel)| long(&rel.goal))
        .map(|(r, rel)| {
            format!(
                "<p>The goal of {} {}: {}</p>",
                esc(&r.project),
                esc(&rel.version),
                stopped(&rel.goal)
            )
        })
        .collect();
    format!(
        r#"<div class="wy-map" style="--goal:{GOAL}px;--now:{NOW}px;--high:{HIGH}px"><div class="wy-goal"><b>The far goal</b> <span class="dim">no date</span><p>{}{proof}</p></div><span class="wy-star" aria-hidden="true">★</span>{svg}<p class="wy-mid"><b>The next months</b> <span class="dim">{} steps to {}</span></p><ol class="wy-steps">{steps}{later}</ol><div class="wy-now"><b class="wy-nowt">Now</b><ul>{now}</ul><p class="wy-other">{rest}{none}</p></div></div><details class="wy-each"><summary>Every step with its date, place and version</summary>{whole}{goals}<ul>{each}</ul></details>"#,
        stopped(&way.goal),
        number(way.steps.len()),
        esc(&way.to),
    )
}

/// The recorded files. `has` says whether a file with that checksum is here;
/// without one the frame says so (REQ-WAY-003).
fn files(
    reports: &[Report],
    never: &[&Step],
    has: &dyn Fn(&str) -> bool,
    now: DateTime<Utc>,
) -> String {
    let mut out = String::new();
    // the newest first
    let mut all: Vec<_> = reports
        .iter()
        .flat_map(|r| r.files.iter().map(move |f| (r, f)))
        .collect();
    all.sort_by_key(|(r, f)| {
        let mine = r.results.iter().filter(|e| e.record.artifact == f.artifact);
        std::cmp::Reverse(mine.map(|e| e.record.at).max())
    });
    for (r, f) in all {
        let e = r
            .results
            .iter()
            .filter(|e| e.record.artifact == f.artifact)
            .filter(|e| e.record.status.ran() && !from_later(e, now))
            .max_by_key(|e| (e.record.at, e.record.status.bad()));
        // the copy here counts only while the repository has the file too
        let there = f.here && has(&f.sha256);
        let src = format!("api/way/files/{}", esc(&f.sha256));
        let shown = match (e, f.kind.as_str()) {
                (None, _) => {
                    r#"<div class="wy-empty">No recorded result names this file, so it is not shown.</div>"#.to_string()
                }
                (Some(e), _) if !there && !e.record.doubt.is_empty() => format!(
                    r#"<div class="wy-empty">Not shown: {}.</div>"#,
                    esc(&e.record.doubt)
                ),
                (Some(_), _) if !there => {
                    r#"<div class="wy-empty">The file is missing, or it is not the one that was recorded.</div>"#.to_string()
                }
                (Some(_), "image") => format!(
                    r#"<a href="{src}" target="_blank"><img src="{src}" alt="{}" loading="lazy"></a>"#,
                    esc(&f.title)
                ),
                (Some(_), "video") => format!(
                    r#"<video src="{src}#t=0.1" controls muted preload="metadata" aria-label="{}"></video>"#,
                    esc(&f.title)
                ),
                _ => r#"<div class="wy-empty">A file of a kind this page does not show.</div>"#.into(),
            };
        let (tag, line, from) = match e {
            Some(e) => (
                tag(&e.record),
                format!(
                    "{}{} · ",
                    match e.record.status {
                        Outcome::Fail => r#"<b class="wy-bad">failed</b> · "#,
                        Outcome::Error => r#"<b class="wy-bad">broke off, no result</b> · "#,
                        _ => "",
                    },
                    when(e)
                ),
                format!(
                    r#"<details class="wy-from"><summary>Where this comes from</summary>{} · {} · {}</details>"#,
                    esc(&f.artifact),
                    esc(&e.record.run),
                    rests(e)
                ),
            ),
            None => (String::new(), String::new(), String::new()),
        };
        out += &format!(
            r#"<figure class="wy-box"><div class="wy-hd"><h3>{}</h3>{tag}</div>{shown}<figcaption>{}<span class="wy-src">{line}{}</span>{from}</figcaption></figure>"#,
            esc(&f.title),
            esc(&f.limits),
            esc(&r.project)
        );
    }
    // a step somebody works on now that has never run
    for s in never {
        out += &format!(
            r#"<div class="wy-empty wy-none-yet"><b>{} {}</b> Nothing to see here yet. No result was reported.</div>"#,
            esc(&s.no),
            esc(&s.title)
        );
    }
    if out.is_empty() {
        out =
            r#"<div class="wy-empty">No project has recorded a picture or video yet.</div>"#.into();
    }
    out
}

/// A result dated later than this moment (an hour for clocks that differ).
fn from_later(e: &Entry, now: DateTime<Utc>) -> bool {
    e.record.at > now + chrono::Duration::hours(1)
}

fn moved(reports: &[Report], now: DateTime<Utc>) -> String {
    let mut all: Vec<(&Report, &Entry)> = reports
        .iter()
        .flat_map(|r| r.results.iter().map(move |e| (r, e)))
        .filter(|(_, e)| e.record.status.ran() && !from_later(e, now))
        .collect();
    let day_of = |e: &Entry| e.came.map_or(e.record.at, |c| c.max(e.record.at));
    all.sort_by_key(|(_, e)| std::cmp::Reverse(day_of(e)));
    // one row for a result that feeds several steps
    let mut seen = std::collections::BTreeSet::new();
    all.retain(|(r, e)| seen.insert((&r.project, &e.record.run, &e.record.artifact)));
    if all.is_empty() {
        return r#"<p class="empty">Nothing has run yet.</p>"#.into();
    }
    let rows: Vec<String> = all
        .iter()
        .take(MOVED_MAX)
        .map(|(r, e)| {
            let bad = match e.record.status {
                Outcome::Fail => r#"<b class="wy-bad">Failed:</b> "#,
                // it measured nothing: the test's title is no finding of this run
                Outcome::Error => r#"<b class="wy-bad">Broke off, no result:</b> "#,
                _ => "",
            };
            let figures = figures(e);
            format!(
                r#"<li data-at="{}"><time>{}</time><span><b class="wy-new" hidden>new</b> {bad}{}{figures} <span class="wy-src">{}</span>{}{}{}</span>{}</li>"#,
                day_of(e).timestamp(),
                day(e.record.at),
                esc(&e.title),
                esc(&r.project),
                off_main(e),
                doubt(e),
                match e.limits.trim() {
                    "" => String::new(),
                    l => format!(
                        r#"<details class="wy-from"><summary>What it does not show</summary>{}</details>"#,
                        esc(l)
                    ),
                },
                tag(&e.record)
            )
        })
        .collect();
    let (first, more) = rows.split_at(rows.len().min(MOVED_FIRST));
    let more = match more.len() {
        0 => String::new(),
        n => format!(
            r#"<details class="wy-more"><summary><span class="wy-nmore">{n}</span> more</summary><ul class="wy-moved">{}</ul></details>"#,
            more.concat()
        ),
    };
    let rows = first.concat();
    let older =
        all.len().saturating_sub(MOVED_MAX) + reports.iter().map(|r| r.older).sum::<usize>();
    let more = match older {
        0 => more,
        n => format!(r#"{more}<p class="wy-src">{n} older results are not listed here.</p>"#),
    };
    format!(
        r#"<ul class="wy-moved">{rows}</ul>{more}<p class="wy-none dim" hidden>Nothing has run in this time.</p>"#
    )
}

fn hold(way: &Way, all: &[(&Report, &Entry)], now: DateTime<Utc>) -> String {
    let Some(h) = &way.hold else {
        return r#"<h3>What holds up the rest</h3><p class="empty">Nobody has said.</p>"#.into();
    };
    let step = way.steps.iter().find(|s| s.id == h.step);
    let points: String = h
        .points
        .iter()
        .map(|p| format!("<li>{}</li>", esc(p)))
        .collect();
    // where only the day of the statement is recorded, one day cannot be ordered
    let said = h.said_at.date_naive();
    let newer = |at: DateTime<Utc>| match h.day_only {
        true => at.date_naive() >= said,
        false => at > h.said_at,
    };
    let since = all
        .iter()
        .filter(|(_, e)| e.step == h.step && e.record.status.ran())
        .filter(|(_, e)| newer(e.record.at))
        .max_by_key(|(_, e)| e.record.at);
    let early = h.said_at > now && !(h.day_only && said == now.date_naive());
    let ahead = r#"<p class="wy-warn wy-passed-by">This may be out of date: its own date is in the future.</p>"#;
    let none = if early { ahead } else { "" };
    let since = since.map_or(none.to_string(), |(_, e)| {
        format!(
            r#"<p class="wy-warn wy-passed-by">This may be out of date: {} there is a result for this step, "{}".</p>"#,
            if e.record.at.date_naive() == said {
                "from the same day".to_string()
            } else {
                format!("from {}, later,", full_day(e.record.at))
            },
            esc(&e.title)
        )
    });
    format!(
        r#"<h3>What holds up the rest: step {}</h3><p class="wy-said">Said by {} on <b>{}</b></p>{since}<p>{}</p><ul>{points}</ul>"#,
        esc(step.map_or(h.step.as_str(), |s: &Step| s.no.as_str())),
        esc(&h.said_by),
        full_day(h.said_at),
        esc(&h.why)
    )
}

/// Merged changes per week over all projects, by label.
fn effort(reports: &[Report]) -> String {
    let mut weeks: BTreeMap<chrono::NaiveDate, [u32; 4]> = BTreeMap::new();
    for w in reports.iter().flat_map(|r| &r.effort) {
        let Week {
            monday,
            product,
            safety,
            upkeep,
            unsorted,
        } = w;
        let sum = weeks.entry(*monday).or_default();
        for (s, n) in sum.iter_mut().zip([product, safety, upkeep, unsorted]) {
            *s = s.saturating_add(*n);
        }
    }
    let total = |w: &[u32; 4]| w.iter().map(|n| u64::from(*n)).sum::<u64>();
    let most = weeks.values().map(total).max().unwrap_or(0);
    // without a single label the box would say nothing
    if weeks.values().all(|w| w[..3] == [0, 0, 0]) {
        return String::new();
    }
    const KINDS: [(&str, &str); 4] = [
        ("product", "Product"),
        ("safety", "Safety and security"),
        ("upkeep", "Upkeep"),
        ("unsorted", "Not sorted"),
    ];
    let used = |k: usize| weeks.values().any(|w| w[k] > 0);
    let key: String = (0..4)
        .filter(|k| used(*k))
        .map(|k| {
            format!(
                r#"<span><i class="{}"></i>{}</span>"#,
                KINDS[k].0, KINDS[k].1
            )
        })
        .collect();
    let rows: String = weeks
        .iter()
        .rev()
        .take(6)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .map(|(monday, w)| {
            let bars: String = (0..4)
                .filter(|k| w[*k] > 0)
                .map(|k| {
                    let part = f64::from(w[k]) / most as f64 * 100.0;
                    format!(
                        r#"<span class="{}" style="width:{part:.1}%" title="{}: {}">{}</span>"#,
                        KINDS[k].0,
                        KINDS[k].1,
                        w[k],
                        if part > 9.0 && u64::from(w[k]) < total(w) {
                            w[k].to_string()
                        } else {
                            String::new()
                        }
                    )
                })
                .collect();
            format!(
                r#"<li><time>{}</time><span class="wy-bar">{bars}</span><b>{}</b></li>"#,
                monday.format("%-d %b"),
                total(w)
            )
        })
        .collect();
    let note = if used(3) {
        " A change without a label counts as not sorted; warte doesn't guess from its title."
    } else {
        ""
    };
    format!(
        r#"<div class="wy-box"><h3>Where the effort went, per week</h3><div class="wy-key">{key}</div><ul class="wy-weeks">{rows}</ul><p class="wy-src">Merged changes, in the week from that Monday.{note}</p></div>"#
    )
}

/// The whole page. `bad` are reports that could not be read; `note` is what the
/// operator says while no result is recorded.
pub fn page(
    reports: &[Report],
    bad: &[String],
    note: &str,
    now: DateTime<Utc>,
    has: &dyn Fn(&str) -> bool,
) -> String {
    let mut notes = String::new();
    if !note.trim().is_empty() {
        notes += &format!(r#"<p class="wy-source">{}</p>"#, esc(note.trim()));
    }
    let all_read = bad.is_empty()
        && reports
            .iter()
            .all(|r| r.unread == 0 && r.trouble.is_empty());
    if all_read && reports.iter().all(|r| r.results.is_empty()) {
        notes += r#"<p class="wy-source">No results recorded in rivet yet.</p>"#;
    }
    if !bad.is_empty() {
        notes += &format!(
            r#"<p class="wy-warn">Not read so far, so not on this page: {}. A first reading takes a few minutes; if it takes longer, the log says why.</p>"#,
            esc(&bad.join(", "))
        );
    }
    // read, and nothing in it: silence is not progress
    let empty: Vec<&str> = reports
        .iter()
        .filter(|r| {
            let nothing = r.results.is_empty() && r.files.is_empty() && r.effort.is_empty();
            let named = r.way.is_some() || r.release.is_some() || !r.problems.is_empty();
            nothing && !named && r.elsewhere == 0
        })
        .map(|r| r.project.as_str())
        .collect();
    if !empty.is_empty() {
        notes += &format!(
            r#"<p class="wy-source">No records yet from {}: what happened there is missing on this page.</p>"#,
            and(&empty)
        );
    }
    for r in reports.iter().filter(|r| !r.problems.is_empty()) {
        let each: String = r
            .problems
            .iter()
            .take(PROBLEMS_MAX)
            .map(|p| format!("<li>{}</li>", esc(p)))
            .collect();
        notes += &format!(
            r#"<div class="wy-warn">{}: {} not understood:<ul>{each}</ul></div>"#,
            esc(&r.project),
            match r.problems.len() {
                1 => "one entry was".to_string(),
                n => format!("{n} entries were"),
            }
        );
    }
    let ways: Vec<(&Report, &Way)> = reports
        .iter()
        .filter_map(|r| Some((r, r.way.as_ref()?)))
        .collect();
    let blind: Vec<&str> = reports
        .iter()
        .filter(|r| r.unread > 0 || !r.trouble.is_empty())
        .map(|r| r.project.as_str())
        .chain(bad.iter().map(String::as_str))
        .collect();
    let Some((_, way)) = ways.first() else {
        // unread is not "nobody has recorded it" (REQ-WAY-002)
        let why = if blind.is_empty() {
            "No project records the goal and its steps yet.".to_string()
        } else {
            format!(
                "The goal and its steps are not known: something from {} could not be read.",
                and(&blind)
            )
        };
        return format!(
            r#"<div class="overview way"><h2>The way</h2>{notes}<p class="empty">{why}</p></div>"#
        );
    };
    if ways.len() > 1 {
        notes += &format!(
            r#"<p class="wy-warn">More than one project records a goal; shown is the one from {}.</p>"#,
            esc(&ways[0].0.project)
        );
    }
    let (later, all): (Vec<_>, Vec<_>) = reports
        .iter()
        .flat_map(|r| r.results.iter().map(move |e| (r, e)))
        .partition(|(_, e)| from_later(e, now));
    if !later.is_empty() {
        let ids: Vec<&str> = later.iter().map(|(_, e)| &*e.record.artifact).collect();
        notes += &format!(
            r#"<p class="wy-warn">Record not understood, because its date is in the future: {}.</p>"#,
            esc(&ids.join(", "))
        );
    }
    let lost: Vec<&str> = all
        .iter()
        .filter(|(_, e)| !e.step.is_empty() && !way.steps.iter().any(|s| s.id == e.step))
        .map(|(_, e)| e.record.artifact.as_str())
        .collect();
    if !lost.is_empty() {
        notes += &format!(
            r#"<p class="wy-warn">Record not understood, because it names a step that is not on the way: {}.</p>"#,
            esc(&lost.join(", "))
        );
    }
    let of_step: Vec<(Vec<&Entry>, Vec<Record>)> = way
        .steps
        .iter()
        .map(|s| {
            let mine = all.iter().filter(|(_, e)| e.step == s.id);
            // two projects may use one name for different tests
            mine.map(|(r, e)| {
                let mut own = e.record.clone();
                own.artifact = format!("{}/{}", r.project, own.artifact.trim());
                (*e, own)
            })
            .unzip()
        })
        .collect();
    // a step without a record may have one in what could not be read
    let holders = |s: &Step| -> Vec<&str> {
        let known = reports.iter().filter(|r| may_hold(r, s));
        // nothing is known of a project that was never read
        let never_read = bad.iter().map(String::as_str);
        known
            .map(|r| r.project.as_str())
            .chain(never_read)
            .collect()
    };
    let states: Vec<(State, Option<&Entry>)> = way
        .steps
        .iter()
        .zip(&of_step)
        .map(|(s, (mine, records))| {
            let mut st = state(records);
            // what could not be read may hold one that is not green
            st.all_green &= holders(s).is_empty();
            let on = st.rests_on;
            let i = on.and_then(|r| records.iter().position(|x| std::ptr::eq(x, r)));
            (st, i.map(|i| mine[i]))
        })
        .collect();
    let unsure: Vec<&str> = way
        .steps
        .iter()
        .zip(&states)
        .filter(|(s, (st, _))| st.stage == Stage::Never && !holders(s).is_empty())
        .map(|(s, _)| s.no.as_str())
        .collect();
    if !unsure.is_empty() {
        let mut from: Vec<&str> = way
            .steps
            .iter()
            .filter(|s| unsure.contains(&s.no.as_str()))
            .flat_map(holders)
            .collect();
        from.sort_unstable();
        from.dedup();
        notes += &format!(
            r#"<p class="wy-warn">No record of step {} was read, but something from {} could not be read: it may hold one.</p>"#,
            and(&unsure),
            and(&from)
        );
    }
    let worked = |s: &Step| {
        let mut now = reports.iter().filter_map(|r| r.release.as_ref());
        now.any(|r| r.steps.contains(&s.id))
    };
    let never: Vec<&Step> = way
        .steps
        .iter()
        .zip(&states)
        .filter(|(s, (st, _))| st.stage == Stage::Never && worked(s))
        .map(|(s, _)| s)
        .collect();
    let plain: Vec<State> = states.iter().map(|(s, _)| s.clone()).collect();
    // shown only where the page has such a circle or tag
    let grey = if all
        .iter()
        .any(|(_, e)| e.record.status.ran() && e.record.proven_place().is_none())
    {
        r#"<span><i class="wy-dot full sq"></i>no colour: place or version missing, or it does not count yet</span>"#
    } else {
        ""
    };
    // the mark stands on many results: what it means is said once
    if all.iter().any(|(_, e)| e.on_main == Some(false)) {
        notes += r#"<p class="wy-source">"Not in the main branch" means: measured with a version that isn't part of the project's main branch. It may be unfinished, or merged in another form.</p>"#;
    }
    for r in reports.iter().filter(|r| !r.trouble.is_empty()) {
        notes += &format!(
            r#"<p class="wy-warn">{} can't be read right now ({}). Shown is what stood there on {}, {} UTC.</p>"#,
            esc(&r.project),
            esc(&r.trouble),
            full_day(r.sent_at),
            r.sent_at.format("%H:%M")
        );
    }
    let old: Vec<String> = reports
        .iter()
        .filter(|r| (now - r.sent_at).num_hours() >= OLD_H)
        .map(|r| format!("{} ({})", esc(&r.project), day(r.sent_at)))
        .collect();
    if !old.is_empty() {
        notes += &format!(
            r#"<p class="wy-warn">Last read a day ago or longer: {}.</p>"#,
            old.join(", ")
        );
    }
    let mut sources: Vec<&str> = reports.iter().map(|r| r.source.trim()).collect();
    sources.retain(|s| !s.is_empty());
    sources.sort_unstable();
    sources.dedup();
    let newest = reports.iter().map(|r| r.sent_at).max().unwrap_or(now);
    format!(
        r##"<div class="overview way" id="way"><div class="wy-top"><b>warte</b><span>The way</span><button type="button" class="wy-menu" aria-expanded="false">Menu</button></div><h2 class="wy-h">{}</h2>{}<div class="wy-key how"><b>The circle: what has run?</b><span><i class="wy-dot never"></i>nothing yet</span><span><i class="wy-dot begun"></i>something has run</span><span><i class="wy-dot begun failing"></i>its last test failed</span></div><div class="wy-key how"><b>The colour: where at best?</b><span><i class="wy-dot full sq at-computer"></i>computer</span><span><i class="wy-dot full sq at-emulator"></i>emulator</span><span><i class="wy-dot full sq at-practice"></i>practice board</span><span><i class="wy-dot full sq at-board"></i>real board: the drone's own</span>{grey}</div>{notes}{}<h3 class="wy-real">Real results to look at</h3><div class="wy-files">{}</div><div class="wy-three"><div class="wy-box"><h3>What moved <span class="wy-since">lately</span></h3>{}</div><div class="wy-box">{}</div>{}</div><p class="wy-src">Private, for the owner only. Read from {}, last on {} UTC.{} An empty frame means that there is nothing to show yet.</p><script>{MOVED_JS}</script></div>"##,
        esc(&headline(way, &plain)),
        match sources.join(" ") {
            s if s.is_empty() => s,
            s => format!(r#"<p class="wy-source">{}</p>"#, esc(&s)),
        },
        picture(way, &states, &unsure, reports),
        files(reports, &never, has, now),
        moved(reports, now),
        hold(way, &all, now),
        effort(reports),
        esc(&reports
            .iter()
            .map(|r| r.project.as_str())
            .collect::<Vec<_>>()
            .join(", ")),
        newest.format("%-d %B %Y, %H:%M"),
        {
            let said = match reports.iter().map(|r| r.elsewhere).sum::<usize>() {
                0 => String::new(),
                1 => " One recorded result belongs to no step and is not shown.".into(),
                n => format!(" {n} recorded results belong to no step and are not shown."),
            };
            match reports.iter().map(|r| r.elsewhere_failed).sum::<usize>() {
                0 => said,
                1 => format!("{said} <b>One of them failed.</b>"),
                n => format!("{said} <b>{n} of them failed.</b>"),
            }
        },
    )
}

/// "What moved" covers the last seven days, or more when this reader's last
/// look, kept in the browser, is longer ago; what came after a look within the
/// seven days is marked new. A look counts as the last one once an hour has
/// passed, so a reload keeps the list.
const MOVED_JS: &str = r#"(function () {
  var menu = document.querySelector(".way .wy-menu");
  if (menu) menu.onclick = function () { menu.setAttribute("aria-expanded", document.getElementById("way").classList.toggle("wy-open")); };
  var box = document.getElementById("way"), KEY = "warte.way.look", now = Math.floor(Date.now() / 1000), s = null;
  try { s = JSON.parse(localStorage.getItem(KEY)); } catch (e) {}
  if (!s || typeof s.at !== "number") s = {at: 0, since: 0};
  if (now - s.at > 3600) s = {at: now, since: s.at}; else s.at = now;
  try { localStorage.setItem(KEY, JSON.stringify(s)); } catch (e) {}
  if (!box) return;
  var week = now - 7 * 86400, long = s.since > 0 && s.since < week, from = long ? s.since : week;
  var left = 0;
  box.querySelectorAll(".wy-moved li").forEach(function (li) { var at = Number(li.dataset.at), shown = at >= from; li.hidden = !shown; if (shown) left += 1; li.querySelector(".wy-new").hidden = long || !s.since || at < s.since; });
  box.querySelector(".wy-since").textContent = long ? "since " + new Date(from * 1000).toLocaleDateString("en-GB", {day: "numeric", month: "long"}) : "in the last 7 days";
  var more = box.querySelector(".wy-more");
  if (more) { var m = more.querySelectorAll("li:not([hidden])").length; more.hidden = m === 0; more.querySelector(".wy-nmore").textContent = m; }
  var none = box.querySelector(".wy-none");
  if (none) none.hidden = left > 0;
})();"#;

#[cfg(test)]
mod tests {
    use super::super::report::{File, Hold, Release};
    use super::*;

    fn at(s: &str) -> DateTime<Utc> {
        format!("{s}:00Z").parse().unwrap()
    }

    fn step(no: &str, title: &str, verified: bool) -> Step {
        Step {
            id: format!("REQ-{no}"),
            no: no.into(),
            title: title.into(),
            verified,
        }
    }

    fn entry(step: &str, title: &str, day: &str, env: &str, status: Outcome) -> Entry {
        Entry {
            step: step.into(),
            title: title.into(),
            record: Record {
                artifact: format!("TEST-{title}"),
                run: "run-1".into(),
                at: at(&format!("{day}T12:00")),
                environment: env.into(),
                commit: "0123456789abcdef".into(),
                status,
                doubt: String::new(),
            },
            in_newest: None,
            on_main: Some(true),
            limits: String::new(),
            link: String::new(),
            seen_run: None,
            figures: String::new(),
            run_unknown: false,
            came: None,
        }
    }

    fn report() -> Report {
        Report {
            schema_version: 1,
            project: "app".into(),
            sent_at: at("2026-12-23T10:00"),
            source: String::new(),
            release: Some(Release {
                version: "v2.0.0".into(),
                goal: "splits the work".into(),
                steps: vec!["REQ-1".into()],
            }),
            way: Some(Way {
                goal: "Someone else builds on it.".into(),
                first_proof: String::new(),
                to: "the robot".into(),
                steps: vec![
                    step("1", "Split", false),
                    step("2", "Talk", false),
                    step("3", "Join", true),
                    step("4", "Move", true),
                ],
                later: vec!["Run".into()],
                hold: Some(Hold {
                    step: "REQ-2".into(),
                    why: "The parts do not fit.".into(),
                    points: vec![],
                    said_by: "app".into(),
                    said_at: at("2026-12-20T08:00"),
                    day_only: true,
                }),
            }),
            results: vec![
                entry("REQ-1", "alpha", "2026-12-19", "emulator", Outcome::Pass),
                entry(
                    "REQ-2",
                    "beta",
                    "2026-12-18",
                    "drone board: X1",
                    Outcome::Fail,
                ),
                entry("REQ-4", "gamma", "2026-12-17", "computer", Outcome::Pass),
            ],
            files: vec![],
            effort: vec![],
            plan: None,
            commit: String::new(),
            elsewhere: 0,
            elsewhere_failed: 0,
            older: 0,
            problems: vec![],
            unread: 0,
            feeds: Some(vec!["REQ-1".into()]),
            trouble: String::new(),
        }
    }

    fn html(r: &[Report]) -> String {
        page(r, &[], "", at("2026-12-23T12:00"), &|_| true)
    }

    /// The fold-out line of a step.
    fn line(page: &str, no: &str) -> String {
        let from = page.find("wy-each").unwrap();
        let rest = &page[from..];
        let i = rest.find(&format!("<li><b>{no}</b>")).unwrap();
        rest[i..].split("</li>").next().unwrap().to_string()
    }

    // rivet: verifies REQ-WAY-001
    #[test]
    fn the_sentence_on_top_is_counted_from_the_states() {
        let p = html(&[report()]);
        assert!(
            p.contains("Three of the four steps to the robot have begun; one of them failed its last test."),
            "{p}"
        );
        let mut r = report();
        r.results.clear();
        let p = html(&[r.clone()]);
        assert!(p.contains("None of the four steps to the robot has begun yet.</h2>"));
        // an empty page says why, with and without the steps
        r.source = "example".into();
        for reports in [&[][..], &[r][..]] {
            let p = page(
                reports,
                &[],
                "The first ones start in May.",
                at("2026-12-23T12:00"),
                &|_| true,
            );
            assert!(
                p.contains("The first ones start in May.")
                    && p.contains("No results recorded in rivet yet."),
                "{p}"
            );
        }
        assert!(!html(&[report()]).contains("No results recorded"));
    }

    // rivet: verifies REQ-WAY-002
    #[test]
    fn each_step_shows_its_date_place_commit_and_version() {
        let mut r = report();
        let p = html(&[r.clone()]);
        let one = line(&p, "1");
        for want in [
            "measured; whether",
            "emulator",
            "19 Dec",
            "01234567",
            "version not compared",
        ] {
            assert!(one.contains(want), "{want}: {one}");
        }
        let two = line(&p, "2");
        assert!(
            two.contains(">failed</b>") && two.contains("real board"),
            "{two}"
        );
        // no evidence is not a failure, even when somebody marked it verified
        let three = line(&p, "3");
        assert!(
            three.ends_with("no evidence") && !three.contains("failed"),
            "{three}"
        );
        r.results[0].in_newest = Some(false);
        assert!(line(&html(&[r]), "1").contains("older version"));
    }

    // rivet: verifies REQ-WAY-001
    #[test]
    fn a_run_that_broke_off_is_not_said_to_have_failed_the_test() {
        let mut r = report();
        r.results = vec![entry(
            "REQ-1",
            "Slow",
            "2026-12-22",
            "emulator",
            Outcome::Error,
        )];
        let p = html(&[r.clone()]);
        assert!(p.contains("Broke off, no result:</b> Slow"), "{p}");
        assert!(!p.contains("Failed:</b> Slow"));
        r.results[0].record.status = Outcome::Fail;
        assert!(html(&[r]).contains("Failed:</b> Slow"));
    }

    // rivet: verifies REQ-WAY-005
    #[test]
    fn a_version_nobody_can_look_up_is_marked_and_keeps_its_colour() {
        let mut r = report();
        let off = "this version isn't in the project's main branch";
        let circle = dot(&html(&[r.clone()]), "1");
        let open = "couldn't check whether this version is in";
        for (on, not, unknown) in [(Some(true), 0, 0), (Some(false), 1, 0), (None, 0, 1)] {
            r.results[0].on_main = on;
            let p = html(&[r.clone()]);
            // on the step itself, short in the picture and whole on a phone,
            // and in the list below
            let (card, rest) = p.split_once("wy-each").unwrap();
            let (list, row) = rest.split_once("What moved").unwrap();
            let n = |t: &str| card.matches(t).count();
            assert_eq!(n("not in the main branch"), not, "{on:?}");
            assert_eq!(n("main branch not checked"), unknown, "{on:?}");
            assert_eq!((n(off), n(open)), (not, unknown), "{on:?}");
            assert_eq!(list.matches(off).count(), not, "{on:?}");
            assert_eq!(list.matches(open).count(), unknown, "{on:?}");
            assert_eq!(dot(&p, "1"), circle, "{on:?}");
            // what the mark means stands once above, and only with the mark
            let means = "\"Not in the main branch\" means: measured with";
            assert_eq!(card.matches(means).count(), not, "{on:?}");
            // and on its row in "What moved", not only behind its limits
            let n = |t: &str| row.matches(t).count();
            assert_eq!((n(off), n(open)), (not, unknown), "{on:?}");
        }
    }

    /// The circle of a step in the picture.
    fn dot(page: &str, no: &str) -> String {
        let end = page
            .find(&format!("<span class=\"wy-name\"><b>{no}</b>"))
            .unwrap();
        let from = page[..end].rfind("wy-dot ").unwrap();
        page[from..end].split('"').next().unwrap().to_string()
    }

    // rivet: verifies REQ-WAY-002
    #[test]
    fn a_colour_needs_a_date_a_place_and_a_version() {
        let mut r = report();
        let p = html(&[r.clone()]);
        assert_eq!(dot(&p, "1"), "wy-dot begun at-emulator");
        assert_eq!(dot(&p, "4"), "wy-dot begun at-computer");
        assert!(!p.contains("place or version missing"), "{p}");
        // a word that is no commit is no version, and a result without a run
        // cannot be looked up
        for (commit, run) in [("", "run-1"), ("unknown", "run-1"), ("0123456789", " ")] {
            for e in &mut r.results {
                (e.record.commit, e.record.run) = (commit.into(), run.into());
            }
            let p = html(&[r.clone()]);
            assert_eq!(dot(&p, "1"), "wy-dot begun", "{commit:?} {run:?}");
            // a failure is never hidden
            assert_eq!(dot(&p, "2"), "wy-dot begun failing");
            assert_eq!(dot(&p, "4"), "wy-dot begun");
            assert!(!p.contains("measured"), "{p}");
            let body = &p[p.find("wy-map").unwrap()..];
            for c in ["at-computer", "at-emulator", "at-practice", "at-board"] {
                assert!(!body.contains(c), "{c}: {body}");
            }
            assert!(p.contains("place or version missing"), "{p}");
        }
    }

    // rivet: verifies REQ-WAY-002
    #[test]
    fn a_failure_names_its_own_place_and_the_colour_names_its_own_result() {
        let mut r = report();
        r.results = vec![
            entry(
                "REQ-1",
                "far",
                "2026-12-10",
                "drone board: X1",
                Outcome::Pass,
            ),
            entry("REQ-1", "near", "2026-12-20", "computer", Outcome::Fail),
        ];
        let p = html(&[r]);
        assert_eq!(dot(&p, "1"), "wy-dot begun failing at-board");
        let one = line(&p, "1");
        assert!(one.contains("failed</b> · computer · 20 Dec"), "{one}");
        assert!(
            one.contains("ran on real board · 10 Dec · 01234567"),
            "{one}"
        );
    }

    // rivet: verifies REQ-WAY-002
    #[test]
    fn the_same_test_name_in_two_projects_is_two_tests() {
        let mut other = report();
        other.project = "tool".into();
        other.way = None;
        other.results = vec![entry(
            "REQ-1",
            "same",
            "2026-12-21",
            "drone board: X1",
            Outcome::Pass,
        )];
        let mut r = report();
        r.results = vec![entry(
            "REQ-1",
            "same",
            "2026-12-20",
            "computer",
            Outcome::Fail,
        )];
        let p = html(&[r, other]);
        assert_eq!(dot(&p, "1"), "wy-dot begun failing at-board");
        assert!(line(&p, "1").contains("20 Dec"));
    }

    // rivet: verifies REQ-WAY-002
    #[test]
    fn a_result_from_the_future_is_named_and_counts_for_nothing() {
        let mut r = report();
        r.results = vec![entry(
            "REQ-1",
            "early",
            "2027-12-19",
            "drone board: X1",
            Outcome::Pass,
        )];
        let p = html(&[r]);
        assert_eq!(dot(&p, "1"), "wy-dot never");
        assert!(
            p.contains("Record not understood, because its date is in the future: TEST-early."),
            "{p}"
        );
        assert!(!p.contains("data-at="), "{p}");
    }

    // rivet: verifies REQ-WAY-002
    #[test]
    fn what_was_not_understood_or_is_old_is_named() {
        let mut r = report();
        r.results.push(entry(
            "REQ-9",
            "lost",
            "2026-12-19",
            "drone board: X1",
            Outcome::Pass,
        ));
        r.sent_at = at("2026-12-22T11:00");
        let p = page(
            &[r],
            &["broken".into()],
            "",
            at("2026-12-23T12:00"),
            &|_| true,
        );
        assert!(p.contains("not on the way: TEST-lost."), "{p}");
        assert!(
            p.contains("Last read a day ago or longer: app (22 Dec)"),
            "{p}"
        );
        assert!(
            p.contains("Not read so far, so not on this page: broken."),
            "{p}"
        );
        assert!(!html(&[report()]).contains("wy-warn"));
    }

    // rivet: verifies REQ-WAY-002
    #[test]
    fn a_project_without_records_is_named_and_a_long_goal_is_shown_whole_below() {
        let mut r = report();
        let way = r.way.as_mut().unwrap();
        way.goal = "A robot".into();
        way.first_proof = "It crosses the room. In other words: it works".into();
        let bare = |name: &str| {
            let mut o = report();
            o.project = name.into();
            (o.way, o.release) = (None, None);
            o.results.clear();
            o.files.clear();
            o.effort.clear();
            o
        };
        let p = html(&[r, bare("arm"), bare("leg")]);
        assert!(p.contains("No records yet from arm and leg:"), "{p}");
        assert!(p.contains("No release from arm and leg is recorded"), "{p}");
        assert!(
            p.contains("<p>A robot. First proof: <b>It crosses the room.</b></p>"),
            "{p}"
        );
        assert!(p.contains("In other words: it works.</p>"), "{p}");
        assert!(!html(&[report()]).contains("No records yet"));
    }

    // rivet: verifies REQ-WAY-002
    #[test]
    fn no_step_is_called_passed_and_all_green_results_say_what_is_not_judged() {
        const SAYS: &str = "measured; whether the whole step counts as passed isn't judged yet";
        let mut r = report();
        r.way.as_mut().unwrap().steps[0].verified = true;
        let one = |place, status| entry("REQ-1", "one", "2026-12-20", place, status);
        r.results = vec![one("drone board: X1", Outcome::Pass)];
        // whatever rivet, the place and the branch say
        for on in [Some(true), Some(false), None] {
            r.results[0].on_main = on;
            let p = html(&[r.clone()]);
            assert_eq!(dot(&p, "1"), "wy-dot begun at-board");
            assert!(line(&p, "1").contains(SAYS), "{p}");
            assert_eq!(p.matches("passed").count(), p.matches(SAYS).count(), "{p}");
        }
        // one that is no proven pass: begun, and not that sentence
        for more in [
            one("bench-7", Outcome::Pass),
            one("computer", Outcome::Error),
        ] {
            let mut r = r.clone();
            r.results.push(more);
            let p = html(&[r]);
            assert!(!p.contains("passed"), "{p}");
        }
        // the project of the goal can't be read: said, and nothing is made up
        r.trouble = "GitHub answered 500".into();
        let p = html(&[r]);
        assert!(p.contains("app can't be read right now (GitHub answered 500)."));
        assert!(!p.contains("passed"), "{p}");
    }

    // rivet: verifies REQ-WAY-002
    #[test]
    fn what_could_not_be_read_does_not_look_like_nothing_done_yet() {
        const MAY: &str = "something from app could not be read: it may hold one.";
        const NONE: &str = "No project records the goal and its steps yet.";
        let mut r = report();
        r.results.clear();
        let p = html(std::slice::from_ref(&r));
        assert!(!p.contains("it may hold one") && p.contains("No results recorded"));
        r.unread = 1;
        let p = html(std::slice::from_ref(&r));
        assert_eq!(dot(&p, "1"), "wy-dot never");
        assert!(p.contains("No record of step 1") && p.contains(MAY), "{p}");
        assert!(!p.contains("No results recorded"), "{p}");
        // on the step itself, and only where the project's entries reach
        assert!(line(&p, "1").contains("couldn't be read"), "{p}");
        assert!(line(&p, "2").ends_with("no evidence"), "{p}");
        assert!(!p.contains("No record of step 1 and 2"), "{p}");
        r.feeds = None;
        let p = html(std::slice::from_ref(&r));
        for no in ["1", "2", "3", "4"] {
            assert!(line(&p, no).contains("couldn't be read"), "{no}: {p}");
        }
        // the goal itself: not recorded, not understood, and never read
        r.way = None;
        let p = html(std::slice::from_ref(&r));
        assert!(!p.contains(NONE) && p.contains("The goal and its steps are not known"));
        r.unread = 0;
        assert!(html(std::slice::from_ref(&r)).contains(NONE));
        r.trouble = "GitHub answered 502".into();
        assert!(!html(std::slice::from_ref(&r)).contains(NONE));
        let now = at("2026-12-23T12:00");
        assert!(!page(&[], &["app".into()], "", now, &|_| true).contains(NONE));
    }

    // rivet: verifies REQ-WAY-002
    #[test]
    fn a_picture_needs_a_result_that_ran_and_the_file_in_its_repository() {
        let mut r = report();
        r.files = vec![File {
            title: "The pins".into(),
            artifact: "TEST-beta".into(),
            kind: "image".into(),
            sha256: "ab".repeat(32),
            here: true,
            limits: String::new(),
        }];
        let show = |r: &Report| {
            let p = page(
                std::slice::from_ref(r),
                &[],
                "",
                at("2026-12-23T12:00"),
                &|_| true,
            );
            let f = p.split("<figure").nth(1).unwrap();
            f.split("</figure>").next().unwrap().to_string()
        };
        let with = |day: &str, status| {
            let mut x = r.clone();
            x.results = vec![entry("REQ-2", "beta", day, "drone board: X1", status)];
            show(&x)
        };
        assert!(with("2026-12-20", Outcome::Pass).contains("<img"));
        for f in [
            with("2026-12-20", Outcome::Skip),
            with("2027-12-20", Outcome::Pass),
        ] {
            assert!(!f.contains("<img") && !f.contains("at-board"), "{f}");
        }
        r.files[0].here = false;
        r.results = vec![entry(
            "REQ-2",
            "beta",
            "2026-12-20",
            "drone board: X1",
            Outcome::Pass,
        )];
        assert!(!show(&r).contains("<img"));
    }

    // rivet: verifies REQ-WAY-001
    #[test]
    fn a_result_is_new_on_the_day_it_came_and_what_is_not_listed_is_counted() {
        let mut r = report();
        let mut late = entry(
            "REQ-1",
            "late",
            "2026-12-01",
            "drone board: X1",
            Outcome::Fail,
        );
        late.came = Some(at("2026-12-22T09:00"));
        let mut twice = late.clone();
        twice.step = "REQ-2".into();
        r.results = vec![late, twice];
        for n in 0..MOVED_MAX + 2 {
            let mut e = entry(
                "REQ-1",
                "same",
                "2026-12-20",
                "drone board: X1",
                Outcome::Pass,
            );
            e.record.run = format!("r{n}");
            r.results.push(e);
        }
        r.older = 4;
        let p = html(&[r]);
        let moved = p.split("What moved").nth(1).unwrap();
        let stamp = at("2026-12-22T09:00").timestamp();
        assert_eq!(moved.matches(&format!(r#"data-at="{stamp}""#)).count(), 1);
        assert!(
            moved.contains("7 older results are not listed here."),
            "{p}"
        );
    }

    // rivet: verifies REQ-WAY-002
    #[test]
    fn a_statement_older_than_a_result_for_its_step_is_marked() {
        let mark = "This may be out of date";
        let with = |step: &str, day: &str, status| {
            let mut r = report();
            r.way.as_mut().unwrap().hold.as_mut().unwrap().step = "REQ-1".into();
            r.results = vec![entry(step, "joined", day, "drone board: X1", status)];
            html(&[r])
        };
        // said on 20 December
        let p = with("REQ-1", "2026-12-21", Outcome::Pass);
        assert!(p.contains(mark) && p.contains("from 21 December 2026, later,"));
        let p = with("REQ-1", "2026-12-20", Outcome::Fail);
        assert!(p.contains("from the same day there is a result"), "{p}");
        assert!(!with("REQ-1", "2026-12-19", Outcome::Pass).contains(mark));
        assert!(!with("REQ-2", "2026-12-21", Outcome::Pass).contains(mark));
        assert!(!with("REQ-1", "2026-12-21", Outcome::Skip).contains(mark));
    }

    // rivet: verifies REQ-WAY-001
    #[test]
    fn a_release_goal_too_long_for_its_card_stands_whole_below() {
        let mut r = report();
        let long = "many words ".repeat(30);
        r.release.as_mut().unwrap().goal = long.clone();
        let p = html(&[r]);
        assert!(p.contains("Its goal is in the list below."), "{p}");
        assert!(p.contains(&format!(": {}.</p>", long.trim())), "{p}");
        assert!(!html(&[report()]).contains("in the list below"));
    }

    // rivet: verifies REQ-WAY-002
    #[test]
    fn a_step_without_a_colour_says_what_is_missing() {
        let with = |env: &str, commit: &str, doubt: &str| {
            let mut e = entry("REQ-1", "one", "2026-12-20", env, Outcome::Pass);
            (e.record.commit, e.record.doubt) = (commit.into(), doubt.into());
            let mut r = report();
            r.results = vec![e];
            html(&[r])
        };
        assert!(with("drone board: X1", "", "").contains("a part, 20 Dec, version not recorded<"));
        assert!(with("", "0123456", "").contains("a part, 20 Dec, place not recorded<"));
        assert!(
            with("board", "0123456", "").contains("a part, 20 Dec, which board is not recorded<")
        );
        assert!(
            with("drone board: X1", "0123456", "x").contains("a part, 20 Dec, does not count yet<")
        );
        assert!(with("drone board: X1", "0123456", "").contains("measured, 20 Dec<"));
    }

    // rivet: verifies REQ-WAY-001
    #[test]
    fn work_that_feeds_no_step_and_changes_without_a_label_are_named() {
        let mut other = report();
        other.project = "tool".into();
        other.way = None;
        other.results.clear();
        other.release.as_mut().unwrap().steps.clear();
        other.effort = vec![Week {
            monday: "2026-12-21".parse().unwrap(),
            product: 3,
            safety: 0,
            upkeep: 0,
            unsorted: 7,
        }];
        let p = html(&[report(), other]);
        assert!(
            p.contains("<b>One other project</b> reported a release that feeds no step: tool."),
            "{p}"
        );
        assert!(
            p.contains("for step 1<") && p.contains("Said by app on <b>20 December 2026</b>"),
            "{p}"
        );
        assert!(
            p.contains("Not sorted: 7") && p.contains("counts as not sorted"),
            "{p}"
        );
        // without any label the box is left out
        let mut none = report();
        none.effort = vec![Week {
            monday: "2026-12-21".parse().unwrap(),
            product: 0,
            safety: 0,
            upkeep: 0,
            unsorted: 7,
        }];
        assert!(!html(&[none]).contains("Where the effort went"));
    }

    // rivet: verifies REQ-WAY-001
    #[test]
    fn what_a_run_says_of_itself_is_never_folded_and_the_warning_names_the_title_only() {
        let mut r = report();
        let hold = r.way.as_ref().unwrap().hold.clone().unwrap();
        let mut e = entry(
            &hold.step,
            "one",
            "2026-12-23",
            "drone board: X1",
            Outcome::Pass,
        );
        let long = format!(
            "{}one shared stack, known fault",
            "3 of 3 equal; ".repeat(20)
        );
        e.figures = long.clone();
        r.results = vec![e];
        let p = html(&[r]);
        let (_, moved) = p.split_once("What moved").unwrap();
        let row = moved.split("</li>").next().unwrap();
        let seen = row.split("<details").next().unwrap();
        assert!(seen.contains(&format!("one ({long})")), "{row}");
        assert_eq!(p.matches("known fault").count(), 1, "{p}");
    }

    // rivet: verifies REQ-WAY-001
    #[test]
    fn a_statement_with_its_time_is_out_of_date_only_after_a_later_result() {
        let shown = |said: &str, day_only: bool, ran: &str| {
            let mut r = report();
            let hold = r.way.as_mut().unwrap().hold.as_mut().unwrap();
            (hold.said_at, hold.day_only) = (at(said), day_only);
            let mut e = entry(&hold.step, "one", "2026-12-20", "emulator", Outcome::Pass);
            e.record.at = at(ran);
            r.results = vec![e];
            html(&[r])
        };
        let warns = |p: &str| p.contains("This may be out of date");
        assert!(!warns(&shown(
            "2026-12-20T18:46",
            false,
            "2026-12-20T17:46"
        )));
        assert!(warns(&shown("2026-12-20T18:46", false, "2026-12-20T18:47")));
        // only the day is known: the same day may be before or after
        assert!(warns(&shown("2026-12-20T12:00", true, "2026-12-20T08:00")));
        assert!(!warns(&shown("2026-12-20T12:00", true, "2026-12-19T08:00")));
        // a statement from the future would never be out of date
        assert!(warns(&shown("2030-01-01T12:00", false, "2026-12-20T08:00")));
    }

    // rivet: verifies REQ-WAY-001
    #[test]
    fn the_newest_four_show_the_rest_folds_and_the_source_stands_on_top() {
        let mut r = report();
        r.source = "Typed in by hand.".into();
        for d in 10..13 {
            let day = format!("2026-12-{d}");
            r.results.push(entry(
                "",
                &format!("old{d}"),
                &day,
                "drone board: X1",
                Outcome::Pass,
            ));
        }
        r.results[0].limits = "One flight only.".into();
        let p = html(&[r]);
        let (first, more) = p.split_once("wy-more").unwrap();
        assert!(first.contains("old12") && !first.contains("old11"), "{p}");
        assert!(more.contains("old11") && more.contains("old10"), "{p}");
        assert!(
            more.contains("<span class=\"wy-nmore\">2</span> more"),
            "{p}"
        );
        assert!(p.contains("What it does not show</summary>One flight only."));
        let top = p.find("Typed in by hand.").unwrap();
        assert!(top < p.find("wy-map").unwrap());
        // what is missing is said in the fold-out only
        assert!(!p[..p.find("wy-each").unwrap()].contains("not compared"));
    }

    // rivet: verifies REQ-WAY-003
    #[test]
    fn a_file_shows_only_with_its_record_and_its_checksum() {
        let mut r = report();
        let sha = "ab".repeat(32);
        r.files = vec![File {
            title: "The pins".into(),
            artifact: "TEST-beta".into(),
            kind: "image".into(),
            sha256: sha.clone(),
            here: true,
            limits: "No motor connected.".into(),
        }];
        let show = |r: &Report, here: bool| {
            page(
                std::slice::from_ref(r),
                &[],
                "",
                at("2026-12-23T12:00"),
                &|_| here,
            )
        };
        let p = show(&r, true);
        for want in [
            &format!("<img src=\"api/way/files/{sha}\"")[..],
            "TEST-beta",
            "18 Dec",
            "No motor connected.",
            ">failed</b>",
        ] {
            assert!(p.contains(want), "{want}: {p}");
        }
        let gone = show(&r, false);
        assert!(
            !gone.contains("<img") && gone.contains("The file is missing"),
            "{gone}"
        );
        r.files[0].artifact = "TEST-nobody".into();
        let p = show(&r, true);
        assert!(
            !p.contains("<img") && p.contains("No recorded result names this file"),
            "{p}"
        );
        assert!(show(&report(), true).contains("No project has recorded a picture or video yet."));
        // a step in work that never ran has a frame that says so
        let mut r = report();
        r.release.as_mut().unwrap().steps.push("REQ-3".into());
        let p = show(&r, true);
        assert_eq!(p.matches("No result was reported.").count(), 1);
        assert!(p.contains("<b>3 Join</b> Nothing to see here yet."), "{p}");
    }

    // rivet: verifies REQ-WAY-001
    #[test]
    fn what_a_project_sends_is_text_on_the_page() {
        let mut r = report();
        let bad = "<img src=x onerror=1>";
        r.source = bad.into();
        r.release.as_mut().unwrap().goal = bad.into();
        let w = r.way.as_mut().unwrap();
        w.goal = bad.into();
        w.to = bad.into();
        w.steps[0].title = bad.into();
        w.steps[0].no = bad.into();
        w.later[0] = bad.into();
        w.hold.as_mut().unwrap().why = bad.into();
        for e in &mut r.results {
            e.title = bad.into();
            e.figures = bad.repeat(9);
            e.record.environment = bad.into();
            e.record.commit = bad.into();
            e.record.artifact = bad.into();
        }
        r.files = vec![File {
            title: bad.into(),
            artifact: bad.into(),
            kind: "image".into(),
            sha256: bad.into(),
            here: true,
            limits: bad.into(),
        }];
        assert!(!html(&[r]).contains("<img src=x"));
    }
}
