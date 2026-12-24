//! Which branch a run was on, when its ledger record does not say
//! (REQ-ROUTE-008), whether that gap is wide enough to report
//! (REQ-ROUTE-009), one notice for one cause (REQ-ROUTE-010), and the daily
//! planted red run (REQ-ROUTE-011). Pure: the pass makes the requests.

use super::{Entry, State};
use crate::hub::model::JobRecord;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

/// Runs looked up per pass at most.
pub const MAX_READS: usize = 80;
/// A pass stops looking up after this many reads without an answer.
pub const MAX_REFUSED: usize = 3;
/// A run unplaced this long counts for the gap notice.
pub const SETTLE_S: i64 = 3600;
/// The gap notice names this many workflows, newest run first.
pub const NAMED: usize = 10;
/// The gap is reported from this share of the workflows with a failed run.
pub const SHARE_PCT: usize = 10;
/// Red mains this close together with the same error are one cause.
pub const SAME_CAUSE_S: i64 = 900;
/// The planted run's repository name; never a real one.
pub const TEST_REPO: &str = "warte-self-test";
/// No passed check for this long is itself reported: a day and two hours.
pub const CHECK_STALE_S: i64 = 26 * 3600;

/// The branches looked up so far, by run. An empty name is a run GitHub no
/// longer has: on no branch, and not asked again.
pub type Branches = BTreeMap<u64, String>;

/// Put the looked-up branches on the records that came without one.
pub fn fill(recs: &mut [JobRecord], branches: &Branches) {
    if branches.is_empty() {
        return;
    }
    for r in recs.iter_mut().filter(|r| r.br.is_none()) {
        r.br = branches.get(&r.run).cloned();
    }
}

#[derive(Default)]
struct Seen {
    att: u32,
    failed: bool,
    passed: bool,
    other: bool,
    schedule: bool,
    /// On the default branch; `None` when the record does not say.
    main: Option<bool>,
}

/// A workflow whose verdict waits for a run's branch.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Ask {
    pub repo: String,
    pub workflow: String,
    pub run: u64,
}

/// For each workflow with a failed run: the newest run whose branch is needed
/// before its verdict is known, and how many such workflows there are in all.
/// Runs older than the one that decides are never asked for.
pub fn undecided(
    recs: &[JobRecord],
    public: &BTreeSet<String>,
    defaults: &BTreeMap<String, String>,
) -> (Vec<Ask>, usize) {
    let mut runs: BTreeMap<(&str, &str), BTreeMap<u64, Seen>> = BTreeMap::new();
    for r in recs
        .iter()
        .filter(|r| public.contains(&r.repo) && !r.ev.starts_with("pull_request"))
    {
        let schedule = r.ev == "schedule";
        let pushed = r.ev == "push" || r.ev == "workflow_dispatch";
        let main = match &r.br {
            _ if schedule => Some(true),
            Some(b) => Some(defaults.get(&r.repo) == Some(b)),
            None if pushed => None,
            None => Some(false),
        };
        let s = runs
            .entry((&r.repo, &r.wf))
            .or_default()
            .entry(r.run)
            .or_default();
        if r.att < s.att {
            continue;
        }
        if r.att > s.att {
            *s = Seen {
                att: r.att,
                ..Default::default()
            };
        }
        s.schedule = schedule;
        s.main = main;
        match r.r.as_str() {
            "failure" | "timed_out" => s.failed = true,
            "success" => s.passed = true,
            "skipped" | "neutral" => {}
            _ => s.other = true,
        }
    }
    let (mut out, mut with_failed) = (vec![], 0);
    for ((repo, workflow), by_run) in &runs {
        // the oldest failure that may be on main: below it nothing matters
        let Some((&oldest, _)) = by_run
            .iter()
            .find(|(_, s)| s.failed && s.main != Some(false))
        else {
            continue;
        };
        with_failed += 1;
        for (&run, s) in by_run.range(oldest..).rev() {
            let green = !s.failed && !s.other && s.passed;
            if !s.failed && !green {
                continue; // cancelled or skipped: no verdict
            }
            match s.main {
                Some(false) => continue,
                // a scheduled failure does not decide the pushes before it
                Some(true) if s.schedule && s.failed => continue,
                Some(true) => break,
                None => {
                    out.push(Ask {
                        repo: repo.to_string(),
                        workflow: workflow.to_string(),
                        run,
                    });
                    break;
                }
            }
        }
    }
    // across repositories too the newest goes first: run ids rise with time
    out.sort_by_key(|a| std::cmp::Reverse(a.run));
    (out, with_failed)
}

