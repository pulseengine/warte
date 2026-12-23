//! Flake rate per repository (REQ-FLAKE-001..003).
//!
//! A flip is a job that failed in one attempt of a run and passed in a later
//! attempt of the same run: the same run is the same commit, so the failure
//! was not the code's. A failure that carries an infrastructure signature
//! (REQ-CI-005's resolver, timeout, refused, server error; REQ-QUEUE-003's
//! not-acquired) or never got a runner is an infra re-run, not a flip; a
//! cancelled attempt is the queue, neither.
//!
//! Over 14 days a job with 3 or more flips is flaky (owner decision
//! 2026-12-01, at any rate); 1 or 2 is "watch" and reported to nobody. Each
//! repository with a flaky job gets one `flake-report.v1` row on its agent,
//! an issue draft the session files with its own token and answers with
//! `flake-report-ack.v1`. Unanswered after 7 days, or without an agent, it
//! goes to the coordinator; infra re-runs go to the coordinator only.

use crate::hub::model::JobRecord;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

/// The window flips are counted over.
pub const WINDOW_DAYS: i64 = 14;
/// Flips in the window that make a job flaky (owner decision 2026-12-01).
pub const FLAKY_MIN: u32 = 3;
/// An unanswered report goes to the coordinator after this long.
pub const ESCALATE_AFTER_S: i64 = 7 * 86_400;
/// At most this many flip links per job in a report.
pub const MAX_LINKS: usize = 10;

/// One job's count over the window.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct JobCount {
    pub repo: String,
    pub workflow: String,
    pub job: String,
    pub flips: u32,
    /// Runs of this job in the window (first attempts).
    pub runs: u32,
    /// The runs that flipped, newest first.
    pub flip_runs: Vec<u64>,
    /// The latest flip (the passing attempt's finish).
    pub last: i64,
}

impl JobCount {
    pub fn rate(&self) -> f64 {
        if self.runs == 0 {
            0.0
        } else {
            self.flips as f64 / self.runs as f64
        }
    }
    pub fn class(&self) -> &'static str {
        if self.flips >= FLAKY_MIN {
            "flaky"
        } else {
            "watch"
        }
    }
}

/// The counts over the window: flips per job (with at least one flip) and
/// infra re-runs per repository.
#[derive(Debug, Clone, Default, Serialize, PartialEq)]
pub struct Counts {
    pub jobs: Vec<JobCount>,
    pub infra: BTreeMap<String, u32>,
}

fn failed(r: &JobRecord) -> bool {
    r.r == "failure" || r.r == "timed_out"
}

fn infra(r: &JobRecord) -> bool {
    r.sig.is_some() || r.runner.is_empty()
}

/// Count flips and infra re-runs among the records whose run finished in the
/// window ending at `now`.
pub fn count(recs: &[JobRecord], now: i64) -> Counts {
    let from = now - WINDOW_DAYS * 86_400;
    // (repo, workflow, job) -> run -> attempts (attempt, failed, infra, passed, finish)
    type Tries = Vec<(u32, bool, bool, bool, i64)>;
    let mut by: BTreeMap<(String, String, String), BTreeMap<u64, Tries>> = BTreeMap::new();
    for r in recs {
        let at = r.e.unwrap_or(r.c);
        if at < from || at > now {
            continue;
        }
        by.entry((r.repo.clone(), r.wf.clone(), r.job.clone()))
            .or_default()
            .entry(r.run)
            .or_default()
            .push((r.att, failed(r), infra(r), r.r == "success", at));
    }
    let mut out = Counts::default();
    for ((repo, workflow, job), runs) in by {
        let mut c = JobCount {
            repo: repo.clone(),
            workflow,
            job,
            runs: runs.len() as u32,
            ..Default::default()
        };
        for (run, mut tries) in runs {
            tries.sort();
            // the first passing attempt after a failed one decides the run
            let Some(pass) = tries.iter().position(|t| t.3) else {
                continue;
            };
            let before = &tries[..pass];
            if before.iter().any(|t| t.1 && !t.2) {
                c.flips += 1;
                c.flip_runs.push(run);
                c.last = c.last.max(tries[pass].4);
            } else if before.iter().any(|t| t.1 && t.2) {
                *out.infra.entry(repo.clone()).or_default() += 1;
            }
        }
        if c.flips > 0 {
            c.flip_runs.sort_unstable_by(|a, b| b.cmp(a));
            out.jobs.push(c);
        }
    }
    out.jobs
        .sort_by(|a, b| b.flips.cmp(&a.flips).then(a.repo.cmp(&b.repo)));
    out
}

