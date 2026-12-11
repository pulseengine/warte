//! Jobs that wait for a runner too long (REQ-ROUTE-007, warte#282). A job
//! whose runner never comes shows as a long queue, not a failure, and a
//! repository's own report job cannot see it: that job runs only after the
//! queued one ends. warte's queue scan knows when each queued job was
//! created, so warte reports them: one P3 line in My actions across
//! repositories, and an inbox item for each repository's agent.

use crate::hub::model::Queue;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

/// The inbox kind for the repository's agent.
pub const KIND: &str = "queue-stuck.v1";

/// Queued jobs of one run waiting for one runner pool past the threshold.
#[derive(Debug, Clone, PartialEq)]
pub struct Stuck {
    /// The repository's name, without the organisation.
    pub repo: String,
    pub workflow: String,
    pub run_id: u64,
    /// The runner labels the jobs need.
    pub pool: String,
    pub jobs: u32,
    /// created_at of the oldest of them (unix seconds).
    pub since: i64,
}

impl Stuck {
    pub fn id(&self) -> String {
        format!("queue-stuck-{}-{}", self.run_id, self.pool)
    }
}

/// Every queued run and pool whose oldest job was created `hours` or more
/// ago, oldest first.
pub fn stuck(q: &Queue, now: i64, hours: u32) -> Vec<Stuck> {
    let limit = i64::from(hours) * 3600;
    let mut out: Vec<Stuck> = q
        .queued
        .iter()
        .filter(|e| e.jobs > 0 && now - e.since >= limit)
        .map(|e| Stuck {
            repo: e.repo.clone(),
            workflow: e.workflow.clone(),
            run_id: e.run_id,
            pool: e.pool.clone(),
            jobs: e.jobs,
            since: e.since,
        })
        .collect();
    out.sort_by(|a, b| a.since.cmp(&b.since).then(a.repo.cmp(&b.repo)));
    out
}

/// One agent's stuck jobs: those of the repositories it owns (`owners`:
/// repository → agent row, `mine`: the agent's rows).
pub fn inbox(
    s: &[Stuck],
    org: &str,
    owners: &BTreeMap<String, String>,
    mine: &BTreeSet<String>,
    now: i64,
) -> Vec<Value> {
    s.iter()
        .filter(|x| owners.get(&x.repo).is_some_and(|a| mine.contains(a)))
        .map(|x| {
            json!({
                "kind": KIND,
                "id": x.id(),
                "repo": x.repo,
                "workflow": x.workflow,
                "run": x.run_id,
                "url": format!("https://github.com/{org}/{}/actions/runs/{}", x.repo, x.run_id),
                "labels": x.pool,
                "jobs": x.jobs,
                "since": x.since,
                "age_s": (now - x.since).max(0),
            })
        })
        .collect()
}