/// The pushed runs of release workflows since `since` whose record names no
/// branch, for each workflow with a failed one: which tag failed, and whether
/// a later run repaired it, is known only once they are looked up
/// (REQ-ROUTE-012).
pub fn releases(recs: &[JobRecord], public: &BTreeSet<String>, since: i64) -> Vec<Ask> {
    let of = |r: &JobRecord| Ask {
        repo: r.repo.clone(),
        workflow: r.wf.clone(),
        run: r.run,
    };
    let named: Vec<&JobRecord> = recs
        .iter()
        .filter(|r| r.br.is_none() && r.ev == "push" && r.c >= since)
        .filter(|r| public.contains(&r.repo) && r.wf.to_ascii_lowercase().contains("release"))
        .collect();
    // also one looked up earlier: a later run may have repaired it
    let failed: BTreeSet<(&str, &str)> = recs
        .iter()
        .filter(|r| r.ev == "push" && r.c >= since)
        .filter(|r| matches!(r.r.as_str(), "failure" | "timed_out" | "startup_failure"))
        .map(|r| (r.repo.as_str(), r.wf.as_str()))
        .collect();
    let asks: BTreeSet<Ask> = named
        .iter()
        .filter(|r| failed.contains(&(r.repo.as_str(), r.wf.as_str())))
        .map(|r| of(r))
        .collect();
    asks.into_iter().collect()
}

/// Public repositories with a failed push or manual run whose default branch
/// is unknown: a red main there cannot be told from any other branch.
pub fn no_default(
    recs: &[JobRecord],
    public: &BTreeSet<String>,
    defaults: &BTreeMap<String, String>,
) -> BTreeSet<String> {
    recs.iter()
        .filter(|r| public.contains(&r.repo) && !defaults.contains_key(&r.repo))
        .filter(|r| r.ev == "push" || r.ev == "workflow_dispatch")
        .filter(|r| matches!(r.r.as_str(), "failure" | "timed_out"))
        .map(|r| r.repo.clone())
        .collect()
}

/// The first [`NAMED`] of these repositories, for a sentence.
fn named<'a>(repos: impl Iterator<Item = &'a String>) -> String {
    let all: Vec<&str> = repos.map(String::as_str).collect();
    let more = if all.len() > NAMED { ", ..." } else { "" };
    format!("{}{more}", all[..all.len().min(NAMED)].join(", "))
}

/// The briefing's line for repositories whose default branch is unknown.
pub fn no_default_line(repos: &BTreeSet<String>) -> Option<String> {
    (!repos.is_empty()).then(|| {
        format!(
            "default branch unknown, a red main there is not shown: {}",
            named(repos.iter())
        )
    })
}

/// The order a pass reads in: newest first, but a run GitHub gave no answer
/// for waits behind those not asked yet, the longest-waiting of them first,
/// so it never blocks a newer or an older one.
pub fn queue(asks: &[Ask], unanswered: &BTreeMap<u64, i64>) -> Vec<Ask> {
    let mut q = asks.to_vec();
    q.sort_by_key(|a| {
        (
            unanswered.get(&a.run).copied().unwrap_or(0),
            std::cmp::Reverse(a.run),
        )
    });
    q
}

/// The briefing's line for what stays undecided, or `None`.
pub fn gap_line(asks: &[Ask], of: usize) -> Option<String> {
    if asks.is_empty() {
        return None;
    }
    let names: Vec<String> = asks
        .iter()
        .take(NAMED)
        .map(|a| format!("{}: {}", a.repo, a.workflow))
        .collect();
    Some(format!(
        "the branch of failed runs is unknown in {} of {of} workflow(s), a red main among them is not shown: {}{}",
        asks.len(),
        names.join(", "),
        if asks.len() > NAMED { ", ..." } else { "" }
    ))
}

