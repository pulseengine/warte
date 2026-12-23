//! A repository's data for a reader who may not see its name (REQ-NAMES-001):
//! the numbers stay, everything somebody wrote in that repository goes
//! (workflow, job, branch, title, author), and so do its run ids.

use super::{Names, OTHER};
use crate::cihealth::Health;
use crate::hub::model::{JobContext, JobRecord, Snapshot};
use crate::incidents::Report;
use crate::requeue::Plan;

impl Names {
    fn hides(&self, repo: &str) -> bool {
        !self.shows(repo)
    }

    /// The live state as this reader may see it.
    pub fn snapshot(&self, mut s: Snapshot) -> Snapshot {
        if matches!(self, Names::All) {
            return s;
        }
        // a read's error can hold an address with the repository in it, and
        // the host's scripts log what they please
        for e in &mut s.errors {
            *e = "a read failed; the owner sees which".into();
        }
        let a = &mut s.automation;
        for log in [
            &mut a.dispatcher,
            &mut a.watchdog,
            &mut a.bazel_sweep,
            &mut a.trace_rollout,
        ] {
            log.clear();
        }
        for t in &mut a.timers {
            t.unit = "a timer".into();
        }
        for r in &mut s.runners {
            // the last job's line does not say whose job it was
            r.last_result = None;
            if r.ctx.as_ref().is_none_or(|c| self.hides(&c.repo)) {
                r.job = r.job.take().map(|_| OTHER.into());
                r.ctx = r.ctx.take().map(|_| JobContext {
                    repo: OTHER.into(),
                    ..Default::default()
                });
            }
        }
        let Some(q) = &mut s.queue else {
            return s;
        };
        for r in q.top_runs.iter_mut().filter(|r| self.hides(&r.repo)) {
            r.repo = OTHER.into();
            r.workflow.clear();
            r.event.clear();
        }
        for j in q.hosted.iter_mut().filter(|j| self.hides(&j.repo)) {
            j.repo = OTHER.into();
            for text in [
                &mut j.workflow,
                &mut j.job,
                &mut j.runner,
                &mut j.event,
                &mut j.branch,
            ] {
                text.clear();
            }
            j.run_id = 0;
            j.pr = None;
        }
        for g in q.hosted_groups.iter_mut().filter(|g| self.hides(&g.repo)) {
            g.repo = OTHER.into();
        }
        for e in q.queued.iter_mut().filter(|e| self.hides(&e.repo)) {
            e.repo = OTHER.into();
            for text in [&mut e.workflow, &mut e.event, &mut e.branch] {
                text.clear();
            }
            e.run_id = 0;
            e.pr = None;
        }
        s
    }

    /// The live state for a question about `asked`. A repository off the list
    /// and one that does not exist get the same answer: not known.
    pub fn snapshot_about(&self, s: Snapshot, asked: &str) -> Snapshot {
        let mut s = self.snapshot(s);
        if let (true, Some(q)) = (self.hides(asked), &mut s.queue) {
            q.queued_complete = false;
        }
        s
    }

    /// Finished jobs as this reader may see them. Rename only what is counted
    /// per repository afterwards; what compares repositories needs them all.
    pub fn records(&self, mut recs: Vec<JobRecord>) -> Vec<JobRecord> {
        if matches!(self, Names::All) {
            return recs;
        }
        for r in recs.iter_mut().filter(|r| self.hides(&r.repo)) {
            r.repo = OTHER.into();
            r.wf.clear();
            r.job.clear();
            r.sig = None;
            r.br = None;
        }
        recs
    }

    /// CI health with the hidden repositories as one.
    pub fn health(&self, h: &Health) -> Health {
        let mut h = h.clone();
        let (shown, hidden): (Vec<_>, Vec<_>) =
            h.repos.into_iter().partition(|s| self.shows(&s.repo));
        h.repos = shown;
        if let Some(mut one) = hidden.first().cloned() {
            one.repo = OTHER.into();
            for s in &hidden[1..] {
                for (sum, w) in [(&mut one.this, &s.this), (&mut one.last, &s.last)] {
                    sum.jobs += w.jobs;
                    sum.failed += w.failed;
                    sum.flaky += w.flaky;
                }
            }
            h.repos.push(one);
        }
        for w in &mut h.warnings {
            // these two name a repository, the others a pool or all
            let of_repo = matches!(w.what, "failure_rate" | "flaky") && w.scope != "all";
            if of_repo && self.hides(&w.scope) {
                w.text = w.text.replacen(&w.scope, OTHER, 1);
                w.scope = OTHER.into();
            }
        }
        h
    }

