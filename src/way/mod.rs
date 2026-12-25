//! How far a step towards the goal has got, from recorded results alone
//! (REQ-WAY-002). Nothing here reads a file, a clock or the network.

pub mod fetch;
pub mod plan;
pub mod read;
pub mod releases;
pub mod report;
pub mod routes;
pub mod view;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

/// Where something ran, from the least to the most real.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Place {
    Computer,
    Emulator,
    /// A real board that is not the drone's own.
    Practice,
    /// The drone's own board.
    Board,
}

impl Place {
    /// The place a run's `environment` names; `None` for any other word, which
    /// the page then shows as it is, without a colour. A board counts only with
    /// its name, since only one of them flies.
    pub fn parse(s: &str) -> Option<Place> {
        match s.split_once(':') {
            None if s == "computer" => Some(Place::Computer),
            None if s == "emulator" => Some(Place::Emulator),
            Some((kind, name)) if !name.trim().is_empty() => match kind {
                "practice board" => Some(Place::Practice),
                "drone board" => Some(Place::Board),
                _ => None,
            },
            _ => None,
        }
    }
}

/// rivet's result states.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Outcome {
    Pass,
    Fail,
    Error,
    Skip,
    Blocked,
}

impl Outcome {
    /// A skipped or blocked case exercised nothing.
    fn ran(self) -> bool {
        !matches!(self, Outcome::Skip | Outcome::Blocked)
    }
    fn bad(self) -> bool {
        matches!(self, Outcome::Fail | Outcome::Error)
    }
}

/// One recorded result of the step's requirement or of a test that verifies it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Record {
    /// The artifact the result is recorded for.
    pub artifact: String,
    pub run: String,
    pub at: DateTime<Utc>,
    #[serde(default)]
    pub environment: String,
    #[serde(default)]
    pub commit: String,
    pub status: Outcome,
    /// Why warte does not trust it with a colour although it names its place
    /// and commit, e.g. a file that is not checked; empty when nothing is.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub doubt: String,
}

impl Record {
    /// The place whose colour this result may lend: only when it says where it
    /// ran, in which commit and in which run, and nothing speaks against it.
    /// The date is always there.
    pub fn proven_place(&self) -> Option<Place> {
        let c = self.commit.trim();
        let commit = (7..=64).contains(&c.len()) && c.bytes().all(|b| b.is_ascii_hexdigit());
        let named = !self.run.trim().is_empty() && !self.artifact.trim().is_empty();
        Place::parse(&self.environment).filter(|_| commit && named && self.doubt.is_empty())
    }
}

/// The doubt of a result whose project says itself that it is no evidence. It
/// lends nothing, but it does not hold back a step others have proven.
pub const NOT_YET: &str = "the project says that it does not count yet";

/// What the page says about a step.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Stage {
    Never,
    Begun,
    Failing,
}

/// A step's state with the record it rests on.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct State<'a> {
    pub stage: Stage,
    /// The furthest place a part of it ran in, from a result that also names
    /// its version ([`Record::proven_place`]); `None` when there is none.
    pub place: Option<Place>,
    /// The record the colour comes from.
    pub coloured_by: Option<&'a Record>,
    /// The record that decides: the newest failing one, else the newest one
    /// from the furthest place.
    pub rests_on: Option<&'a Record>,
    /// Every result that ran is a proven pass.
    pub all_green: bool,
}