/// Workflows whose verdict stays unknown.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Gap {
    /// Workflow -> since when it has waited for a branch.
    #[serde(default)]
    pub since: BTreeMap<String, i64>,
    /// How many are past [`SETTLE_S`], of how many with a failed run; set
    /// only while the share is wide enough to report.
    #[serde(default)]
    pub open: Option<(usize, usize)>,
    /// What waits past [`SETTLE_S`], newest run first, at most [`NAMED`].
    #[serde(default)]
    pub names: Vec<String>,
    /// Runs without an answer so far -> when last asked.
    #[serde(default)]
    pub unanswered: BTreeMap<u64, i64>,
    /// Repository with a failed run but no known default branch -> since when.
    #[serde(default)]
    pub no_default: BTreeMap<String, i64>,
}

impl Gap {
    /// Take this pass's repositories without a known default branch.
    pub fn defaults(&mut self, repos: BTreeSet<String>, now: i64) {
        self.no_default.retain(|r, _| repos.contains(r));
        for r in repos {
            self.no_default.entry(r).or_insert(now);
        }
    }

    /// Take this pass's undecided workflows. True when the gap opened now.
    pub fn update(&mut self, asks: &[Ask], of: usize, now: i64) -> bool {
        let keys: BTreeSet<String> = asks
            .iter()
            .map(|a| format!("{}\u{1f}{}", a.repo, a.workflow))
            .collect();
        self.since.retain(|k, _| keys.contains(k));
        for k in keys {
            self.since.entry(k).or_insert(now);
        }
        let old = self
            .since
            .values()
            .filter(|t| now - **t >= SETTLE_S)
            .count();
        let mut names: Vec<String> = Vec::new();
        for a in asks {
            let k = format!("{}\u{1f}{}", a.repo, a.workflow);
            if self.since.get(&k).is_some_and(|t| now - *t >= SETTLE_S) {
                names.push(format!("{}: {}", a.repo, a.workflow));
            }
        }
        names.truncate(NAMED);
        self.names = names;
        // also those of releases, which are no `asks` (REQ-ROUTE-012)
        self.unanswered.retain(|_, t| now - *t < 7 * super::DAY_S);
        let was = self.open.is_some();
        self.open = (old > 0 && old * 100 >= of * SHARE_PCT).then_some((old, of));
        self.open.is_some() && !was
    }
}

/// What two failures of one cause have in common: the first error line
/// without its numbers.
pub fn cause(errors: &[String]) -> Option<String> {
    let mut out = String::new();
    for c in errors.first()?.chars() {
        if c.is_ascii_digit() {
            if !out.ends_with('#') {
                out.push('#');
            }
        } else {
            out.push(c.to_ascii_lowercase());
        }
    }
    Some(out).filter(|s| s.chars().filter(|c| c.is_alphabetic()).count() >= 8)
}

/// The other red mains, in other repositories, that went red within
/// [`SAME_CAUSE_S`] of `lead` with the same cause and still wait.
pub fn same_cause(s: &State, lead: &Entry) -> Vec<String> {
    if lead.cause.is_none() || lead.kind != "main" {
        return vec![];
    }
    s.entries
        .iter()
        .filter(|(_, e)| {
            e.kind == "main"
                && e.repo != lead.repo
                && e.cause == lead.cause
                && (e.since - lead.since).abs() <= SAME_CAUSE_S
                && (e.answered.is_none() || e.not_ours.is_some())
        })
        .map(|(k, _)| k.clone())
        .collect()
}

/// The daily planted run's last result.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Check {
    /// When warte started to watch; a check never passed counts from here.
    #[serde(default)]
    pub watched_since: i64,
    #[serde(default)]
    pub tried_at: Option<i64>,
    #[serde(default)]
    pub ok_at: Option<i64>,
    /// Why the last one failed.
    #[serde(default)]
    pub why: Option<String>,
    /// The last one had no run to test with, so it checked nothing.
    #[serde(default)]
    pub idle: bool,
}

impl Check {
    /// Due daily; an hour after one that failed or had nothing to test with.
    pub fn due(&self, now: i64) -> bool {
        let wait = if self.why.is_some() || self.idle {
            3600
        } else {
            super::DAY_S
        };
        self.tried_at.is_none_or(|t| now - t >= wait)
    }
    /// Why a red main might not be noticed now, or `None`. It also says so
    /// when the pass itself no longer runs, or had nothing to test with for
    /// as long.
    pub fn broken(&self, now: i64) -> Option<String> {
        if let Some(w) = &self.why {
            return Some(format!("the planted red main did not arrive: {w}"));
        }
        let last = self.ok_at.unwrap_or(self.watched_since);
        (last > 0 && now - last >= CHECK_STALE_S).then(|| {
            if self.idle {
                "the daily test has not passed for over a day: it found no passing push to a default branch to test with"
            } else {
                "the daily test has not run for over a day"
            }
            .to_string()
        })
    }
}