/// What was reported per flaky job, by `repo/workflow/job`.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Reported {
    /// When the report went to the owner.
    pub at: i64,
    /// Flips counted when it went.
    pub flips: u32,
    /// The issue the owner filed (from the ack).
    #[serde(default)]
    pub issue: Option<u64>,
    /// When the owner answered.
    #[serde(default)]
    pub acked_at: Option<i64>,
    /// The last escalation of this job's report.
    #[serde(default)]
    pub escalated_at: Option<i64>,
}

/// The flake part of the routing state.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct FlakeState {
    #[serde(default)]
    pub reported: BTreeMap<String, Reported>,
    /// When the counts were last taken.
    #[serde(default)]
    pub counted_at: Option<i64>,
    /// The last infra summary to the coordinator.
    #[serde(default)]
    pub infra_sent_at: Option<i64>,
    /// The latest counts, for `/api/ci-flaky`.
    #[serde(default, skip)]
    pub counts: Counts,
}

fn jkey(c: &JobCount) -> String {
    format!("{}/{}/{}", c.repo, c.workflow, c.job)
}

/// A `flake-report-ack.v1` row's content: the repository and the issue.
pub fn parse_ack(v: &Value) -> Option<(String, u64)> {
    if v["schema_version"].as_u64() != Some(1) {
        return None;
    }
    let repo = v["repo"].as_str().filter(|s| super::repo_name(s))?;
    let issue = v["issue"].as_u64().filter(|n| *n > 0)?;
    Some((repo.to_string(), issue))
}

