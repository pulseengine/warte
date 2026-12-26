//! What a project plans next, from the `release` of its rivet artifacts
//! (REQ-RELEASES-001). Counted as `rivet release status` counts, with the one
//! difference that the release's goal is not one of its entries. Nothing here
//! reads a file, a clock or the network.

use super::read::Parsed;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// How many open entries of a release are named; the count is of all.
pub const NAMED: usize = 200;

/// What makes an entry ready, from `release:` in `rivet.yaml`.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Rule {
    /// Beside `verified` and `accepted`.
    pub ready_when: Vec<String>,
    /// The project also counts by coverage, which only rivet can do.
    pub coverage: bool,
}

#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Plan {
    /// The newest release that is out; empty when there is none.
    pub newest: String,
    /// The releases after it, the next one first.
    pub ahead: Vec<Planned>,
    /// Releases whose names cannot be put in an order with the newest.
    #[serde(default)]
    pub unordered: Vec<Planned>,
    /// Entries still open in releases that are out.
    pub behind: usize,
    /// Open entries without a release.
    pub unplanned: usize,
    /// Ready is counted without the project's coverage rule.
    #[serde(default)]
    pub coverage: bool,
}

#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Planned {
    pub version: String,
    /// The title of its one entry with the tag `release-goal`; else empty.
    pub goal: String,
    /// More than one entry says that it is the goal.
    #[serde(default)]
    pub goals: usize,
    #[serde(default)]
    pub reached: bool,
    pub ready: usize,
    pub total: usize,
    /// The steps of the way that its goal feeds.
    #[serde(default)]
    pub steps: Vec<String>,
    /// What is still open, at most [`NAMED`].
    #[serde(default)]
    pub open: Vec<Open>,
}

#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Open {
    pub id: String,
    pub title: String,
    pub status: String,
    /// It guards safety or security, or something that does names it.
    #[serde(default)]
    pub guards: bool,
    /// The steps of the way it feeds.
    #[serde(default)]
    pub steps: Vec<String>,
    /// Open entries that link to it.
    #[serde(default)]
    pub needed_by: Vec<String>,
}

/// A name as its letters and its numbers: `app-v1.10.0` is `("app-", [1, 10, 0])`.
pub(super) fn number(v: &str) -> Option<(&str, Vec<u64>)> {
    let at = v.find(|c: char| c.is_ascii_digit())?;
    let name = v[..at].strip_suffix('v').unwrap_or(&v[..at]);
    let core = v[at..].split(['-', '+']).next().unwrap_or_default();
    let n: Result<Vec<u64>, _> = core.split('.').map(str::parse).collect();
    n.ok().map(|n| (name, n))
}

/// Words of a type that stand for a hazard, a loss or what guards against one.
const GUARDS: &[&str] = &[
    "loss",
    "hazard",
    "constraint",
    "uca",
    "scenario",
    "safety",
    "security",
    "sec",
    "cybersecurity",
    "threat",
    "advisory",
];

fn guards(kind: &str) -> bool {
    kind.split(['-', '_']).any(|w| GUARDS.contains(&w))
}