/// Real pushes to plant the test red from: every job finished and one passed,
/// exactly as the collector delivered them, so a field the collector leaves
/// out is missing here too: a branch that was looked up (`known`) is taken
/// off again. Runs known to be on the default branch come first, then those
/// without a known branch, each newest first; a run known to be on another
/// branch is left out. (repository, run, its records).
pub fn templates(
    recs: &[JobRecord],
    public: &BTreeSet<String>,
    defaults: &BTreeMap<String, String>,
    known: &Branches,
    since: i64,
) -> Vec<(String, u64, Vec<JobRecord>)> {
    let mut runs: BTreeMap<u64, Vec<&JobRecord>> = BTreeMap::new();
    for r in recs
        .iter()
        .filter(|r| r.ev == "push" && r.c >= since && public.contains(&r.repo))
    {
        runs.entry(r.run).or_default().push(r);
    }
    let (mut on_default, mut unknown) = (vec![], vec![]);
    for (run, v) in runs.into_iter().rev() {
        let Some(default) = defaults.get(&v[0].repo) else {
            continue;
        };
        if !v.iter().any(|r| r.r == "success") {
            continue;
        }
        match known.get(&run).or(v[0].br.as_ref()) {
            Some(b) if b == default => on_default.push((run, v)),
            Some(_) => {}
            None => unknown.push((run, v)),
        }
    }
    on_default
        .into_iter()
        .chain(unknown)
        .take(10)
        .map(|(run, v)| {
            let mut v: Vec<JobRecord> = v.into_iter().cloned().collect();
            if known.contains_key(&run) {
                v.iter_mut().for_each(|r| r.br = None);
            }
            (v[0].repo.clone(), run, v)
        })
        .collect()
}

/// The template as the test repository's, with its first job failed.
pub fn plant(template: &[JobRecord]) -> Vec<JobRecord> {
    let mut v: Vec<JobRecord> = template.to_vec();
    for r in v.iter_mut() {
        r.repo = TEST_REPO.into();
    }
    if let Some(r) = v.iter_mut().max_by_key(|r| r.att) {
        r.r = "failure".into();
    }
    v
}

/// What the coordinator's inbox holds besides its own repositories' runs:
/// escalated red runs, one item per cause, and warte's own two findings.
/// Every item is a `ci-red.v1` with the fields older clients print.
pub fn coordinator_inbox(
    s: &State,
    owners: &BTreeMap<String, String>,
    mine: &BTreeSet<String>,
    org: &str,
    rows: &[Value],
    now: i64,
) -> Vec<Value> {
    let mut open: Vec<&Entry> = s
        .entries
        .values()
        .filter(|e| e.escalated_at.is_some() && (e.answered.is_none() || e.not_ours.is_some()))
        .filter(|e| !owners.get(&e.repo).is_some_and(|a| mine.contains(a)))
        .collect();
    open.sort_by(|a, b| b.since.cmp(&a.since).then(a.repo.cmp(&b.repo)));
    let mut groups: Vec<Vec<&Entry>> = vec![];
    for e in open {
        match groups
            .iter_mut()
            .find(|g| e.group.is_some() && g[0].group == e.group)
        {
            Some(g) => g.push(e),
            None => groups.push(vec![e]),
        }
    }
    let mut out: Vec<Value> = groups
        .iter()
        .map(|g| {
            let lead = g
                .iter()
                .find(|e| e.group == Some(e.run))
                .copied()
                .unwrap_or(g[0]);
            let row = rows
                .iter()
                .find(|r| r["repo"] == lead.repo.as_str() && r["run_id"] == lead.run);
            json!({
                "kind": "ci-red.v1",
                "id": super::inbox_id(lead),
                "repo": lead.repo,
                "workflow": lead.workflow,
                "red_kind": lead.kind,
                "url": lead.url(org),
                "jobs": row.map(|r| r["jobs"].clone()).unwrap_or(json!([])),
                "errors": row.map(|r| r["errors"].clone()).unwrap_or(json!([])),
                "also": g.iter().filter(|e| e.run != lead.run)
                    .map(|e| also(e, org)).collect::<Vec<_>>(),
                "since": lead.since,
                "age_s": (now - lead.since).max(0),
                "escalated": true,
            })
        })
        .collect();
    let own = |id: &str, what: String, kind: &str, since: i64| {
        json!({
            "kind": "ci-red.v1", "id": id, "repo": "warte", "workflow": what,
            "red_kind": kind, "url": "", "jobs": [], "errors": [], "also": [],
            "since": since, "age_s": (now - since).max(0), "escalated": true,
        })
    };
    if let Some((n, of)) = s.gap.open {
        let since = s.gap.since.values().min().copied().unwrap_or(now);
        out.push(own(
            "ci-red-unplaced",
            format!(
                "cannot tell the branch of failed runs in {n} of {of} workflows; a red main may be missing: {}{}",
                s.gap.names.join(", "),
                if n > s.gap.names.len() { ", ..." } else { "" }
            ),
            "data gap",
            since,
        ));
    }
    if let Some(since) = s.gap.no_default.values().min() {
        out.push(own(
            "ci-red-no-default",
            format!(
                "default branch unknown; a red main may be missing: {}",
                named(s.gap.no_default.keys())
            ),
            "data gap",
            *since,
        ));
    }
    if let Some(why) = s.check.broken(now) {
        let since = s.check.ok_at.unwrap_or(s.check.watched_since);
        out.push(own("ci-red-self-test", why, "self-test", since));
    }
    out
}

