//! What the Agents page says besides the list, for the owner role
//! (REQ-AGENT-WATCH-001): cards a session could not deliver, and a project
//! with CI runs whose session is not heard from.

use super::Agent;
use crate::hub::model::JobRecord;
use std::collections::{BTreeMap, HashMap};
use std::sync::Mutex;

/// Cards waiting this long are shown (seconds).
pub const UNSENT_AFTER_S: i64 = 30 * 60;
/// A project counts as active with a run created this recently (seconds).
pub const ACTIVE_S: i64 = 6 * 3600;
/// A run this much later than the last heartbeat means that somebody works
/// there unheard (seconds).
pub const SILENT_S: i64 = 2 * 3600;

/// What a heartbeat said about the session's undelivered cards.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Unsent {
    pub n: u32,
    /// When the oldest was written (Unix seconds).
    pub since: i64,
    /// When the heartbeat said so.
    pub said: i64,
}

/// Each agent row's last word, in memory: the next heartbeat repeats it.
#[derive(Default)]
pub struct Cards(Mutex<HashMap<String, Unsent>>);

impl Cards {
    /// Read `unsent` and `unsent_since` of a heartbeat. `unsent: 0` clears;
    /// one field alone, or a value that cannot be, changes nothing.
    pub fn heard(&self, agent: &str, beat: &serde_json::Value, now: i64) {
        let n = beat["unsent"].as_u64().and_then(|n| u32::try_from(n).ok());
        let since = beat["unsent_since"].as_i64();
        let Ok(mut m) = self.0.lock() else { return };
        match (n, since) {
            (Some(0), _) => {
                m.remove(agent);
            }
            // an unknown agent id can only come from an any-agent token
            (Some(n), Some(since))
                if since > 0 && since <= now && (m.len() < 1000 || m.contains_key(agent)) =>
            {
                let said = now;
                m.insert(agent.to_string(), Unsent { n, since, said });
            }
            _ => {}
        }
    }

    /// The agents of the list with cards waiting too long, longest first.
    pub fn waiting(&self, agents: &[Agent], now: i64) -> Vec<(String, Unsent)> {
        let m = self.0.lock().map(|m| m.clone()).unwrap_or_default();
        let mut out: Vec<(String, Unsent)> = agents
            .iter()
            .filter_map(|a| m.get(&a.id).map(|u| (a.name.clone(), *u)))
            .filter(|(_, u)| now - u.since >= UNSENT_AFTER_S)
            .collect();
        out.sort_by_key(|(_, u)| u.since);
        out
    }
}

/// A project with runs, and when its session was last heard (never: `None`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Silent {
    pub repo: String,
    pub run_at: i64,
    pub beat_at: Option<i64>,
}

/// What the CI records say about sessions nobody hears.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Unheard {
    pub silent: Vec<Silent>,
    /// Active projects no agent is registered for.
    pub no_agent: Vec<String>,
    /// No run at all within [`ACTIVE_S`]: nothing can be said.
    pub no_data: bool,
}

/// A run somebody working on the project started: a push or a pull request,
/// not a schedule and not dependabot.
fn by_work(r: &JobRecord) -> bool {
    matches!(r.ev.as_str(), "push" | "pull_request")
        && !r
            .br
            .as_deref()
            .is_some_and(|b| b.starts_with("dependabot/"))
}

pub fn unheard(agents: &[Agent], recs: &[JobRecord], now: i64) -> Unheard {
    // a run began with the first job of its first attempt: a re-run or a late
    // job is no sign that somebody is at work
    let mut runs: BTreeMap<(&str, u64), (i64, bool)> = BTreeMap::new();
    for r in recs.iter().filter(|r| r.att <= 1) {
        let e = runs.entry((&r.repo, r.run)).or_insert((r.c, by_work(r)));
        e.0 = e.0.min(r.c);
    }
    runs.retain(|_, (c, _)| *c <= now && now - *c <= ACTIVE_S);
    let mut last: BTreeMap<&str, i64> = BTreeMap::new();
    for ((repo, _), (c, _)) in runs.iter().filter(|(_, (_, work))| *work) {
        let t = last.entry(repo).or_insert(*c);
        *t = (*c).max(*t);
    }
    let mut out = Unheard {
        no_data: runs.is_empty(),
        ..Default::default()
    };
    for (repo, run_at) in last {
        let of = |a: &&Agent| {
            let claimed = a.repo.as_deref().map(|r| r.rsplit('/').next().unwrap_or(r));
            a.name == repo || claimed == Some(repo)
        };
        let mine: Vec<&Agent> = agents.iter().filter(of).collect();
        if mine.is_empty() {
            out.no_agent.push(repo.to_string());
            continue;
        }
        // two rows of one agent: the latest heartbeat of either counts
        let beat_at = mine
            .iter()
            .filter_map(|a| a.last_heartbeat.map(|t| t.timestamp()))
            .max();
        if beat_at.is_none_or(|b| run_at - b >= SILENT_S) {
            out.silent.push(Silent {
                repo: repo.to_string(),
                run_at,
                beat_at,
            });
        }
    }
    out
}