impl Parsed {
    /// The plan, with `newest` the newest release that is out and `home` the
    /// project whose steps count.
    pub fn plan(&self, home: &str, newest: &str, rule: &Rule) -> Plan {
        let all = &self.artifacts;
        let ready = |s: &str| {
            matches!(s, "verified" | "accepted") || rule.ready_when.iter().any(|r| r == s)
        };
        let tag = format!("step:{home}:");
        let steps = |tags: &[String]| -> Vec<String> {
            let of = tags.iter().filter_map(|t| t.strip_prefix(&tag));
            let once: BTreeSet<String> = of.map(String::from).collect();
            once.into_iter().collect()
        };
        // who links to it, and whether one of them or its targets guards
        let mut needed: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
        let mut guarded: BTreeSet<&str> = BTreeSet::new();
        for a in all.values() {
            for (_, to) in &a.links {
                if !ready(&a.status) {
                    needed.entry(to).or_default().insert(&a.id);
                }
                if guards(&a.kind) {
                    guarded.insert(to);
                }
                if all.get(to).is_some_and(|t| guards(&t.kind)) {
                    guarded.insert(&a.id);
                }
            }
        }
        let mut by: BTreeMap<&str, Planned> = BTreeMap::new();
        let mut plan = Plan {
            newest: newest.into(),
            coverage: rule.coverage,
            ..Plan::default()
        };
        for a in all.values() {
            let open = !ready(&a.status);
            if a.release.is_empty() {
                plan.unplanned += usize::from(open);
                continue;
            }
            let p = by.entry(&a.release).or_default();
            if a.tags.iter().any(|t| t == "release-goal") {
                p.goals += 1;
                p.goal = a.title.clone();
                p.reached = a.verified();
                p.steps = steps(&a.tags);
                continue;
            }
            p.total += 1;
            p.ready += usize::from(!open);
            if open && p.open.len() < NAMED {
                p.open.push(Open {
                    id: a.id.clone(),
                    title: a.title.clone(),
                    status: a.status.clone(),
                    guards: guards(&a.kind) || guarded.contains(a.id.as_str()),
                    steps: steps(&a.tags),
                    needed_by: needed
                        .get(a.id.as_str())
                        .map(|s| s.iter().map(|s| s.to_string()).collect())
                        .unwrap_or_default(),
                });
            }
        }
        let out = number(newest);
        for (version, mut p) in by {
            p.version = version.into();
            if p.goals > 1 {
                // which one is meant is not known
                (p.goal, p.reached, p.steps) = (String::new(), false, vec![]);
            }
            match (number(version), &out) {
                (Some((n, v)), Some((name, last))) if n == *name => {
                    if v > *last {
                        plan.ahead.push(p);
                    } else {
                        plan.behind += p.total - p.ready;
                    }
                }
                // nothing is out yet: everything is ahead
                (Some(_), None) if newest.is_empty() => plan.ahead.push(p),
                _ => plan.unordered.push(p),
            }
        }
        plan.ahead.sort_by(|a, b| {
            let of = |p: &Planned| number(&p.version).map(|(n, v)| (v, n.to_string()));
            of(a).cmp(&of(b))
        });
        plan
    }
}

#[cfg(test)]
mod tests {
    use super::super::read::{parse, rule, Files};
    use super::*;

    fn parsed(entries: &[&str]) -> Parsed {
        let text = format!("artifacts:\n{}", entries.concat());
        let files: Files = [("artifacts/a.yaml".to_string(), text.into_bytes())].into();
        let p = parse("example-org/app", &files, "results");
        assert!(p.problems.is_empty(), "{:?}", p.problems);
        p
    }

    fn entry(id: &str, kind: &str, status: &str, release: &str, more: &str) -> String {
        let release = match release {
            "" => String::new(),
            r => format!(", release: {r}"),
        };
        format!("  - {{id: {id}, type: {kind}, title: T {id}, status: {status}{release}{more}}}\n")
    }

    fn plan_of(entries: &[String], newest: &str) -> Plan {
        let e: Vec<&str> = entries.iter().map(String::as_str).collect();
        parsed(&e).plan("robot", newest, &Rule::default())
    }

    fn names(p: &[Planned]) -> Vec<(&str, usize, usize)> {
        p.iter()
            .map(|p| (p.version.as_str(), p.ready, p.total))
            .collect()
    }

    // rivet: verifies REQ-RELEASES-001
    #[test]
    fn the_next_release_is_the_lowest_after_the_newest_one_out() {
        let e = [
            entry("A-1", "feature", "draft", "v0.10.0", ""),
            entry("A-2", "feature", "verified", "v0.9.0", ""),
            entry("A-3", "feature", "accepted", "v0.9.0", ""),
            entry("A-4", "feature", "implemented", "v0.9.0", ""),
            entry("A-5", "feature", "draft", "v0.8.0", ""),
            entry("A-6", "feature", "verified", "v0.8.0", ""),
            entry("A-7", "feature", "draft", "v0.2.0", ""),
            entry("A-8", "feature", "draft", "", ""),
            entry("A-9", "feature", "verified", "", ""),
            entry("B-1", "feature", "draft", "someday", ""),
        ];
        let p = plan_of(&e, "v0.8.0");
        assert_eq!(names(&p.ahead), [("v0.9.0", 2, 3), ("v0.10.0", 0, 1)]);
        // what is out is not next, and what it left open is counted
        assert_eq!((p.behind, p.unplanned), (2, 1));
        assert_eq!(names(&p.unordered), [("someday", 0, 1)]);
        assert_eq!(p.ahead[0].open.len(), 1);
        assert_eq!(p.ahead[0].open[0].id, "A-4");
        // nothing is out: the lowest is next
        let p = plan_of(&e, "");
        assert_eq!(p.ahead[0].version, "v0.2.0");
        assert_eq!(p.behind, 0);
    }