/// One more repository of the same cause.
pub fn also(e: &Entry, org: &str) -> Value {
    json!({"repo": e.repo, "workflow": e.workflow, "run_id": e.run, "url": e.url(org)})
}

#[cfg(test)]
mod tests {
    use super::*;

    // rivet: verifies REQ-ROUTE-009
    #[test]
    fn a_repository_without_a_known_default_branch_is_named_not_dropped() {
        let (p, known) = world();
        let none = BTreeMap::new();
        let fail = [rec("CI", 1, "push", "failure", Some("main"))];
        // the rule alone stays silent: it cannot tell main from a branch
        assert!(crate::briefing::red_runs(&fail, &p, &none).0.is_empty());
        let repos = no_default(&fail, &p, &none);
        assert_eq!(repos, ["jig".to_string()].into());
        assert!(no_default_line(&repos).unwrap().ends_with(": jig"));
        let mut s = State::default();
        s.gap.defaults(repos.clone(), 50);
        s.gap.defaults(repos, 90);
        let inbox = |s: &State| {
            coordinator_inbox(s, &BTreeMap::new(), &BTreeSet::new(), "acme", &[], 100)
                .into_iter()
                .find(|v| v["id"] == "ci-red-no-default")
        };
        let item = inbox(&s).expect("named at once");
        assert_eq!(item["since"], 50);
        assert!(item["workflow"].as_str().unwrap().ends_with(": jig"));
        // a passed run, a known default or a repository not public: nothing
        let pass = [rec("CI", 1, "push", "success", Some("main"))];
        assert!(no_default(&pass, &p, &none).is_empty());
        assert!(no_default(&fail, &p, &known).is_empty());
        assert!(no_default(&fail, &BTreeSet::new(), &none).is_empty());
        assert_eq!(no_default_line(&BTreeSet::new()), None);
        s.gap.defaults(BTreeSet::new(), 100);
        assert!(inbox(&s).is_none());
    }