    /// Shared incidents; every hidden repository stays counted.
    pub fn incidents(&self, r: &Report) -> Report {
        let mut r = r.clone();
        for i in &mut r.incidents {
            i.repos.sort_by_key(|x| self.hides(x));
            for x in i.repos.iter_mut().filter(|x| self.hides(x)) {
                *x = OTHER.into();
            }
        }
        r
    }

    /// Re-queue offers of the repositories shown; none of the others.
    pub fn plan(&self, mut p: Plan) -> Plan {
        p.offers.retain(|(r, _)| self.shows(r));
        p.exhausted.retain(|e| self.shows(&e.repo));
        p.stopped.retain(|s| self.shows(&s.repo));
        p
    }

    /// The compliance report: every repository's checks, without the names.
    pub fn compliance(
        &self,
        mut r: crate::temper::report::Report,
    ) -> crate::temper::report::Report {
        for x in &mut r.repos {
            if self.hides(&x.name) {
                x.name = OTHER.into();
                x.default_branch.clear();
            }
        }
        r
    }

    /// Red runs for the header strip.
    pub fn red(&self, runs: &mut [crate::briefing::RedRun], routed: &mut [crate::routing::Entry]) {
        let runs = runs.iter_mut().map(|r| (&mut r.repo, &mut r.workflow));
        let routed = routed.iter_mut().map(|e| (&mut e.repo, &mut e.workflow));
        for (repo, workflow) in runs.chain(routed).filter(|(r, _)| self.hides(r)) {
            *repo = "another repository".into();
            *workflow = "a workflow".into();
        }
    }

    /// Tokens and when they end. An agent is named after its project.
    pub fn tokens(&self, mut seen: Vec<(String, i64)>) -> Vec<(String, i64)> {
        for (agent, _) in seen.iter_mut().filter(|(a, _)| self.hides(a)) {
            *agent = "an agent".into();
        }
        seen
    }

    /// A machine's report: a session's directory is mostly its repository, and
    /// processes, units and timers carry whatever name their project gave them.
    pub fn seen(&self, mut s: crate::probe::Seen) -> crate::probe::Seen {
        if matches!(self, Names::All) {
            return s;
        }
        let r = &mut s.report;
        for x in &mut r.sessions {
            x.dir = x.dir.take().filter(|d| self.shows(d));
        }
        if let Some(h) = &mut r.health {
            for p in h.top_cpu.iter_mut().chain(&mut h.top_mem) {
                p.name = "a process".into();
            }
            for u in h.failed_units.iter_mut().flatten() {
                *u = "a unit".into();
            }
            for u in &mut h.restarting {
                u.unit = "a unit".into();
                u.instances.clear();
            }
        }
        if let Some(i) = &mut r.inventory {
            for j in &mut i.scheduled {
                j.name = "scheduled job".into();
            }
            for p in i.plugins.iter_mut().filter(|p| self.hides(&p.name)) {
                p.name = "a plugin".into();
                p.marketplace.clear();
            }
            for t in i.shadowing.iter_mut().flat_map(|s| &mut s.tools) {
                if self.hides(&t.tool) {
                    t.tool = "a tool".into();
                    t.version = None;
                }
            }
        }
        s
    }

    /// Scheduled jobs. Whoever wrote the job named it, and no list says
    /// whether that name gives a repository away, so only the owner reads it.
    pub fn jobs(&self, mut jobs: Vec<crate::jobs::Job>) -> Vec<crate::jobs::Job> {
        if !matches!(self, Names::All) {
            for j in &mut jobs {
                j.name = "scheduled job".into();
            }
        }
        jobs
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};

    /// Every text of `v` that contains `word`, with its place.
    fn holding(v: &Value, word: &str, at: &str, out: &mut Vec<String>) {
        match v {
            Value::String(s) if s.contains(word) => out.push(at.to_string()),
            Value::Array(a) => a.iter().for_each(|x| holding(x, word, at, out)),
            Value::Object(o) => o.iter().for_each(|(k, x)| {
                holding(&Value::String(k.clone()), word, &format!("{at}/<key>"), out);
                holding(x, word, &format!("{at}/{k}"), out)
            }),
            _ => {}
        }
    }