/// The block above the list; empty when there is nothing to say.
pub fn view(waiting: &[(String, Unsent)], u: &Unheard, now: i64) -> String {
    use crate::dashboard::fleet::esc;
    let long = |t: i64| {
        let ago = crate::decisions::rel_ago(t, now);
        ago.trim_end_matches(" ago").to_string()
    };
    let mut li: Vec<String> = waiting
        .iter()
        .map(|(name, w)| {
            let cards = if w.n == 1 { "card" } else { "cards" };
            format!(
                "<li class=\"amber\"><strong>{}</strong>: {} {cards} not delivered for {}, as of {}. The session could not send them to warte.</li>",
                esc(name),
                w.n,
                long(w.since),
                crate::timefmt::ago_html(w.said, now),
            )
        })
        .collect();
    li.extend(u.silent.iter().map(|s| {
        let heard = match s.beat_at {
            Some(b) => format!("not heard from for {}", long(b)),
            None => "never heard from".to_string(),
        };
        format!(
            "<li class=\"amber\"><strong>{}</strong>: {heard}; last CI run {}.</li>",
            esc(&s.repo),
            crate::timefmt::ago_html(s.run_at, now),
        )
    }));
    if !u.no_agent.is_empty() {
        li.push(format!(
            "<li>CI runs in the last 6 h, but no agent registered: {}.</li>",
            esc(&u.no_agent.join(", "))
        ));
    }
    if u.no_data {
        li.push("<li>No CI run is known for the last 6 h, so warte can't say whether a session is missing.</li>".into());
    }
    if li.is_empty() {
        return String::new();
    }
    format!(
        "<div class=\"needs-a-look\"><h3>Needs a look</h3><ul>{}</ul></div>",
        li.concat()
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::DateTime;
    use serde_json::json;

    const NOW: i64 = 1_800_000_000;
    const H: i64 = 3600;

    fn agent(id: &str, name: &str, repo: Option<&str>, beat: Option<i64>) -> Agent {
        let t = DateTime::from_timestamp(NOW, 0).unwrap();
        Agent {
            id: id.into(),
            name: name.into(),
            repo: repo.map(Into::into),
            identity_type: "notice".into(),
            cert_expires_at: None,
            access_rights: vec![],
            last_heartbeat: beat.map(|b| DateTime::from_timestamp(b, 0).unwrap()),
            health_status: super::super::HealthStatus::Healthy,
            instance_id: "i".into(),
            created_at: t,
            updated_at: t,
        }
    }

    fn run(repo: &str, ev: &str, br: &str, c: i64) -> JobRecord {
        serde_json::from_value(json!({
            "d": "2027-01-15", "id": c, "run": c, "att": 1, "repo": repo, "wf": "CI",
            "job": "test", "pool": "p", "runner": "", "ev": ev, "c": c, "s": null,
            "e": null, "r": "success", "br": br
        }))
        .unwrap()
    }

    // rivet: verifies REQ-AGENT-WATCH-001
    #[test]
    fn undelivered_cards_show_after_half_an_hour_and_bad_numbers_change_nothing() {
        let c = Cards::default();
        let a = [agent("1", "app", None, Some(NOW))];
        c.heard("1", &json!({"unsent": 2, "unsent_since": NOW - H}), NOW);
        let w = c.waiting(&a, NOW);
        assert_eq!((w[0].0.as_str(), w[0].1.n), ("app", 2));
        let page = view(&w, &Unheard::default(), NOW);
        assert!(page.contains("2 cards not delivered for 60 min,"), "{page}");
        for bad in [
            json!({}),
            json!({"unsent": 5}),
            json!({"unsent_since": NOW}),
            json!({"unsent": 5, "unsent_since": NOW + 1}),
            json!({"unsent": -1, "unsent_since": NOW - H}),
            json!({"unsent": "5", "unsent_since": NOW - H}),
        ] {
            c.heard("1", &bad, NOW);
            assert_eq!(c.waiting(&a, NOW), w, "{bad}");
        }
        c.heard("1", &json!({"unsent": 0}), NOW);
        assert!(c.waiting(&a, NOW).is_empty(), "delivered");
        let just = NOW - UNSENT_AFTER_S;
        c.heard("1", &json!({"unsent": 1, "unsent_since": just + 1}), NOW);
        assert!(c.waiting(&a, NOW).is_empty(), "not half an hour yet");
        assert_eq!(c.waiting(&a, NOW + 1).len(), 1);
    }

    // rivet: verifies REQ-AGENT-WATCH-002
    #[test]
    fn a_silent_agent_is_not_shown_as_healthy() {
        use super::super::{health, HealthStatus};
        let at = |s: i64| DateTime::from_timestamp(s, 0);
        let now = at(NOW).unwrap();
        assert_eq!(health(None, now), HealthStatus::Unknown);
        assert_eq!(health(at(NOW - 15 * 60), now), HealthStatus::Healthy);
        let silent = health(at(NOW - 15 * 60 - 1), now);
        assert_eq!(silent, HealthStatus::Unhealthy);
        assert_eq!(silent.badge(), ("gray", "not heard from"));
    }

    // rivet: verifies REQ-AGENT-WATCH-001
    #[test]
    fn a_rerun_or_a_late_job_is_no_new_run() {
        let mut again = run("app", "push", "main", NOW - H);
        (again.run, again.att) = (1, 2);
        let mut first = run("lib", "push", "main", NOW - 7 * H);
        let mut late = run("lib", "push", "main", NOW - H);
        (first.run, late.run) = (2, 2);
        let u = unheard(&[], &[again, first, late], NOW);
        assert!(u.no_agent.is_empty() && u.no_data, "{u:?}");
    }

    // rivet: verifies REQ-AGENT-WATCH-001
    #[test]
    fn an_active_project_with_a_silent_session_is_named() {
        let agents = [
            agent("1", "quiet", None, Some(NOW - 9 * H)),
            agent("2", "never", None, None),
            agent("3", "fine", None, Some(NOW - 60)),
            // ended after its last push: nobody works there unheard
            agent("4", "ended", None, Some(NOW - 5 * H)),
            // two rows, one alive
            agent("5", "twice", None, None),
            agent("6", "other-name", Some("example-org/twice"), Some(NOW - 60)),
            agent("7", "timer", None, None),
            agent("8", "bumps", None, None),
        ];
        let recs = [
            run("quiet", "push", "main", NOW - H),
            run("never", "pull_request", "feat", NOW - H),
            run("fine", "push", "main", NOW - H),
            run("ended", "push", "main", NOW - 5 * H),
            run("twice", "push", "main", NOW - H),
            run("timer", "schedule", "main", NOW - H),
            run("bumps", "pull_request", "dependabot/cargo/x", NOW - H),
            run("nobody", "push", "main", NOW - H),
            run("old", "push", "main", NOW - 7 * H),
        ];
        let u = unheard(&agents, &recs, NOW);
        let named: Vec<&str> = u.silent.iter().map(|s| s.repo.as_str()).collect();
        assert_eq!(named, ["never", "quiet"]);
        assert_eq!(u.no_agent, ["nobody"]);
        assert!(!u.no_data);
        let page = view(&[], &u, NOW);
        assert!(
            page.contains("not heard from for 9 h; last CI run")
                && page.contains("never heard from")
        );
        // no current records: said, not shown as fine
        let u = unheard(&agents, &recs[8..], NOW);
        assert!(u.no_data && u.silent.is_empty());
        assert!(view(&[], &u, NOW).contains("can't say"));
        assert_eq!(view(&[], &Unheard::default(), NOW), "");
    }
}