    fn rec(wf: &str, run: u64, ev: &str, result: &str, br: Option<&str>) -> JobRecord {
        JobRecord {
            d: "2026-12-18".into(),
            id: run * 10,
            run,
            att: 1,
            repo: "jig".into(),
            wf: wf.into(),
            job: "test".into(),
            pool: "p".into(),
            runner: "r".into(),
            ev: ev.into(),
            c: 1000 + run as i64,
            s: Some(1000 + run as i64),
            e: Some(1010 + run as i64),
            r: result.into(),
            sig: None,
            br: br.map(String::from),
        }
    }
    // rivet: verifies REQ-ROUTE-012
    #[test]
    fn a_failed_tag_run_is_looked_up_also_behind_a_newer_green_run_on_main() {
        let (p, d) = world();
        let recs = [
            rec("Release", 1, "push", "failure", None),
            rec("Release", 2, "push", "success", Some("main")),
            rec("Release", 3, "push", "success", None),
            rec("CI", 4, "push", "failure", None),
            rec("Release", 5, "schedule", "failure", None),
        ];
        // the verdict on main needs none of the release runs
        let main: Vec<u64> = undecided(&recs, &p, &d).0.iter().map(|a| a.run).collect();
        assert!(!main.contains(&1), "{main:?}");
        let runs = |recs: &[JobRecord], since| -> Vec<u64> {
            releases(recs, &p, since).iter().map(|a| a.run).collect()
        };
        // the failed one, and the one that may have repaired it
        assert_eq!(runs(&recs, 0), [1, 3]);
        assert_eq!(
            runs(&recs, 1002),
            Vec::<u64>::new(),
            "the failed one is old"
        );
        assert_eq!(runs(&recs[1..3], 0), Vec::<u64>::new(), "none failed");
        assert!(releases(&recs, &BTreeSet::new(), 0).is_empty());
        // the failed one is known, the one that may have repaired it is not
        let mut half = recs.to_vec();
        fill(&mut half, &[(1, "v1".to_string())].into());
        assert_eq!(runs(&half, 0), [3]);
        // once answered it is not asked again, also when GitHub has no such run
        let mut recs = recs.to_vec();
        fill(&mut recs, &[(1, String::new()), (3, "v1".into())].into());
        assert_eq!(runs(&recs, 0), Vec::<u64>::new());
    }

    fn world() -> (BTreeSet<String>, BTreeMap<String, String>) {
        (
            ["jig".to_string()].into(),
            [("jig".to_string(), "main".to_string())].into(),
        )
    }
    fn red(recs: &[JobRecord]) -> Vec<u64> {
        let (p, d) = world();
        crate::briefing::red_runs(recs, &p, &d)
            .0
            .iter()
            .map(|r| r.run)
            .collect()
    }
    /// Ask and answer until nothing is asked, as the pass does.
    fn settle(recs: &mut [JobRecord], truth: &[(u64, &str)]) -> Vec<u64> {
        let (p, d) = world();
        let (mut known, mut asked) = (Branches::new(), vec![]);
        loop {
            fill(recs, &known);
            let (asks, _) = undecided(recs, &p, &d);
            if asks.is_empty() {
                return asked;
            }
            for a in asks {
                asked.push(a.run);
                let b = truth.iter().find(|t| t.0 == a.run).expect("a known run").1;
                assert!(known.insert(a.run, b.into()).is_none(), "asked twice");
            }
        }
    }

    // rivet: verifies REQ-ROUTE-008
    #[test]
    fn a_failed_push_without_a_branch_is_placed_and_shown_red() {
        // four failed pushes to main, no branch sent
        let mut recs: Vec<JobRecord> = [(1, "success"), (2, "failure"), (3, "failure")]
            .iter()
            .map(|(n, r)| rec("CI", *n, "push", r, None))
            .collect();
        assert!(red(&recs).is_empty(), "invisible before");
        let asked = settle(&mut recs, &[(3, "main"), (2, "main"), (1, "main")]);
        assert_eq!(asked, vec![3], "the newest decides: one read");
        assert_eq!(red(&recs), vec![3]);
        // a later green run is looked up too, or the red would never clear
        recs.push(rec("CI", 4, "push", "success", None));
        assert_eq!(settle(&mut recs, &[(4, "main")]), vec![4]);
        assert!(red(&recs).is_empty());
    }

    // rivet: verifies REQ-ROUTE-008
    #[test]
    fn a_feature_branch_neither_reddens_nor_clears_main_and_no_verdict_is_not_asked() {
        let mut recs = vec![
            rec("CI", 1, "push", "failure", None),
            rec("CI", 2, "push", "success", None),
            rec("CI", 3, "push", "cancelled", None),
            rec("Docs", 4, "push", "success", None),
            rec("CI", 5, "pull_request", "failure", None),
        ];
        let asked = settle(&mut recs, &[(1, "main"), (2, "feat/x")]);
        assert_eq!(asked, vec![2, 1]);
        assert_eq!(red(&recs), vec![1]);
        // a failure on a feature branch alone is no red main
        let mut recs = vec![rec("CI", 7, "push", "failure", None)];
        settle(&mut recs, &[(7, "feat/y")]);
        assert!(red(&recs).is_empty());
        // a run GitHub no longer has is on no branch and not asked again
        let mut recs = vec![rec("CI", 8, "push", "failure", None)];
        assert_eq!(settle(&mut recs, &[(8, "")]), vec![8]);
        assert!(red(&recs).is_empty());
        // a later red schedule does not hide a push that failed before it
        let mut recs = vec![
            rec("CI", 1, "push", "failure", None),
            rec("CI", 2, "schedule", "failure", None),
        ];
        assert_eq!(settle(&mut recs, &[(1, "main")]), vec![1]);
        assert_eq!(red(&recs), vec![1, 2]);
    }

