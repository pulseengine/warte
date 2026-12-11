//! A Stateright model of the adversarial lanes (REQ-LANE-008), checked
//! exhaustively in a plain test. The lane lifecycle mirrors the store's SQL
//! guards (`Store::start`, `Store::sweep`, the report); the release hold calls
//! the real `warte::lanes::blocks`, and finding moves call the
//! real `warte::lanes::Action::next`. Five properties, each with a planted bug
//! the checker must catch, and a drift test that goes red when the code gains
//! a lane or finding status the model never reaches.
//!
//! Scope: three lanes (two on repository A, one on B, the last one queued or
//! skipped at the start), one high finding on A past its shadow lanes, a clock
//! of [`T`] ticks, a lane cap of [`MAX`] ticks, and a store that may fail once
//! and recover. Who may move a finding (the routes) is tested elsewhere.
//!
//! Fairness: property 5 holds only because warte's pass runs the sweep on
//! every tick (`Tick` sweeps). It does not claim a lane ends without that
//! pass: a runner that dies never reports, and only the sweep ends its lane.

use stateright::{Checker, Model, Property};
use std::collections::{BTreeSet, VecDeque};
use warte::lanes::{Action as Move, FindingStatus, Status};

const T: u8 = 4;
const MAX: u8 = 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Bug {
    None,
    StartIgnoresRunning,
    StartAfterEnd,
    FixedWithoutEvidence,
    StoreErrorOpens,
    SweepSkipsRunning,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Store {
    Ok,
    Failed,
    Recovered,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Lift {
    Owner,
    FixEvidence,
    Unproven,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct S {
    clock: u8,
    lanes: [(Status, u8, bool, bool); 3], // status, started_at, runner died, ever ended
    finding: FindingStatus,
    was_accepted: bool,
    lift: Option<Lift>,
    store: Store,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum A {
    Tick,
    Start(usize),
    Report(usize, Status),
    RunnerDies(usize),
    Withdraw(usize),
    Finding(Move, bool), // the move, and whether fixed carries red→green evidence
    StoreFails,
    StoreRecovers,
}

struct Lanes(Bug);

fn ended(s: Status) -> bool {
    s.ended() || matches!(s, Status::Skipped | Status::Withdrawn)
}

impl Lanes {
    /// `Store::release_blocked` for repository A: a store error holds;
    /// otherwise the real `warte::lanes::blocks` decides for the high finding
    /// past the shadow lanes.
    fn release_blocked(&self, s: &S) -> bool {
        if s.store == Store::Failed {
            return self.0 != Bug::StoreErrorOpens;
        }
        warte::lanes::blocks(s.finding, "high", false)
    }
}

impl Model for Lanes {
    type State = S;
    type Action = A;

    fn init_states(&self) -> Vec<S> {
        [Status::Queued, Status::Skipped]
            .into_iter()
            .map(|third| S {
                clock: 0,
                lanes: [
                    (Status::Queued, 0, false, false),
                    (Status::Queued, 0, false, false),
                    (third, 0, false, third == Status::Skipped),
                ],
                finding: FindingStatus::Open,
                was_accepted: false,
                lift: None,
                store: Store::Ok,
            })
            .collect()
    }

    fn actions(&self, s: &S, out: &mut Vec<A>) {
        if s.clock < T {
            out.push(A::Tick);
        }
        for (i, (st, _, died, _)) in s.lanes.iter().enumerate() {
            match st {
                Status::Queued => {
                    out.push(A::Start(i));
                    out.push(A::Withdraw(i));
                }
                Status::Running if !died => {
                    out.push(A::Report(i, Status::Done));
                    out.push(A::Report(i, Status::ReadOnly));
                    out.push(A::RunnerDies(i));
                }
                st if self.0 == Bug::StartAfterEnd && st.ended() => out.push(A::Start(i)),
                _ => {}
            }
        }
        for m in [Move::Accept, Move::Reject, Move::Close] {
            out.push(A::Finding(m, false));
        }
        out.push(A::Finding(Move::Fixed, true));
        out.push(A::Finding(Move::Fixed, false));
        match s.store {
            Store::Ok => out.push(A::StoreFails),
            Store::Failed => out.push(A::StoreRecovers),
            Store::Recovered => {}
        }
    }

    fn next_state(&self, s: &S, a: A) -> Option<S> {
        let mut n = s.clone();
        match a {
            A::Tick => {
                n.clock += 1;
                // the pass's sweep: running past the cap becomes capped
                for l in n.lanes.iter_mut() {
                    if l.0 == Status::Running
                        && n.clock - l.1 > MAX
                        && self.0 != Bug::SweepSkipsRunning
                    {
                        *l = (Status::Capped, l.1, l.2, true);
                    }
                }
            }
            A::Start(i) => {
                // `Store::start`: only a queued lane, and only when none runs;
                // a lane must be able to end before the clock does
                let running = n.lanes.iter().any(|l| l.0 == Status::Running);
                let from_ok = n.lanes[i].0 == Status::Queued || self.0 == Bug::StartAfterEnd;
                if (running && self.0 != Bug::StartIgnoresRunning)
                    || !from_ok
                    || n.clock + MAX + 1 > T
                {
                    return None;
                }
                n.lanes[i] = (Status::Running, n.clock, false, n.lanes[i].3);
            }
            A::Report(i, to) => n.lanes[i] = (to, n.lanes[i].1, false, true),
            A::RunnerDies(i) => n.lanes[i].2 = true,
            A::Withdraw(i) => n.lanes[i] = (Status::Withdrawn, 0, false, true),
            A::Finding(m, evidence) => {
                if s.store == Store::Failed {
                    return None; // a move needs the store
                }
                // `Store::transition`: fixed needs its evidence
                if m == Move::Fixed && !evidence && self.0 != Bug::FixedWithoutEvidence {
                    return None;
                }
                n.finding = m.next(s.finding)?;
                if n.finding == FindingStatus::Accepted {
                    n.was_accepted = true;
                }
                if s.finding == FindingStatus::Accepted && n.lift.is_none() {
                    n.lift = Some(match (m, evidence) {
                        (Move::Fixed, true) => Lift::FixEvidence,
                        (Move::Fixed, false) => Lift::Unproven,
                        _ => Lift::Owner,
                    });
                }
            }
            A::StoreFails => n.store = Store::Failed,
            A::StoreRecovers => n.store = Store::Recovered,
        }
        Some(n)
    }

    fn properties(&self) -> Vec<Property<Self>> {
        vec![
            Property::always("1 at most one lane running", |_, s: &S| {
                s.lanes.iter().filter(|l| l.0 == Status::Running).count() <= 1
            }),
            Property::always("2 terminal states absorb", |_, s: &S| {
                s.lanes.iter().all(|l| !l.3 || ended(l.0))
            }),
            Property::always(
                "3 a hold lifts only on owner or fix evidence",
                |m: &Lanes, s: &S| {
                    !s.was_accepted
                        || m.release_blocked(s)
                        || s.store == Store::Failed
                        || matches!(s.lift, Some(Lift::Owner | Lift::FixEvidence))
                },
            ),
            Property::always("4 a store error answers hold", |m: &Lanes, s: &S| {
                s.store != Store::Failed || m.release_blocked(s)
            }),
            Property::eventually("5 every started lane ends (sweep fair)", |_, s: &S| {
                s.clock == T && s.lanes.iter().all(|l| l.0 != Status::Running)
            }),
        ]
    }
}

fn check(bug: Bug) -> impl Checker<Lanes> {
    Lanes(bug).checker().spawn_bfs().join()
}

// rivet: verifies REQ-LANE-008
#[test]
fn the_lanes_model_holds_all_five_properties() {
    let c = check(Bug::None);
    c.assert_properties();
    let n = c.unique_state_count();
    eprintln!("lanes model: {n} states");
    assert_eq!(
        n, 136_032,
        "the state space changed size: check the model still covers the protocol"
    );
}

// rivet: verifies REQ-LANE-008
#[test]
fn each_planted_bug_is_caught_by_its_own_property() {
    for (bug, property) in [
        (Bug::StartIgnoresRunning, "1 at most one lane running"),
        (Bug::StartAfterEnd, "2 terminal states absorb"),
        (
            Bug::FixedWithoutEvidence,
            "3 a hold lifts only on owner or fix evidence",
        ),
        (Bug::StoreErrorOpens, "4 a store error answers hold"),
        (
            Bug::SweepSkipsRunning,
            "5 every started lane ends (sweep fair)",
        ),
    ] {
        let c = check(bug);
        assert!(
            c.discovery(property).is_some(),
            "{bug:?} was not caught by \"{property}\""
        );
    }
}

// rivet: verifies REQ-LANE-008
#[test]
fn the_model_reaches_every_lane_and_finding_status_the_code_has() {
    // Every variant the code has. These matches are exhaustive: a new status
    // in the code stops this test from compiling until the model knows it.
    let lane_variant = |s: Status| match s {
        Status::Queued
        | Status::Running
        | Status::Done
        | Status::Capped
        | Status::ReadOnly
        | Status::Skipped
        | Status::Withdrawn => s.as_str(),
    };
    let finding_variant = |s: FindingStatus| match s {
        FindingStatus::Open
        | FindingStatus::Accepted
        | FindingStatus::Rejected
        | FindingStatus::Fixed
        | FindingStatus::Closed => s.as_str(),
    };
    let code_lanes: BTreeSet<&str> = [
        Status::Queued,
        Status::Running,
        Status::Done,
        Status::Capped,
        Status::ReadOnly,
        Status::Skipped,
        Status::Withdrawn,
    ]
    .into_iter()
    .map(lane_variant)
    .collect();
    let code_findings: BTreeSet<&str> = [
        FindingStatus::Open,
        FindingStatus::Accepted,
        FindingStatus::Rejected,
        FindingStatus::Fixed,
        FindingStatus::Closed,
    ]
    .into_iter()
    .map(finding_variant)
    .collect();
    for s in &code_lanes {
        assert_eq!(Status::parse(s).map(Status::as_str), Some(*s));
    }
    for s in &code_findings {
        assert_eq!(FindingStatus::parse(s).map(FindingStatus::as_str), Some(*s));
    }
    // what the model reaches, both ways
    let m = Lanes(Bug::None);
    let (mut lanes, mut findings) = (BTreeSet::new(), BTreeSet::new());
    let mut seen = std::collections::HashSet::new();
    let mut todo: VecDeque<S> = m.init_states().into();
    while let Some(s) = todo.pop_front() {
        if !seen.insert(s.clone()) {
            continue;
        }
        lanes.extend(s.lanes.iter().map(|l| l.0.as_str()));
        findings.insert(s.finding.as_str());
        let mut acts = vec![];
        m.actions(&s, &mut acts);
        todo.extend(acts.into_iter().filter_map(|a| m.next_state(&s, a)));
    }
    assert_eq!(lanes, code_lanes, "lane statuses: model vs code");
    assert_eq!(findings, code_findings, "finding statuses: model vs code");
}