    /// A snapshot whose every text holds "secret": a field added later is in
    /// it too as long as it is in this value.
    fn planted() -> Snapshot {
        let t = "secret";
        serde_json::from_value(json!({
            "agent_version": "1", "host": "h", "taken_at": 1, "machine": serde_json::to_value(crate::hub::model::Machine::default()).unwrap(),
            "runners": [
                {"id": 1, "unit": "u", "active": true, "pid": 1, "local_busy": true, "job": t,
                 "job_started": 1, "last_result": t, "trace": null, "gh_status": null, "gh_busy": null,
                 "labels": [], "ctx": {"repo": "example-org/secret", "workflow": t, "run_id": 7, "run_number": 1,
                 "run_attempt": 1, "event": t, "branch": t, "base": t, "sha": t, "actor": t, "pr": 3, "pr_title": t}},
                {"id": 2, "unit": "u", "active": true, "pid": 1, "local_busy": true, "job": t,
                 "job_started": 1, "last_result": t, "trace": null, "gh_status": null, "gh_busy": null,
                 "labels": [], "ctx": null}
            ],
            "queue": {"scanned_at": 1, "repos_scanned": 1, "runs_queued": 1, "jobs_queued": 1, "pools": {},
                "top_runs": [{"repo": t, "workflow": t, "event": t, "jobs_queued": 2, "oldest_s": 1}],
                "truncated": false,
                "hosted": [{"repo": t, "workflow": t, "job": t, "status": "queued", "runner": t, "labels": "ubuntu",
                    "since": 1, "run_id": 7, "event": t, "branch": t, "pr": 3}],
                "hosted_groups": [{"repo": t, "labels": "ubuntu", "running": 1, "queued": 1, "since": 1}],
                "queued": [{"repo": t, "run_id": 7, "workflow": t, "event": t, "branch": t, "pr": 3, "pool": "p",
                    "jobs": 2, "since": 1}],
                "queued_complete": true},
            "automation": {"dispatcher": [t], "watchdog": [t], "bazel_sweep": [t], "trace_rollout": [t],
                "timers": [{"unit": t, "active": true, "next": null}]},
            "errors": [t]
        }))
        .unwrap()
    }

    // rivet: verifies REQ-NAMES-001
    #[test]
    fn nothing_written_in_a_hidden_repository_leaves_the_live_state() {
        let v = |s: &Snapshot| serde_json::to_value(s).unwrap();
        let mut left = vec![];
        holding(&v(&planted()), "secret", "", &mut left);
        assert_eq!(left.len(), 32, "planted: {left:?}");
        left.clear();
        let s = Names::none().snapshot(planted());
        holding(&v(&s), "secret", "", &mut left);
        assert!(left.is_empty(), "{left:?}");
        // the counts stay, and nothing points at the run
        let q = s.queue.as_ref().unwrap();
        assert_eq!(
            (q.queued[0].jobs, q.queued[0].run_id, q.queued[0].pr),
            (2, 0, None)
        );
        assert_eq!((q.hosted[0].run_id, q.hosted[0].pr), (0, None));
        assert!(s.runners.iter().all(|r| r.job.as_deref() == Some(OTHER)));
        // the owner's view is the data itself
        assert_eq!(v(&Names::All.snapshot(planted())), v(&planted()));
    }

    // rivet: verifies REQ-NAMES-001
    #[test]
    fn asked_by_name_private_and_unknown_answer_alike() {
        let about = |repo: &str| {
            let s = Names::none().snapshot_about(planted(), repo);
            let a = crate::hub::eta::answer(&s, "example-org", repo, Some(3), None, 100);
            serde_json::to_string(&a).unwrap().replace(repo, "X")
        };
        assert_eq!(about("secret"), about("nothing"));
        assert!(about("secret").contains(r#""status":"unknown""#));
    }

    // rivet: verifies REQ-NAMES-001
    #[test]
    fn a_hidden_repository_s_jobs_keep_their_numbers_only() {
        let r: JobRecord = serde_json::from_value(json!({
            "d": "2027-01-15", "id": 1, "run": 7, "att": 1, "repo": "secret", "wf": "secret",
            "job": "secret", "pool": "p", "runner": "r", "ev": "push", "c": 1, "s": 2, "e": 3,
            "r": "failure", "sig": "secret", "br": "secret"
        }))
        .unwrap();
        let mut left = vec![];
        let seen = Names::none().records(vec![r.clone()]);
        holding(
            &serde_json::to_value(&seen).unwrap(),
            "secret",
            "",
            &mut left,
        );
        assert!(left.is_empty(), "{left:?}");
        assert_eq!(
            (seen[0].c, seen[0].e, seen[0].r.as_str()),
            (1, Some(3), "failure")
        );
        assert_eq!(Names::All.records(vec![r])[0].repo, "secret");
    }
}