    // rivet: verifies REQ-ROUTE-008
    #[test]
    fn the_newest_run_goes_first_across_repositories_and_an_unanswered_one_waits() {
        let of = |repo: &str, n: u64| JobRecord {
            repo: repo.into(),
            ..rec("CI", n, "push", "failure", None)
        };
        let p = ["alpha", "jig", "zeta"].map(String::from).into();
        let recs = [of("alpha", 1), of("jig", 2), of("zeta", 9)];
        let (asks, n) = undecided(&recs, &p, &BTreeMap::new());
        let runs = |q: &[Ask]| q.iter().map(|a| a.run).collect::<Vec<_>>();
        assert_eq!((runs(&asks), n), (vec![9, 2, 1], 3), "not by name");
        // no answer for 9, then for 2: what was not asked yet comes first
        let q = |u: &[(u64, i64)]| runs(&queue(&asks, &u.iter().copied().collect()));
        assert_eq!(q(&[(9, 100)]), vec![2, 1, 9]);
        assert_eq!(q(&[(9, 100), (2, 200)]), vec![1, 9, 2]);
    }

    // rivet: verifies REQ-ROUTE-009
    #[test]
    fn a_wide_gap_is_reported_once_and_a_narrow_or_new_one_is_not() {
        let ask = |n: u64| Ask {
            repo: "jig".into(),
            workflow: format!("wf{n}"),
            run: n,
        };
        let mut g = Gap::default();
        assert!(!g.update(&[ask(1)], 20, 0), "new: may settle");
        assert!(
            !g.update(&[ask(1)], 20, SETTLE_S),
            "1 of 20 is below the share"
        );
        let two = [ask(1), ask(2)];
        assert!(!g.update(&two, 20, SETTLE_S + 1));
        assert!(g.update(&two, 20, 2 * SETTLE_S + 1), "2 of 20");
        assert_eq!(g.open, Some((2, 20)));
        assert_eq!(g.names, ["jig: wf1", "jig: wf2"]);
        assert!(!g.update(&two, 20, 2 * SETTLE_S + 2), "told once");
        assert!(!g.update(&[], 20, 3 * SETTLE_S));
        assert_eq!(g, Gap::default(), "closed when placed");
    }

    // rivet: verifies REQ-ROUTE-012
    #[test]
    fn a_release_run_that_got_no_answer_keeps_waiting_behind_the_others() {
        let mut g = Gap::default();
        g.unanswered.insert(7, 1000);
        g.update(&[], 20, 1300);
        assert!(g.unanswered.contains_key(&7), "no question of a red main");
        g.update(&[], 20, 1000 + 7 * super::super::DAY_S);
        assert!(
            g.unanswered.is_empty(),
            "no release run is asked for so long"
        );
    }

    fn entry(repo: &str, run: u64, since: i64, cause: Option<&str>) -> (String, Entry) {
        let e = Entry {
            repo: repo.into(),
            workflow: "CI".into(),
            kind: "main".into(),
            run,
            since,
            cause: cause.map(String::from),
            ..Default::default()
        };
        (e.key(), e)
    }

