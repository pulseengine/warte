//! A Stateright model of owner-action states (REQ-OWNERACT-011). Every step
//! runs the real `fold` and `resolve::evaluate` against a table GitHub: two
//! agents, two tag conditions that each answer true, false or nothing, an
//! item waiting on another item, two pushes for one branch, the owner's Done,
//! its agent withdrawing that item instead (a withdrawn item never counts as done),
//! and a read share of 2 per agent and pass (a push spends one on its branch). Planted bugs sit at the model's
//! edge (wrappers around the real code), since a test cannot mutate it.

use serde_json::{json, Value};
use stateright::{Checker, Model, Property};
use std::collections::BTreeMap;
use warte::owneractions::{fold, resolve, Action, OwnerAction};

const NOW: i64 = 1_796_385_600; // 2026-12-03T12:00:00Z
const TAGS: [&str; 2] = ["tag:example-org/tool:v1", "tag:example-org/tool:v2"];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Bug {
    None,
    BlockedAsReady,
    StaleAsReady,
    DoneIgnored,
    OneShareForAll,
    WithdrawnAsDone,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct S {
    github: [Option<bool>; 2],
    cached: BTreeMap<String, Option<bool>>,
    states: BTreeMap<String, String>,
    x2_done: bool,
    x2_withdrawn: bool,
    just_read: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum A {
    GitHub(usize, Option<bool>),
    Pass,
    OwnerDone,
    Withdraw,
}

struct Gh([Option<bool>; 2]);

#[async_trait::async_trait]
impl resolve::GithubRead for Gh {
    async fn get(&mut self, _: resolve::Perm, path: &str) -> Option<(u16, Value)> {
        let n = ["/v1", "/v2"].iter().position(|t| path.ends_with(t))?;
        self.0[n].map(|holds| {
            if holds {
                (200, json!({"ref": format!("refs/tags/v{}", n + 1)}))
            } else {
                (404, json!({}))
            }
        })
    }
}

fn item(id: &str, at: u8, action: Action, after: &[&str], expect: Option<&str>) -> Value {
    let a = OwnerAction {
        schema_version: 3,
        action,
        repo: "example-org/tool".into(),
        machine: "build-host".into(),
        command: format!("run {id}"),
        url: None,
        why: "model".into(),
        done_when: match expect {
            Some(_) => format!("branch-at:example-org/tool:main:{}", "b".repeat(40)),
            None => "manual".into(),
        },
        posted_by: None,
        unblocks: Some("the release".into()),
        reversible: None,
        waits_on: vec![],
        after: after.iter().map(|s| s.to_string()).collect(),
        expect_sha: expect.map(|s| s.repeat(40)),
    };
    json!({"id": id, "received_at": format!("2026-12-03T09:0{at}:00Z"), "item": a})
}

struct Owner(Bug);

impl Owner {
    fn run(&self, s: &mut S, fresh: bool) {
        let a = |r: &str| {
            if self.0 == Bug::OneShareForAll {
                "row-a1"
            } else {
                r
            }
            .to_string()
        };
        let rows = vec![
            (a("row-a1"), item("x1", 1, Action::Merge, &TAGS, None)),
            (a("row-a2"), item("x2", 2, Action::Merge, &TAGS[1..], None)),
            (
                a("row-a1"),
                item("y1", 3, Action::Merge, &["item:x2"], None),
            ),
            (a("row-a1"), item("p_old", 4, Action::Push, &[], Some("a"))),
            (a("row-a2"), item("p_new", 5, Action::Push, &[], Some("c"))),
        ];
        let dones = if s.x2_done && self.0 != Bug::DoneIgnored {
            vec![(
                a("row-a2"),
                json!({"schema_version": 1, "id": "x2", "resolved_by": "owner", "at": "2026-12-03T10:00:00Z"}),
            )]
        } else if s.x2_withdrawn {
            // the planted bug stores the withdrawal as an ordinary Done
            let by = if self.0 == Bug::WithdrawnAsDone {
                "owner"
            } else {
                "withdrawn"
            };
            vec![(
                a("row-a2"),
                json!({"schema_version": 1, "id": "x2", "resolved_by": by, "at": "2026-12-03T10:00:00Z", "reason": "plan changed"}),
            )]
        } else {
            vec![]
        };
        let f = fold(&rows, &dones, None, NOW);
        // fail closed: a model whose items are refused checks nothing
        assert!(f.refused.is_empty(), "fold refused {:?}", f.refused);
        let mut gh = Gh(s.github);
        let mut p = resolve::Pass::new(
            &mut gh,
            "example-org",
            NOW,
            resolve::Budget::new(120),
            s.cached.clone(),
        )
        .with_agents(resolve::AgentBudgets::new(2));
        let out =
            futures::executor::block_on(resolve::evaluate(&mut p, &f.open, &f.resolved, |_| fresh));
        s.cached.extend(p.checked);
        s.states = out
            .states
            .into_iter()
            .map(|(id, (st, _))| {
                let st = match (self.0, st.as_str()) {
                    (Bug::BlockedAsReady, "blocked") | (Bug::StaleAsReady, "stale") => {
                        "ready".into()
                    }
                    _ => st,
                };
                (id, st)
            })
            .collect();
        s.just_read = fresh;
    }
}

impl Model for Owner {
    type State = S;
    type Action = A;

    fn init_states(&self) -> Vec<S> {
        let mut s = S {
            github: [None; 2],
            cached: BTreeMap::new(),
            states: BTreeMap::new(),
            x2_done: false,
            x2_withdrawn: false,
            just_read: false,
        };
        self.run(&mut s, false);
        vec![s]
    }

    fn actions(&self, s: &S, out: &mut Vec<A>) {
        for (i, now) in s.github.iter().enumerate() {
            for v in [Some(true), Some(false), None] {
                if *now != v {
                    out.push(A::GitHub(i, v));
                }
            }
        }
        out.push(A::Pass);
        if !s.x2_done && !s.x2_withdrawn {
            out.push(A::OwnerDone);
            out.push(A::Withdraw);
        }
    }

    fn next_state(&self, s: &S, a: A) -> Option<S> {
        let mut n = s.clone();
        match a {
            A::GitHub(i, v) => {
                n.github[i] = v;
                n.just_read = false;
            }
            A::Pass => self.run(&mut n, true),
            // the owner's Done recomputes the states without reading GitHub
            A::OwnerDone => {
                n.x2_done = true;
                self.run(&mut n, false);
            }
            // its agent withdraws x2 (REQ-OWNERACT-019), also without reading GitHub
            A::Withdraw => {
                n.x2_withdrawn = true;
                self.run(&mut n, false);
            }
        }
        Some(n)
    }

    fn properties(&self) -> Vec<Property<Self>> {
        vec![
            Property::always("ready only when every condition last held", |_, s: &S| {
                let held = |c: &str| s.cached.get(c) == Some(&Some(true));
                let ready = |id: &str| s.states.get(id).map(String::as_str) == Some("ready");
                (!ready("x1") || TAGS.iter().all(|c| held(c)))
                    && (!ready("x2") || held(TAGS[1]))
                    && (!ready("y1") || s.x2_done)
            }),
            Property::always("a stale push is never ready", |_, s: &S| {
                s.states.get("p_old").map(String::as_str) != Some("ready")
            }),
            Property::always("done absorbs", |_, s: &S| {
                !(s.x2_done || s.x2_withdrawn) || !s.states.contains_key("x2")
            }),
            Property::always("an agent with share left gets its read", |_, s: &S| {
                // a1 spends its two reads on its push and v1, so v2 is refused for a1; a2
                // still reads v2 for its own item
                !s.just_read
                    || s.x2_done
                    || s.x2_withdrawn
                    || s.github[1].is_none()
                    || s.cached.get(TAGS[1]) == Some(&s.github[1])
            }),
        ]
    }
}

// rivet: verifies REQ-OWNERACT-010
// rivet: verifies REQ-OWNERACT-019
// rivet: verifies REQ-OWNERACT-011
#[test]
fn the_owner_action_model_holds_its_four_properties() {
    let c = Owner(Bug::None).checker().spawn_bfs().join();
    c.assert_properties();
    let n = c.unique_state_count();
    eprintln!("owner-action model: {n} states");
    assert_eq!(
        n, 405,
        "the state space changed size: check the model still covers the protocol"
    );
}

// rivet: verifies REQ-OWNERACT-019
// rivet: verifies REQ-OWNERACT-011
#[test]
fn each_planted_owner_action_bug_is_caught() {
    for (bug, property) in [
        (
            Bug::BlockedAsReady,
            "ready only when every condition last held",
        ),
        (Bug::StaleAsReady, "a stale push is never ready"),
        (Bug::DoneIgnored, "done absorbs"),
        (
            Bug::OneShareForAll,
            "an agent with share left gets its read",
        ),
        (
            Bug::WithdrawnAsDone,
            "ready only when every condition last held",
        ),
    ] {
        let c = Owner(bug).checker().spawn_bfs().join();
        assert!(
            c.discovery(property).is_some(),
            "{bug:?} was not caught by \"{property}\""
        );
    }
}