    // rivet: verifies REQ-RELEASES-001
    #[test]
    fn a_release_with_a_name_before_its_number_is_ordered_too_and_another_line_is_not_mixed_in() {
        let e = [
            entry("A-1", "feature", "draft", "app-v1.10.0", ""),
            entry("A-2", "feature", "draft", "app-v1.9.0", ""),
            entry("A-3", "feature", "draft", "tool-v3.0.0", ""),
        ];
        let p = plan_of(&e, "app-v1.8.0");
        let ahead: Vec<&str> = p.ahead.iter().map(|p| p.version.as_str()).collect();
        assert_eq!(ahead, ["app-v1.9.0", "app-v1.10.0"]);
        assert_eq!(names(&p.unordered), [("tool-v3.0.0", 0, 1)]);
        assert_eq!(number("v1.2.0-rc.1"), Some(("", vec![1, 2, 0])));
        assert_eq!(number("next"), None);
    }

    // rivet: verifies REQ-RELEASES-001
    #[test]
    fn the_goal_is_no_entry_and_two_goals_are_none() {
        let goal = |id: &str, status: &str| {
            let tags = r#", tags: [release-goal, "step:robot:REQ-2", "step:other:REQ-9"]"#;
            entry(id, "feature", status, "v1.0.0", tags)
        };
        let work = entry("A-1", "feature", "draft", "v1.0.0", "");
        let p = plan_of(&[goal("G-1", "approved"), work.clone()], "");
        let r = &p.ahead[0];
        assert_eq!((r.goal.as_str(), r.goals, r.reached), ("T G-1", 1, false));
        assert_eq!(
            (r.ready, r.total, r.steps.clone()),
            (0, 1, vec!["REQ-2".to_string()])
        );
        let p = plan_of(&[goal("G-1", "verified"), work.clone()], "");
        assert!(p.ahead[0].reached);
        let both = [goal("G-1", "verified"), goal("G-2", "approved"), work];
        let r = &plan_of(&both, "").ahead[0];
        assert_eq!((r.goal.as_str(), r.goals, r.reached), ("", 2, false));
        assert!(r.steps.is_empty());
    }

    // rivet: verifies REQ-RELEASES-001
    #[test]
    fn ready_follows_the_projects_own_rule() {
        let e = [
            entry("A-1", "feature", "resolved", "v1.0.0", ""),
            entry("A-2", "feature", "draft", "v1.0.0", ""),
        ];
        let e: Vec<&str> = e.iter().map(String::as_str).collect();
        let of = |yaml: &str| parsed(&e).plan("robot", "", &rule(yaml.as_bytes()));
        assert_eq!(names(&of("sources: []").ahead), [("v1.0.0", 0, 2)]);
        let p = of("release: {ready-when: [resolved], require: coverage}");
        assert_eq!(names(&p.ahead), [("v1.0.0", 1, 2)]);
        assert!(p.coverage);
    }

    // rivet: verifies REQ-RELEASES-001
    #[test]
    fn an_entry_that_guards_is_marked_and_so_is_one_linked_to_it() {
        let to = |id: &str| format!(", links: [{{type: satisfies, target: {id}}}]");
        let e = [
            entry("SC-1", "sec-constraint", "approved", "", ""),
            entry("REQ-1", "requirement", "draft", "v1.0.0", &to("SC-1")),
            entry("REQ-2", "requirement", "draft", "v1.0.0", ""),
            entry("TEST-2", "verification", "draft", "v1.0.0", &to("REQ-2")),
            entry("TEST-3", "verification", "verified", "v1.0.0", &to("REQ-2")),
            entry("H-1", "hazard", "draft", "v1.0.0", &to("REQ-4")),
            entry("REQ-4", "requirement", "draft", "v1.0.0", ""),
        ];
        let p = plan_of(&e, "");
        let of = |id: &str| p.ahead[0].open.iter().find(|o| o.id == id).unwrap();
        for (id, guards) in [
            ("REQ-1", true),
            ("REQ-2", false),
            ("TEST-2", false),
            ("H-1", true),
            ("REQ-4", true),
        ] {
            assert_eq!(of(id).guards, guards, "{id}");
        }
        // only open entries wait for it
        assert_eq!(of("REQ-2").needed_by, ["TEST-2"]);
        assert!(guards("safety-goal") && guards("loss_scenario") && !guards("secondary-goal"));
    }

    // rivet: verifies REQ-RELEASES-001
    #[test]
    fn more_open_entries_than_are_named_are_still_counted() {
        let e: Vec<String> = (0..NAMED + 3)
            .map(|n| entry(&format!("A-{n}"), "feature", "draft", "v1.0.0", ""))
            .collect();
        let p = plan_of(&e, "");
        assert_eq!(
            (p.ahead[0].open.len(), p.ahead[0].total),
            (NAMED, NAMED + 3)
        );
    }
}