    // rivet: verifies REQ-ROUTE-010
    #[test]
    fn one_cause_within_minutes_is_one_item_and_another_cause_is_its_own() {
        let c = cause(&["Failed to connect to host port 443 after 130 ms".into()]);
        assert_eq!(
            c,
            cause(&["Failed to connect to host port 443 after 7 ms".into()])
        );
        assert_eq!(cause(&["exit 1".into()]), None, "says too little");
        assert_eq!(cause(&[]), None);
        let mut s = State {
            entries: [
                entry("a", 1, 1000, c.as_deref()),
                entry("b", 2, 1300, c.as_deref()),
                entry("late", 3, 1000 + SAME_CAUSE_S + 1, c.as_deref()),
                entry("other", 4, 1000, Some("assertion failed: left == right")),
                entry("silent", 5, 1000, None),
            ]
            .into(),
            ..Default::default()
        };
        let keys: Vec<String> = s.entries.keys().cloned().collect();
        let lead = s.entries[&keys[0]].clone();
        assert_eq!(same_cause(&s, &lead), vec![keys[1].clone()]);
        let silent = entry("silent", 5, 1000, None).1;
        assert!(same_cause(&s, &silent).is_empty(), "no cause, no bundle");
        for e in s.entries.values_mut() {
            e.escalated_at = Some(5000);
            e.group = (e.run <= 2).then_some(1);
        }
        let v = coordinator_inbox(&s, &BTreeMap::new(), &BTreeSet::new(), "o", &[], 5000);
        assert_eq!(v.len(), 4, "a and b are one item");
        let a = v.iter().find(|i| i["id"] == "ci-red-1").unwrap();
        assert_eq!(a["also"][0]["repo"], "b");
        // answered leaves; the coordinator's own repository is listed elsewhere
        s.entries.get_mut(&keys[2]).unwrap().answered = Some("claimed".into());
        let owners = [("other".to_string(), "me".to_string())].into();
        let v = coordinator_inbox(&s, &owners, &["me".to_string()].into(), "o", &[], 5000);
        assert_eq!(v.len(), 2);
    }

    // rivet: verifies REQ-ROUTE-011
    #[test]
    fn the_planted_run_keeps_the_collectors_gaps_and_a_missing_check_is_reported() {
        let recs = vec![
            rec("CI", 1, "push", "success", None),
            rec("CI", 2, "push", "failure", None),
            rec("CI", 3, "schedule", "success", None),
        ];
        let (p, d) = world();
        let mut recs = recs;
        let known: Branches = [(1, "main".to_string())].into();
        fill(&mut recs, &known);
        let t = templates(&recs, &p, &d, &known, 0);
        assert_eq!(t.len(), 1);
        assert_eq!((t[0].0.as_str(), t[0].1), ("jig", 1));
        let planted = plant(&t[0].2);
        assert_eq!(planted[0].repo, TEST_REPO);
        assert_eq!(planted[0].r, "failure");
        assert_eq!(planted[0].br, None, "still without its branch");
        let day = super::super::DAY_S;
        let mut c = Check {
            watched_since: 100,
            ..Default::default()
        };
        assert!(c.due(100) && c.broken(100).is_none());
        assert!(c.broken(100 + CHECK_STALE_S).is_some(), "never ran");
        c.tried_at = Some(200);
        c.ok_at = Some(200);
        assert!(!c.due(200 + day - 1) && c.due(200 + day));
        assert!(c.broken(200 + day).is_none());
        c.why = Some("no token".into());
        assert!(c.broken(300).unwrap().ends_with("did not arrive: no token"));
        assert!(c.due(200 + 3600), "tried again within the hour");
        let s = State {
            check: c,
            ..Default::default()
        };
        let v = coordinator_inbox(&s, &BTreeMap::new(), &BTreeSet::new(), "o", &[], 300);
        assert_eq!(v[0]["id"], "ci-red-self-test");
        // nothing to test with is no fault at once, and said as what it is
        let idle = Check {
            ok_at: Some(200),
            tried_at: Some(200 + day),
            idle: true,
            ..Default::default()
        };
        assert!(idle.broken(200 + day).is_none());
        let why = idle.broken(200 + CHECK_STALE_S).unwrap();
        assert!(why.contains("to test with"), "{why}");
        // ten newer runs on other branches do not hide one on the default one
        let mut recs: Vec<JobRecord> = (10..30)
            .map(|n| rec("CI", n, "push", "success", Some("feat/x")))
            .collect();
        recs.push(rec("CI", 5, "push", "success", Some("main")));
        recs.push(rec("CI", 40, "push", "success", None));
        let t = templates(&recs, &p, &d, &Branches::new(), 0);
        assert_eq!(t.iter().map(|x| x.1).collect::<Vec<_>>(), [5, 40]);
    }
}