/// The state of a step. A failure outweighs every pass until the same test
/// passes later, proven, in a place at least as real: a pass on the computer does
/// not repair a failure on the drone's board, and a skipped run repairs nothing.
/// Whether a step counts as passed as a whole is not judged (REQ-WAY-007).
pub fn state(records: &[Record]) -> State<'_> {
    let ran: Vec<&Record> = records.iter().filter(|r| r.status.ran()).collect();
    let newest = |r: &&Record| (r.at, r.status.bad());
    // where an unknown place stands is not known: only the drone's board repairs it
    let as_real = |p: &Record, f: &Record| match Place::parse(&f.environment) {
        Some(at) => p.proven_place() >= Some(at),
        None => p.proven_place() == Some(Place::Board),
    };
    let repaired = |f: &Record| {
        ran.iter().any(|p| {
            p.status == Outcome::Pass && p.artifact == f.artifact && p.at > f.at && as_real(p, f)
        })
    };
    let failing = ran.iter().copied();
    let failing = failing.filter(|r| r.status.bad() && !repaired(r));
    let failing = failing.max_by_key(newest);
    // a repaired failure colours nothing: its place is the one of the pass
    let counts = |r: &&Record| failing.is_some() || !r.status.bad();
    let furthest = ran
        .iter()
        .copied()
        .filter(counts)
        .max_by_key(|r| (r.proven_place(), Place::parse(&r.environment), r.at));
    let Some(furthest) = furthest else {
        return State {
            stage: Stage::Never,
            place: None,
            coloured_by: None,
            rests_on: None,
            all_green: false,
        };
    };
    State {
        stage: match failing {
            Some(_) => Stage::Failing,
            None => Stage::Begun,
        },
        place: furthest.proven_place(),
        coloured_by: furthest.proven_place().map(|_| furthest),
        rests_on: Some(failing.unwrap_or(furthest)),
        all_green: ran
            .iter()
            .all(|r| r.status == Outcome::Pass && r.proven_place().is_some()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rec(artifact: &str, day: u32, environment: &str, status: Outcome) -> Record {
        Record {
            artifact: artifact.into(),
            run: format!("run-{day}"),
            at: format!("2026-12-{day:02}T12:00:00Z").parse().unwrap(),
            environment: environment.into(),
            commit: "abc1234".into(),
            status,
            doubt: String::new(),
        }
    }

    // rivet: verifies REQ-WAY-002
    #[test]
    fn without_a_run_a_step_has_never_run() {
        let skipped = [
            rec("T-1", 1, "drone board: X1", Outcome::Skip),
            rec("T-1", 2, "drone board: X1", Outcome::Blocked),
        ];
        for records in [&[][..], &skipped[..]] {
            let s = state(records);
            assert_eq!((s.stage, s.place), (Stage::Never, None));
            assert!(s.rests_on.is_none());
        }
    }

    // rivet: verifies REQ-WAY-002
    #[test]
    fn a_pass_is_measured_and_no_step_is_judged_as_a_whole() {
        let r = [rec("T-1", 1, "emulator", Outcome::Pass)];
        assert_eq!(state(&r).stage, Stage::Begun);
        assert!(state(&r).all_green);
        assert_eq!(state(&r).place, Some(Place::Emulator));
    }

    // rivet: verifies REQ-WAY-002
    #[test]
    fn a_doubted_result_lends_no_colour_and_passes_nothing() {
        let mut r = [rec("T-1", 1, "drone board: X1", Outcome::Pass)];
        r[0].doubt = "its file is private or missing, not checked".into();
        let s = state(&r);
        assert_eq!((s.stage, s.place), (Stage::Begun, None));
        // a failure stays one
        r[0].status = Outcome::Fail;
        assert_eq!(state(&r).stage, Stage::Failing);
    }

    // rivet: verifies REQ-WAY-002
    #[test]
    fn a_failing_latest_result_outweighs_every_pass_and_verified() {
        let r = [
            rec("T-1", 3, "computer", Outcome::Pass),
            rec("T-2", 1, "drone board: X1", Outcome::Pass),
            rec("T-2", 2, "drone board: X1", Outcome::Fail),
        ];
        let s = state(&r);
        assert_eq!((s.stage, s.place), (Stage::Failing, Some(Place::Board)));
        assert_eq!(s.rests_on.unwrap().run, "run-2");
        // repaired: the newer pass of the same test counts
        let mut fixed = r.to_vec();
        fixed.push(rec("T-2", 4, "drone board: X1", Outcome::Pass));
        assert_eq!(state(&fixed).stage, Stage::Begun);
        // at the same moment the failure counts, in either order
        let mut same = vec![
            rec("T-1", 5, "drone board: X1", Outcome::Pass),
            rec("T-1", 5, "drone board: X1", Outcome::Error),
        ];
        assert_eq!(state(&same).stage, Stage::Failing);
        same.reverse();
        assert_eq!(state(&same).stage, Stage::Failing);
    }

    // rivet: verifies REQ-WAY-002
    #[test]
    fn a_failure_goes_only_with_a_later_proven_pass_as_real_as_it() {
        let fail = rec("T-1", 1, "drone board: X1", Outcome::Fail);
        let other = rec("T-2", 1, "drone board: X1", Outcome::Pass);
        let with = |r: Record| state(&[fail.clone(), other.clone(), r]).stage;
        // a pass on the computer, a skipped run, another test, an older pass
        assert_eq!(
            with(rec("T-1", 2, "computer", Outcome::Pass)),
            Stage::Failing
        );
        assert_eq!(
            with(rec("T-1", 2, "drone board: X1", Outcome::Skip)),
            Stage::Failing
        );
        assert_eq!(
            with(rec("T-3", 2, "drone board: X1", Outcome::Pass)),
            Stage::Failing
        );
        // a pass that names no version, or that is in doubt
        let mut p = rec("T-1", 2, "drone board: X1", Outcome::Pass);
        p.doubt = "the CI run it names does not confirm it".into();
        assert_eq!(with(p.clone()), Stage::Failing);
        (p.doubt, p.commit) = (String::new(), String::new());
        assert_eq!(with(p.clone()), Stage::Failing);
        p.commit = "abc1234".into();
        assert_eq!(with(p), Stage::Begun);
        // a failure at a place of an unknown name: the computer is not enough
        let odd = rec("T-1", 1, "bench-7", Outcome::Fail);
        let after = |place: &str| rec("T-1", 2, place, Outcome::Pass);
        for (place, stage) in [
            ("computer", Stage::Failing),
            ("emulator", Stage::Failing),
            ("practice board: P1", Stage::Failing),
            ("board", Stage::Failing),
            ("drone board: X1", Stage::Begun),
        ] {
            assert_eq!(state(&[odd.clone(), after(place)]).stage, stage);
        }
        // repaired on the board after a failure on the computer: that place counts
        let r = [
            rec("T-1", 1, "computer", Outcome::Fail),
            rec("T-1", 2, "drone board: X1", Outcome::Pass),
        ];
        let s = state(&r);
        assert_eq!((s.stage, s.place), (Stage::Begun, Some(Place::Board)));
        assert_eq!(s.rests_on.unwrap().status, Outcome::Pass);
    }

    // rivet: verifies REQ-WAY-002
    #[test]
    fn only_the_drones_own_board_is_the_real_board_and_a_board_without_a_name_has_no_colour() {
        let place = |p: &str| state(&[rec("T-1", 1, p, Outcome::Pass)]).place;
        assert_eq!(place("drone board: X1"), Some(Place::Board));
        assert_eq!(place("practice board: P1"), Some(Place::Practice));
        for none in [
            "board",
            "drone board",
            "practice board:",
            "drone board: ",
            "my board: X1",
        ] {
            assert_eq!(place(none), None, "{none}");
        }
        assert!(Place::Emulator < Place::Practice && Place::Practice < Place::Board);
        // a pass on the practice board repairs no failure on the drone's own
        let fail = rec("T-1", 1, "drone board: X1", Outcome::Fail);
        let pass = |p: &str| rec("T-1", 2, p, Outcome::Pass);
        let after = |p: &str| state(&[fail.clone(), pass(p)]).stage;
        assert_eq!(after("practice board: P1"), Stage::Failing);
        assert_eq!(after("drone board: X1"), Stage::Begun);
    }

    // rivet: verifies REQ-WAY-002
    #[test]
    fn one_result_that_is_no_proven_pass_and_not_all_are_green() {
        let good = rec("T-1", 1, "computer", Outcome::Pass);
        let green = |r: Record| state(&[good.clone(), r]).all_green;
        let mut p = rec("T-2", 9, "drone board: X1", Outcome::Pass);
        assert!(green(p.clone()));
        // a skipped run says nothing, a repaired failure stays in the picture
        assert!(green(rec("T-2", 9, "computer", Outcome::Skip)));
        assert!(
            !state(&[
                rec("T-1", 1, "computer", Outcome::Fail),
                rec("T-1", 2, "computer", Outcome::Pass)
            ])
            .all_green
        );
        p.environment = "bench-7".into();
        assert!(!green(p.clone()));
        p.environment = "drone board: X1".into();
        p.doubt = NOT_YET.into();
        assert!(!green(p.clone()));
        (p.doubt, p.commit) = (String::new(), String::new());
        assert!(!green(p));
    }

    // rivet: verifies REQ-WAY-002
    #[test]
    fn the_colour_is_the_furthest_place_and_an_unknown_word_has_none() {
        let r = [
            rec("T-1", 1, "drone board: X1", Outcome::Pass),
            rec("T-2", 9, "computer", Outcome::Pass),
            rec("T-3", 10, "bench-7", Outcome::Pass),
        ];
        let s = state(&r);
        assert_eq!(s.place, Some(Place::Board));
        assert_eq!(s.rests_on.unwrap().run, "run-1");
        let s = state(&r[2..]);
        assert_eq!((s.stage, s.place), (Stage::Begun, None));
        assert_eq!(s.rests_on.unwrap().environment, "bench-7");
    }
}