/// What the flake step decided.
#[derive(Debug, Clone, PartialEq)]
pub enum FlakeOut {
    /// A report to the repository's agent (row id), with its flaky jobs.
    Report { agent: String, repo: String },
    /// A report to the coordinator: unanswered for 7 days, or no agent.
    Escalate { repo: String, why: &'static str },
    /// The infra re-runs per repository, to the coordinator, at most daily.
    Infra,
}

/// One step: apply the owners' acks, then decide the reports. A flaky job is
/// reported once; after an ack it is reported again only once it gained
/// [`FLAKY_MIN`] more flips. A repository is reported as one row with all its
/// flaky jobs that are due.
pub fn step(
    st: &mut FlakeState,
    counts: Counts,
    owners: &BTreeMap<String, String>,
    acks: &[(String, Value, i64)],
    now: i64,
) -> Vec<FlakeOut> {
    for (agent, content, at) in acks {
        let Some((repo, issue)) = parse_ack(content) else {
            continue;
        };
        if owners.get(&repo) != Some(agent) {
            continue;
        }
        for (k, r) in st.reported.iter_mut() {
            if k.split('/').next() == Some(repo.as_str()) && *at >= r.at && r.acked_at.is_none() {
                r.issue = Some(issue);
                r.acked_at = Some(*at);
            }
        }
    }
    let mut out = vec![];
    let mut due: BTreeSet<String> = BTreeSet::new();
    for c in counts.jobs.iter().filter(|c| c.class() == "flaky") {
        let k = jkey(c);
        let again = match st.reported.get(&k) {
            None => true,
            Some(r) if r.acked_at.is_some() => c.flips >= r.flips + FLAKY_MIN,
            Some(_) => false,
        };
        if again {
            st.reported.insert(
                k,
                Reported {
                    at: now,
                    flips: c.flips,
                    ..Default::default()
                },
            );
            due.insert(c.repo.clone());
        }
    }
    for repo in &due {
        if let Some(a) = owners.get(repo) {
            out.push(FlakeOut::Report {
                agent: a.clone(),
                repo: repo.clone(),
            });
        }
    }
    // escalations: per repository, at most daily
    let mut esc: BTreeMap<String, &'static str> = BTreeMap::new();
    for (k, r) in st.reported.iter() {
        let repo = k.split('/').next().unwrap_or("").to_string();
        let why = if !owners.contains_key(&repo) {
            Some("no agent owns the repository")
        } else if r.acked_at.is_none() && now - r.at >= ESCALATE_AFTER_S {
            Some("unanswered for 7 days")
        } else {
            None
        };
        if let Some(w) = why {
            if r.escalated_at.is_none_or(|t| now - t >= super::DAY_S) {
                esc.insert(repo, w);
            }
        }
    }
    for (k, r) in st.reported.iter_mut() {
        if esc.contains_key(k.split('/').next().unwrap_or("")) {
            r.escalated_at = Some(now);
        }
    }
    for (repo, why) in esc {
        out.push(FlakeOut::Escalate { repo, why });
    }
    if !counts.infra.is_empty() && st.infra_sent_at.is_none_or(|t| now - t >= super::DAY_S) {
        st.infra_sent_at = Some(now);
        out.push(FlakeOut::Infra);
    }
    // a job no longer counted (its flips aged out) is forgotten
    let live: BTreeSet<String> = counts.jobs.iter().map(jkey).collect();
    st.reported.retain(|k, _| live.contains(k));
    st.counts = counts;
    out
}

/// The `flake-report.v1` row: the repository's flaky jobs as an issue draft.
pub fn report(repo: &str, counts: &Counts, org: &str, escalated: Option<&str>) -> Value {
    let jobs: Vec<Value> = counts
        .jobs
        .iter()
        .filter(|c| c.repo == repo && c.class() == "flaky")
        .map(|c| {
            json!({
                "workflow": c.workflow,
                "job": c.job,
                "flips": c.flips,
                "runs": c.runs,
                "rate": (c.rate() * 10_000.0).round() / 10_000.0,
                "flip_runs": c.flip_runs.iter().take(MAX_LINKS)
                    .map(|r| format!("https://github.com/{org}/{repo}/actions/runs/{r}"))
                    .collect::<Vec<_>>(),
            })
        })
        .collect();
    let mut v = json!({
        "schema_version": 1,
        "repo": repo,
        "window_days": WINDOW_DAYS,
        "threshold": FLAKY_MIN,
        "jobs": jobs,
        "escalated": escalated.is_some(),
    });
    if let Some(w) = escalated {
        v["why"] = Value::from(w);
    }
    v
}

/// The `flake-report.v1` row to the coordinator for infra re-runs.
pub fn infra_report(counts: &Counts) -> Value {
    json!({
        "schema_version": 1,
        "kind": "infra",
        "window_days": WINDOW_DAYS,
        "infra_reruns": counts.infra,
    })
}

/// What `/api/ci-flaky` shows: every job with a flip, flaky or watch.
pub fn view(st: &FlakeState) -> Value {
    json!({
        "window_days": WINDOW_DAYS,
        "threshold": FLAKY_MIN,
        "jobs": st.counts.jobs.iter().map(|c| json!({
            "repo": c.repo, "workflow": c.workflow, "job": c.job,
            "flips": c.flips, "runs": c.runs, "rate": c.rate(),
            "class": c.class(), "last": c.last,
            "reported": st.reported.get(&jkey(c)).map(|r| json!({
                "at": r.at, "issue": r.issue, "acked_at": r.acked_at, "escalated_at": r.escalated_at
            })),
        })).collect::<Vec<_>>(),
        "infra_reruns": st.counts.infra,
    })
}

/// The inbox id of a repository's flake report.
pub fn inbox_id(repo: &str) -> String {
    format!("flake-{repo}")
}

/// One agent's open flake reports (REQ-FLAKE-004): per repository it owns,
/// the flaky jobs reported and not yet answered with an issue.
pub fn inbox(
    st: &FlakeState,
    owners: &BTreeMap<String, String>,
    mine: &BTreeSet<String>,
    now: i64,
) -> Vec<Value> {
    let mut by: BTreeMap<String, (i64, bool)> = BTreeMap::new();
    for (k, r) in st.reported.iter().filter(|(_, r)| r.acked_at.is_none()) {
        let repo = k.split('/').next().unwrap_or("").to_string();
        if !owners.get(&repo).is_some_and(|a| mine.contains(a)) {
            continue;
        }
        let e = by.entry(repo).or_insert((r.at, false));
        e.0 = e.0.min(r.at);
        e.1 |= r.escalated_at.is_some();
    }
    by.into_iter()
        .map(|(repo, (since, escalated))| {
            let jobs: Vec<Value> = st
                .counts
                .jobs
                .iter()
                .filter(|c| c.repo == repo && c.class() == "flaky")
                .map(|c| json!({"workflow": c.workflow, "job": c.job, "flips": c.flips, "runs": c.runs, "rate": c.rate()}))
                .collect();
            json!({
                "kind": "flake-report.v1",
                "id": inbox_id(&repo),
                "repo": repo,
                "jobs": jobs,
                "since": since,
                "age_s": (now - since).max(0),
                "escalated": escalated,
            })
        })
        .collect()
}

/// `warte agent ack flake-<repo> filed <issue>`: the agent row and the
/// `flake-report-ack.v1` content, for a repository the agent owns with an
/// open report.
pub fn ack_for(
    st: &FlakeState,
    owners: &BTreeMap<String, String>,
    mine: &BTreeSet<String>,
    id: &str,
    action: &str,
    arg: Option<&str>,
) -> Result<(String, Value), String> {
    let repo = id.strip_prefix("flake-").ok_or("id: not a flake report")?;
    let agent = owners
        .get(repo)
        .filter(|a| mine.contains(*a))
        .ok_or_else(|| "id: the repository is not this agent's".to_string())?;
    if !st
        .reported
        .iter()
        .any(|(k, r)| k.split('/').next() == Some(repo) && r.acked_at.is_none())
    {
        return Err("id: no open flake report for this repository".into());
    }
    let issue = match (action, arg) {
        ("filed", Some(n)) => n
            .parse::<u64>()
            .ok()
            .filter(|n| *n > 0)
            .ok_or("filed: an issue number above 0")?,
        _ => return Err("action: a flake report is answered with filed <issue>".into()),
    };
    Ok((
        agent.clone(),
        json!({"schema_version": 1, "repo": repo, "issue": issue}),
    ))
}

/// The signed-in Flaky jobs table (REQ-FLAKE-005): every job that flipped in
/// the window, flaky first, with flips over runs, the rate, the latest flip,
/// links to its 3 newest flipped runs and the report's state when routing
/// reported it; then the infra re-runs per repository. Strings are escaped.
pub fn table(
    counts: &Counts,
    reported: &BTreeMap<String, Reported>,
    org: &str,
    left: usize,
) -> String {
    let esc = crate::dashboard::fleet::esc;
    let when = |t: i64| crate::timefmt::html(t, crate::timefmt::Fmt::DateTime);
    let head = format!(
        r#"<h3>Flaky jobs, last {WINDOW_DAYS} days</h3><p class="dim">A flip is a job that failed and then passed in a later attempt of the same run. {FLAKY_MIN} or more flips make a job flaky; fewer is watch. Failures with an infrastructure signature are infra re-runs, not flips.</p>"#
    );
    let mut jobs: Vec<&JobCount> = counts.jobs.iter().collect();
    jobs.sort_by(|a, b| {
        (b.flips >= FLAKY_MIN)
            .cmp(&(a.flips >= FLAKY_MIN))
            .then(b.flips.cmp(&a.flips))
            .then((&a.repo, &a.workflow, &a.job).cmp(&(&b.repo, &b.workflow, &b.job)))
    });
    let rows: String = jobs
        .iter()
        .map(|c| {
            let links: Vec<String> = c
                .flip_runs
                .iter()
                .take(3)
                .map(|r| {
                    format!(
                        r#"<a href="https://github.com/{}/{}/actions/runs/{r}" rel="noopener noreferrer" target="_blank">{r}</a>"#,
                        esc(org),
                        esc(&c.repo)
                    )
                })
                .collect();
            let report = match reported.get(&jkey(c)) {
                Some(Reported { issue: Some(n), .. }) => format!(
                    r#"<a href="https://github.com/{}/{}/issues/{n}" rel="noopener noreferrer" target="_blank">#{n}</a>"#,
                    esc(org),
                    esc(&c.repo)
                ),
                Some(r) if r.escalated_at.is_some() => "reported, escalated".into(),
                Some(_) => "reported".into(),
                None => String::new(),
            };
            let mark = if c.class() == "flaky" {
                r#"<span class="mark red">flaky</span>"#
            } else {
                r#"<span class="mark">watch</span>"#
            };
            format!(
                "<tr><td>{}</td><td>{}</td><td>{}</td><td>{mark}</td><td>{} / {}</td><td>{:.0}%</td><td>{}</td><td>{}</td><td>{report}</td></tr>",
                esc(&c.repo),
                esc(&c.workflow),
                esc(&c.job),
                c.flips,
                c.runs,
                c.rate() * 100.0,
                when(c.last),
                links.join(" "),
            )
        })
        .collect();
    let body = if jobs.is_empty() && left > 0 {
        r#"<p class="empty">No job of a public repository flipped in the last 14 days.</p>"#
            .to_string()
    } else if jobs.is_empty() {
        r#"<p class="empty">No job flipped in the last 14 days.</p>"#.to_string()
    } else {
        format!(
            r#"<table class="flaky"><thead><tr><th>Repository</th><th>Workflow</th><th>Job</th><th>Class</th><th>Flips / runs</th><th>Rate</th><th>Latest flip</th><th>Flipped runs</th><th>Report</th></tr></thead><tbody>{rows}</tbody></table>"#
        )
    };
    let infra = if counts.infra.is_empty() {
        String::new()
    } else {
        let parts: Vec<String> = counts
            .infra
            .iter()
            .map(|(r, n)| format!("{} {n}", esc(r)))
            .collect();
        format!(r#"<p class="dim">Infra re-runs: {}.</p>"#, parts.join(", "))
    };
    format!(
        r#"<section class="panel" id="flaky-jobs">{head}{body}{infra}{}</section>"#,
        crate::names::left_out(left)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const D: i64 = 86_400;
    const NOW: i64 = 1_800_000_000;

    fn rec(repo: &str, job: &str, run: u64, att: u32, r: &str, at: i64) -> JobRecord {
        JobRecord {
            d: "2027-01-15".into(),
            id: run * 100 + att as u64,
            run,
            att,
            repo: repo.into(),
            wf: "CI".into(),
            job: job.into(),
            pool: "rust-cpu".into(),
            runner: "r1".into(),
            ev: "push".into(),
            c: at - 60,
            s: Some(at - 50),
            e: Some(at),
            r: r.into(),
            sig: None,
            br: Some("main".into()),
        }
    }

    /// A run of `job` that failed in attempt 1 and passed in attempt 2.
    fn flip(repo: &str, job: &str, run: u64, at: i64) -> Vec<JobRecord> {
        vec![
            rec(repo, job, run, 1, "failure", at - 600),
            rec(repo, job, run, 2, "success", at),
        ]
    }

    fn owners() -> BTreeMap<String, String> {
        [("kiln".to_string(), "agent-kiln".to_string())].into()
    }

    // rivet: verifies REQ-FLAKE-001
    #[test]
    fn a_failure_then_a_pass_on_the_same_run_is_a_flip_and_nothing_else_is() {
        let mut recs = flip("kiln", "test", 1, NOW - D);
        // planted, none of them flips:
        // a cancelled attempt then a pass (the queue)
        recs.push(rec("kiln", "test", 2, 1, "cancelled", NOW - D));
        recs.push(rec("kiln", "test", 2, 2, "success", NOW - D + 600));
        // a failure with an infra signature then a pass (an infra re-run)
        let mut f = rec("kiln", "test", 3, 1, "failure", NOW - D);
        f.sig = Some("resolver:a host".into());
        recs.push(f);
        recs.push(rec("kiln", "test", 3, 2, "success", NOW - D + 600));
        // a failure that never got a runner then a pass (an infra re-run)
        let mut f = rec("kiln", "test", 4, 1, "failure", NOW - D);
        f.runner = String::new();
        recs.push(f);
        recs.push(rec("kiln", "test", 4, 2, "success", NOW - D + 600));
        // a failure never re-run, and one re-run that failed again
        recs.push(rec("kiln", "test", 5, 1, "failure", NOW - D));
        recs.push(rec("kiln", "test", 6, 1, "failure", NOW - D));
        recs.push(rec("kiln", "test", 6, 2, "failure", NOW - D + 600));
        // a pass on the first attempt
        recs.push(rec("kiln", "test", 7, 1, "success", NOW - D));
        // a flip outside the window
        recs.extend(flip("kiln", "test", 8, NOW - 15 * D));
        let c = count(&recs, NOW);
        assert_eq!(c.jobs.len(), 1, "{c:?}");
        assert_eq!(c.jobs[0].flips, 1);
        assert_eq!(c.jobs[0].flip_runs, vec![1]);
        assert_eq!(c.jobs[0].runs, 7);
        assert_eq!(c.infra.get("kiln"), Some(&2));
    }

    // rivet: verifies REQ-FLAKE-002
    #[test]
    fn three_flips_in_fourteen_days_is_flaky_at_any_rate_and_fewer_is_watch() {
        let mut recs = vec![];
        for run in 1..=3 {
            recs.extend(flip("kiln", "test", run, NOW - run as i64 * D));
        }
        // 597 clean runs: 3 in 600, as kiln on 2026-12-01
        for run in 100..697 {
            recs.push(rec("kiln", "test", run, 1, "success", NOW - D));
        }
        recs.extend(flip("kiln", "lint", 900, NOW - D));
        recs.extend(flip("kiln", "lint", 901, NOW - D));
        let c = count(&recs, NOW);
        let test = c.jobs.iter().find(|j| j.job == "test").unwrap();
        assert_eq!((test.flips, test.runs, test.class()), (3, 600, "flaky"));
        assert!((test.rate() - 0.005).abs() < 1e-9);
        let lint = c.jobs.iter().find(|j| j.job == "lint").unwrap();
        assert_eq!((lint.flips, lint.class()), (2, "watch"));
        // only the flaky job is reported
        let mut st = FlakeState::default();
        let out = step(&mut st, c.clone(), &owners(), &[], NOW);
        assert_eq!(
            out,
            vec![FlakeOut::Report {
                agent: "agent-kiln".into(),
                repo: "kiln".into()
            }]
        );
        let r = report("kiln", &c, "example-org", None);
        assert_eq!(r["jobs"].as_array().unwrap().len(), 1);
        assert_eq!(r["jobs"][0]["job"], "test");
        assert_eq!(r["jobs"][0]["flips"], 3);
    }

    // rivet: verifies REQ-FLAKE-003
    #[test]
    fn a_flaky_job_is_reported_once_until_answered_and_again_only_after_new_flips() {
        let mk = |n: u64| {
            let mut recs = vec![];
            for run in 1..=n {
                recs.extend(flip("kiln", "test", run, NOW - D));
            }
            count(&recs, NOW)
        };
        let mut st = FlakeState::default();
        assert_eq!(step(&mut st, mk(3), &owners(), &[], NOW).len(), 1);
        // no second report while unanswered, even with more flips
        assert!(step(&mut st, mk(4), &owners(), &[], NOW + 3600).is_empty());
        // the owner files #12; an ack from another agent does not count
        let ack = json!({"schema_version": 1, "repo": "kiln", "issue": 12});
        let other = [("agent-x".to_string(), ack.clone(), NOW + 7200)];
        step(&mut st, mk(4), &owners(), &other, NOW + 7200);
        assert_eq!(st.reported["kiln/CI/test"].issue, None);
        let own = [("agent-kiln".to_string(), ack, NOW + 7200)];
        assert!(step(&mut st, mk(4), &owners(), &own, NOW + 7300).is_empty());
        assert_eq!(st.reported["kiln/CI/test"].issue, Some(12));
        // answered: no escalation after 7 days, and a report again only at 3 more flips
        assert!(step(&mut st, mk(5), &owners(), &[], NOW + 8 * D).is_empty());
        assert_eq!(step(&mut st, mk(6), &owners(), &[], NOW + 8 * D).len(), 1);
    }

    // rivet: verifies REQ-FLAKE-003
    #[test]
    fn an_unanswered_report_escalates_after_seven_days_and_infra_goes_to_the_coordinator() {
        let mut recs = vec![];
        for run in 1..=3 {
            recs.extend(flip("kiln", "test", run, NOW - D));
        }
        let mut f = rec("loom", "build", 50, 1, "failure", NOW - D);
        f.sig = Some("timeout:a host".into());
        recs.push(f);
        recs.push(rec("loom", "build", 50, 2, "success", NOW - D + 600));
        let c = count(&recs, NOW);
        let mut st = FlakeState::default();
        let out = step(&mut st, c.clone(), &owners(), &[], NOW);
        assert!(out.contains(&FlakeOut::Infra), "{out:?}");
        assert!(!out.iter().any(|o| matches!(o, FlakeOut::Escalate { .. })));
        // the infra summary at most daily
        assert!(!step(&mut st, c.clone(), &owners(), &[], NOW + 3600).contains(&FlakeOut::Infra));
        let out = step(&mut st, c.clone(), &owners(), &[], NOW + 7 * D);
        assert!(out.contains(&FlakeOut::Escalate {
            repo: "kiln".into(),
            why: "unanswered for 7 days"
        }));
        assert!(
            !step(&mut st, c.clone(), &owners(), &[], NOW + 7 * D + 3600)
                .iter()
                .any(|o| matches!(o, FlakeOut::Escalate { .. }))
        );
        // a repository without an agent escalates at once
        let mut st = FlakeState::default();
        let out = step(&mut st, c, &BTreeMap::new(), &[], NOW);
        assert!(out.contains(&FlakeOut::Escalate {
            repo: "kiln".into(),
            why: "no agent owns the repository"
        }));
    }

    #[test]
    fn a_bad_ack_is_refused() {
        for bad in [
            json!({"schema_version": 1, "repo": "kiln"}),
            json!({"schema_version": 1, "repo": "kiln", "issue": 0}),
            json!({"schema_version": 2, "repo": "kiln", "issue": 3}),
            json!({"schema_version": 1, "repo": "../x", "issue": 3}),
        ] {
            assert!(parse_ack(&bad).is_none(), "{bad}");
        }
    }

    // rivet: verifies REQ-FLAKE-004
    #[test]
    fn the_inbox_lists_the_agents_unanswered_flake_reports_and_filed_closes_one() {
        let mut recs = vec![];
        for run in 1..=3 {
            recs.extend(flip("kiln", "test", run, NOW - D));
            recs.extend(flip("loom", "build", 100 + run, NOW - D));
        }
        let owners: BTreeMap<String, String> = [
            ("kiln".to_string(), "row-kiln".to_string()),
            ("loom".to_string(), "row-loom".to_string()),
        ]
        .into();
        let mut st = FlakeState::default();
        step(&mut st, count(&recs, NOW), &owners, &[], NOW);
        let mine: BTreeSet<String> = ["row-kiln".to_string()].into();
        let items = inbox(&st, &owners, &mine, NOW + 3600);
        assert_eq!(items.len(), 1, "{items:?}");
        assert_eq!(items[0]["id"], "flake-kiln");
        assert_eq!(items[0]["jobs"][0]["flips"], 3);
        assert_eq!(items[0]["age_s"], 3600);
        // loom is not mine; a bad action or number is refused
        assert!(ack_for(&st, &owners, &mine, "flake-loom", "filed", Some("5")).is_err());
        assert!(ack_for(&st, &owners, &mine, "flake-kiln", "claimed", None).is_err());
        assert!(ack_for(&st, &owners, &mine, "flake-kiln", "filed", Some("0")).is_err());
        let (row, v) = ack_for(&st, &owners, &mine, "flake-kiln", "filed", Some("12")).unwrap();
        assert_eq!(row, "row-kiln");
        assert_eq!(parse_ack(&v), Some(("kiln".into(), 12)));
        // the next step takes the ack and the item leaves the inbox
        step(
            &mut st,
            count(&recs, NOW),
            &owners,
            &[(row, v, NOW + 60)],
            NOW + 120,
        );
        assert!(inbox(&st, &owners, &mine, NOW + 3600).is_empty());
    }

    // rivet: verifies REQ-FLAKE-005
    #[test]
    fn the_flaky_table_lists_flaky_first_links_three_runs_and_escapes() {
        let mut recs = vec![];
        // watch: one flip in a job whose name is planted markup
        recs.extend(flip("loom", "<script>x</script>", 9, NOW - D));
        // flaky: 4 flips, only the 3 newest are linked
        for (i, run) in [11u64, 12, 13, 14].iter().enumerate() {
            recs.extend(flip("kiln", "test", *run, NOW - D - i as i64 * 600));
        }
        // an infra re-run in kiln
        let mut infra = rec("kiln", "build", 20, 1, "failure", NOW - D);
        infra.sig = Some("dns:resolver".into());
        recs.push(infra);
        recs.push(rec("kiln", "build", 20, 2, "success", NOW - D + 600));
        let counts = count(&recs, NOW);
        let reported: BTreeMap<String, Reported> = [(
            "kiln/CI/test".to_string(),
            Reported {
                at: NOW - D,
                flips: 3,
                issue: Some(42),
                ..Default::default()
            },
        )]
        .into();
        let html = table(&counts, &reported, "example-org", 0);
        let kiln = html.find("<td>kiln</td>").unwrap();
        let loom = html.find("<td>loom</td>").unwrap();
        assert!(kiln < loom, "flaky before watch: {html}");
        assert!(html.contains(r#"<span class="mark red">flaky</span>"#));
        assert!(html.contains(r#"<span class="mark">watch</span>"#));
        assert!(html.contains("<td>4 / 4</td>"), "{html}");
        for run in [14, 13, 12] {
            assert!(
                html.contains(&format!("actions/runs/{run}\"")),
                "{run}: {html}"
            );
        }
        assert!(!html.contains("actions/runs/11\""), "only 3 links: {html}");
        assert!(html.contains("example-org/kiln/issues/42"));
        assert!(html.contains("Infra re-runs: kiln 1."), "{html}");
        assert!(!html.contains("<script>"), "escaped: {html}");
        assert!(html.contains("&lt;script&gt;"));
        let empty = table(&Counts::default(), &BTreeMap::new(), "example-org", 0);
        assert!(empty.contains("No job flipped"), "{empty}");
        assert!(!empty.contains("<table"));
    }
}
