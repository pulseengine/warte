//! Red runs route themselves (REQ-ROUTE-001..004).
//!
//! A workflow red on its repository's default branch, or a scheduled one
//! (REQ-BRIEF-007's rule), becomes a `ci-red.v1` row on the agent that owns
//! the repository: the run link, the failing job and step, and the run's real
//! error lines. The owning session answers with a `ci-red-ack.v1` row
//! (`claimed`, `fix-pr`, or `not-ours` with a reason code). A red run nobody
//! answered within a day, one answered `not-ours`, and one whose repository
//! has no agent go to the coordinator agent and to the attention strip, at
//! most once a day per red run.
//!
//! warte stays read-only on repositories: [`run`] issues GETs only, and the
//! session acts with its own token.
//!
//! This module is the pure part: the state, the step that decides what to
//! send, the acks' check and the error lines' extraction.

pub mod client;
pub mod flaky;
pub mod place;
pub mod run;
pub mod stuck;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};

/// At most this many error lines per notice.
pub const MAX_ERRORS: usize = 10;
/// Each error line is cut to this many characters.
pub const MAX_ERROR_CHARS: usize = 300;
/// At most this many failing jobs are listed (and their annotations read).
pub const MAX_JOBS: usize = 3;
/// A day: the escalation delay's default and the repeat interval.
pub const DAY_S: i64 = 86_400;
/// The reason codes `not-ours` may carry.
pub const REASONS: [&str; 5] = ["infra", "upstream", "other-repo", "flaky", "config"];

/// `[routing]`.
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct RoutingConfig {
    /// The agent (its name) that gets escalations.
    pub coordinator: String,
    /// Unanswered this long, a red run escalates (hours, 1 to 168).
    #[serde(default = "default_escalate_after_h")]
    pub escalate_after_h: u32,
    /// The same for a red main, counted from the notice to its repository's
    /// agent (hours, 1 to 168; REQ-ROUTE-010).
    #[serde(default = "default_escalate_main_after_h")]
    pub escalate_main_after_h: u32,
    /// The App installation (account) whose read token warte reads with.
    pub account: String,
    /// A job queued this long for a runner is reported (hours, 1 to 48;
    /// REQ-ROUTE-007).
    #[serde(default = "default_stuck_queue_h")]
    pub stuck_queue_h: u32,
}

fn default_escalate_after_h() -> u32 {
    24
}

fn default_escalate_main_after_h() -> u32 {
    1
}

fn default_stuck_queue_h() -> u32 {
    3
}

impl RoutingConfig {
    /// An error names the field, never its value.
    pub fn check(&self) -> Result<(), String> {
        if self.coordinator.trim().is_empty() {
            return Err("[routing] coordinator: an agent name is required".into());
        }
        if self.account.trim().is_empty() {
            return Err("[routing] account: the App installation's account is required".into());
        }
        if !(1..=168).contains(&self.escalate_after_h) {
            return Err("[routing] escalate_after_h: 1 to 168".into());
        }
        if !(1..=168).contains(&self.escalate_main_after_h) {
            return Err("[routing] escalate_main_after_h: 1 to 168".into());
        }
        if !(1..=48).contains(&self.stuck_queue_h) {
            return Err("[routing] stuck_queue_h: 1 to 48".into());
        }
        Ok(())
    }
}

/// One red workflow and what was sent about it.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Entry {
    pub repo: String,
    pub workflow: String,
    /// `main` or `schedule`.
    pub kind: String,
    /// The latest failed run.
    pub run: u64,
    /// When the workflow went red (the first failed run's finish).
    pub since: i64,
    /// The owner's notice was written.
    #[serde(default)]
    pub notified: bool,
    /// The owner answered (`claimed` or `fix-pr`), or a fix PR names the run.
    #[serde(default)]
    pub answered: Option<String>,
    /// The fix PR, from an ack or the search.
    #[serde(default)]
    pub fix_pr: Option<u64>,
    /// `not-ours` with this reason code.
    #[serde(default)]
    pub not_ours: Option<String>,
    /// The last escalation.
    #[serde(default)]
    pub escalated_at: Option<i64>,
    /// When the fix-PR search last ran.
    #[serde(default)]
    pub searched_at: Option<i64>,
    /// When the owner's notice was written.
    #[serde(default)]
    pub notified_at: Option<i64>,
    /// The first error line without its numbers (REQ-ROUTE-010).
    #[serde(default)]
    pub cause: Option<String>,
    /// Escalated together with the entry of this run.
    #[serde(default)]
    pub group: Option<u64>,
}

impl Entry {
    pub fn key(&self) -> String {
        key(&self.repo, &self.workflow, &self.kind)
    }
    pub fn url(&self, org: &str) -> String {
        format!(
            "https://github.com/{org}/{}/actions/runs/{}",
            self.repo, self.run
        )
    }
}

fn key(repo: &str, workflow: &str, kind: &str) -> String {
    format!("{repo}\u{1f}{workflow}\u{1f}{kind}")
}

/// Every red workflow, by key.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct State {
    pub entries: BTreeMap<String, Entry>,
    /// Flake rate per repository (REQ-FLAKE-001).
    #[serde(default)]
    pub flake: flaky::FlakeState,
    /// Branches of runs whose ledger record has none (REQ-ROUTE-008).
    #[serde(default)]
    pub branches: place::Branches,
    /// Workflows whose verdict stays unknown (REQ-ROUTE-009).
    #[serde(default)]
    pub gap: place::Gap,
    /// The daily planted red run (REQ-ROUTE-011).
    #[serde(default)]
    pub check: place::Check,
}

/// How long a red run waits for an answer before it escalates, in seconds.
/// A red main counts from the notice to its agent, so the agent is first.
#[derive(Debug, Clone, Copy)]
pub struct After {
    pub main: i64,
    pub schedule: i64,
}

impl From<i64> for After {
    fn from(s: i64) -> After {
        After {
            main: s,
            schedule: s,
        }
    }
}

impl State {
    pub fn load(path: &std::path::Path) -> State {
        std::fs::read(path)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }
}

/// The state the views and `/api/ci-red` read.
pub type Shared = Arc<Mutex<State>>;

/// An owner's answer, checked.
#[derive(Debug, Clone, PartialEq)]
pub enum Ack {
    Claimed,
    FixPr(u64),
    NotOurs(String),
}

/// A repository name without its owner: GitHub's characters, not `.` or `..`.
pub(crate) fn repo_name(s: &str) -> bool {
    (1..=100).contains(&s.len())
        && s != "."
        && s != ".."
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}

/// A `ci-red-ack.v1` row's content, checked: the repository, the workflow,
/// and the answer. Anything else is refused (and ignored by the step).
pub fn parse_ack(v: &Value) -> Option<(String, String, Ack)> {
    if v["schema_version"].as_u64() != Some(1) {
        return None;
    }
    let repo = v["repo"].as_str().filter(|s| repo_name(s))?;
    let workflow = v["workflow"]
        .as_str()
        .filter(|s| !s.is_empty() && s.len() <= 200)?;
    let ack = match v["action"].as_str()? {
        "claimed" => Ack::Claimed,
        "fix-pr" => Ack::FixPr(v["pr"].as_u64().filter(|n| *n > 0)?),
        "not-ours" => {
            let r = v["reason"].as_str().filter(|r| REASONS.contains(r))?;
            Ack::NotOurs(r.to_string())
        }
        _ => return None,
    };
    Some((repo.to_string(), workflow.to_string(), ack))
}

/// What one step decided to send.
#[derive(Debug, Clone, PartialEq)]
pub enum Out {
    /// A `ci-red.v1` notice to the owning agent (its row id).
    Notify { agent: String, key: String },
    /// An escalation to the coordinator, with why.
    Escalate { key: String, why: &'static str },
}

/// One step: bring the state up to the red workflows now, apply the owners'
/// acks (each `(owner agent id, ack row content, captured unix seconds)`),
/// and decide the notices and escalations. `owners` maps a repository to its
/// agent's row id; an ack counts only from the repository's own agent and
/// only when written after the workflow went red.
pub fn step(
    state: &mut State,
    red: &[crate::briefing::RedRun],
    owners: &BTreeMap<String, String>,
    acks: &[(String, Value, i64)],
    after: impl Into<After>,
    now: i64,
) -> Vec<Out> {
    let after = after.into();
    // fixed: no longer red
    let red_keys: BTreeSet<String> = red
        .iter()
        .map(|r| key(&r.repo, &r.workflow, &r.kind))
        .collect();
    state.entries.retain(|k, _| red_keys.contains(k));
    for r in red {
        let e = state
            .entries
            .entry(key(&r.repo, &r.workflow, &r.kind))
            .or_insert_with(|| Entry {
                repo: r.repo.clone(),
                workflow: r.workflow.clone(),
                kind: r.kind.clone(),
                run: r.run,
                since: r.at,
                ..Default::default()
            });
        e.run = r.run;
    }
    for (agent, content, at) in acks {
        let Some((repo, workflow, ack)) = parse_ack(content) else {
            continue;
        };
        if owners.get(&repo) != Some(agent) {
            continue;
        }
        for e in state
            .entries
            .values_mut()
            .filter(|e| e.repo == repo && e.workflow == workflow && *at >= e.since)
        {
            match &ack {
                Ack::Claimed => e.answered = Some("claimed".into()),
                Ack::FixPr(n) => {
                    e.answered = Some("fix-pr".into());
                    e.fix_pr = Some(*n);
                }
                Ack::NotOurs(r) => e.not_ours = Some(r.clone()),
            }
        }
    }
    let mut out = vec![];
    for (k, e) in state.entries.iter_mut() {
        let owner = owners.get(&e.repo);
        if let (Some(a), false) = (owner, e.notified) {
            out.push(Out::Notify {
                agent: a.clone(),
                key: k.clone(),
            });
            e.notified = true;
            e.notified_at = Some(now);
        }
        let (from, wait) = if e.kind == "main" {
            (e.notified_at.unwrap_or(e.since), after.main)
        } else {
            (e.since, after.schedule)
        };
        let why = if owner.is_none() {
            Some("no agent owns the repository")
        } else if e.not_ours.is_some() {
            Some("the owner answered not-ours")
        } else if e.answered.is_none() && now - from >= wait {
            Some("unanswered")
        } else {
            None
        };
        if let Some(why) = why {
            if e.escalated_at.is_none_or(|t| now - t >= DAY_S) {
                e.escalated_at = Some(now);
                out.push(Out::Escalate {
                    key: k.clone(),
                    why,
                });
            }
        }
    }
    out
}

/// Log each contested repository with the agent row ids that contest it, once
/// per change of the set, not on every routing pass and inbox read: the same
/// warning 27 times in 13 hours named no row and so told nobody which to fix.
fn warn_contested(now: BTreeMap<String, Vec<String>>) {
    static LAST: std::sync::Mutex<BTreeMap<String, Vec<String>>> =
        std::sync::Mutex::new(BTreeMap::new());
    let Ok(mut last) = LAST.lock() else {
        return;
    };
    for (repo, ids) in &now {
        if last.get(repo) != Some(ids) {
            tracing::warn!(repo = %repo, agents = ids.len(), ids = %ids.join(","), "routing: several agents claim the repository; none owns it");
        }
    }
    *last = now;
}

/// The repository's owning agent: the agent whose `repo` is it, else the one
/// named after it. Returns repository -> agent row id.
///
/// An agent sets its own `repo` at registration, so a claim counts only for
/// a repository of `org` (`<org>/<name>` or a bare name), and a repository
/// that two agents claim, or that one claims while another is named after
/// it, has no owner: its red runs escalate to the
/// coordinator, and no agent can quietly take another one's.
pub fn owners(agents: &[crate::agent::Agent], org: &str) -> BTreeMap<String, String> {
    let mut claims: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for a in agents {
        let Some(r) = a.repo.as_deref().map(str::trim) else {
            continue;
        };
        let name = match r.split_once('/') {
            Some((o, n)) if o.eq_ignore_ascii_case(org) => n,
            Some(_) => continue,
            None => r,
        };
        if name.is_empty() || name.contains('/') {
            continue;
        }
        let ids = claims.entry(name.to_string()).or_default();
        if !ids.contains(&a.id) {
            ids.push(a.id.clone());
        }
    }
    // an agent named after a claimed repository contests the claim
    for a in agents {
        if let Some(ids) = claims.get_mut(&a.name) {
            if !ids.contains(&a.id) {
                ids.push(a.id.clone());
            }
        }
    }
    let mut out = BTreeMap::new();
    let mut contested = BTreeMap::new();
    for (repo, ids) in &claims {
        if let [id] = ids.as_slice() {
            out.insert(repo.clone(), id.clone());
        } else {
            let mut ids = ids.clone();
            ids.sort();
            contested.insert(repo.clone(), ids);
        }
    }
    warn_contested(contested);
    for a in agents {
        if !claims.contains_key(&a.name) {
            out.entry(a.name.clone()).or_insert_with(|| a.id.clone());
        }
    }
    out
}

/// Whether a PR's author may answer a red run for its repository: the
/// repository's owner, an organisation member or a collaborator. Anyone can
/// open a PR on a public repository, and a PR that names the run must not
/// silence its escalation.
pub fn trusted_author(pr: &Value) -> bool {
    matches!(
        pr["author_association"].as_str(),
        Some("OWNER" | "MEMBER" | "COLLABORATOR")
    )
}

/// The failing jobs of a run's job listing (GitHub's `jobs` array): each
/// job's name, its first failed step's name, and its id.
pub fn failing_jobs(jobs: &Value) -> Vec<(String, String, u64)> {
    jobs.as_array()
        .map(|a| {
            a.iter()
                .filter(|j| j["conclusion"] == "failure" || j["conclusion"] == "timed_out")
                .filter_map(|j| {
                    let step = j["steps"]
                        .as_array()
                        .and_then(|s| {
                            s.iter().find(|st| {
                                st["conclusion"] == "failure" || st["conclusion"] == "timed_out"
                            })
                        })
                        .and_then(|st| st["name"].as_str())
                        .unwrap_or("")
                        .to_string();
                    Some((clean(j["name"].as_str()?), clean(&step), j["id"].as_u64()?))
                })
                .take(MAX_JOBS)
                .collect()
        })
        .unwrap_or_default()
}

/// Control characters out, cut to [`MAX_ERROR_CHARS`].
fn clean(s: &str) -> String {
    s.chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .take(MAX_ERROR_CHARS)
        .collect::<String>()
        .trim()
        .to_string()
}

/// The generic annotation GitHub adds to every failed step.
fn generic(m: &str) -> bool {
    let m = m.trim();
    m.strip_prefix("Process completed with exit code ")
        .map(|r| r.trim_end_matches('.').bytes().all(|b| b.is_ascii_digit()))
        .unwrap_or(false)
}

/// The real error lines of a check run's annotations (GitHub's array): the
/// `failure` level, without the generic exit-code line. An annotation exists
/// only for an error the runner raised, never for echoed script text.
pub fn errors_from_annotations(annotations: &Value) -> Vec<String> {
    annotations
        .as_array()
        .map(|a| {
            a.iter()
                .filter(|x| x["annotation_level"] == "failure")
                .filter_map(|x| x["message"].as_str())
                .filter(|m| !generic(m))
                .map(|m| clean(m.lines().next().unwrap_or("")))
                .filter(|m| !m.is_empty())
                .take(MAX_ERRORS)
                .collect()
        })
        .unwrap_or_default()
}

/// A job log line's timestamp prefix: `2026-12-01T20:00:00.1234567Z `.
fn after_timestamp(line: &str) -> Option<&str> {
    let (ts, rest) = line.split_once(' ')?;
    let ok = ts.len() >= 20
        && ts.ends_with('Z')
        && ts.as_bytes()[4] == b'-'
        && ts.as_bytes()[10] == b'T'
        && ts[..4].bytes().all(|b| b.is_ascii_digit());
    ok.then_some(rest)
}

/// The real error lines of a job log: a line whose text, right after the
/// timestamp, starts with `##[error]`, outside a `##[group]Run` block (the
/// block where the runner prints the step's script, so a script that contains
/// the marker is never taken for an error). The generic exit-code line is
/// dropped.
pub fn errors_from_log(log: &str) -> Vec<String> {
    let mut out = vec![];
    let mut in_script = false;
    for line in log.lines() {
        let Some(text) = after_timestamp(line.trim_end_matches('\r')) else {
            continue;
        };
        if text.starts_with("##[group]Run ") {
            in_script = true;
            continue;
        }
        if text.starts_with("##[endgroup]") {
            in_script = false;
            continue;
        }
        if in_script {
            continue;
        }
        if let Some(e) = text.strip_prefix("##[error]") {
            if !generic(e) {
                let e = clean(e);
                if !e.is_empty() {
                    out.push(e);
                }
            }
        }
        if out.len() >= MAX_ERRORS {
            break;
        }
    }
    out
}

/// What a notice says about a run's jobs: (job, step) and the error lines.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Detail {
    pub sha: String,
    pub jobs: Vec<(String, String)>,
    pub errors: Vec<String>,
}

/// The `ci-red.v1` row's content.
pub fn notice(e: &Entry, org: &str, d: &Detail, escalated: Option<&str>) -> Value {
    let mut v = json!({
        "schema_version": 1,
        "repo": e.repo,
        "workflow": e.workflow,
        "kind": e.kind,
        "run_id": e.run,
        "url": e.url(org),
        "since": chrono::DateTime::from_timestamp(e.since, 0)
            .map(|t| t.to_rfc3339_opts(chrono::SecondsFormat::Secs, true))
            .unwrap_or_default(),
        "jobs": d.jobs.iter().map(|(j, s)| json!({"job": j, "step": s})).collect::<Vec<_>>(),
        "errors": d.errors,
        "escalated": escalated.is_some(),
    });
    if !d.sha.is_empty() {
        v["sha"] = Value::from(d.sha.clone());
    }
    if let Some(why) = escalated {
        v["why"] = Value::from(why);
        if let Some(r) = &e.not_ours {
            v["reason"] = Value::from(r.clone());
        }
    }
    v
}

/// What `/api/ci-red` and the views show: ids, links and times, never error
/// text.
pub fn public_view(s: &State, org: &str) -> Vec<Value> {
    s.entries
        .values()
        .map(|e| {
            json!({
                "repo": e.repo,
                "workflow": e.workflow,
                "kind": e.kind,
                "run_id": e.run,
                "url": e.url(org),
                "since": e.since,
                "notified": e.notified,
                "answered": e.answered,
                "fix_pr": e.fix_pr,
                "not_ours": e.not_ours,
                "escalated_at": e.escalated_at,
            })
        })
        .collect()
}

fn rfc3339(s: &str) -> Option<i64> {
    chrono::DateTime::parse_from_rfc3339(s)
        .ok()
        .map(|t| t.timestamp())
}

/// `needle` in `hay`, not followed by a digit (`run 42` is not in `run 421`).
fn has_token(hay: &str, needle: &str) -> bool {
    hay.match_indices(needle).any(|(i, _)| {
        !hay[i + needle.len()..]
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_digit())
    })
}

/// Whether a PR (GitHub's search item) names the run: its body holds the
/// run's URL path or `run <id>`, and it was opened after the workflow went
/// red.
pub fn names_run(pr: &Value, run: u64, since: i64) -> bool {
    let body = pr["body"].as_str().unwrap_or("");
    let created = pr["created_at"]
        .as_str()
        .and_then(rfc3339)
        .unwrap_or(i64::MIN);
    created >= since
        && [format!("/actions/runs/{run}"), format!("run {run}")]
            .iter()
            .any(|needle| has_token(body, needle))
}

/// The inbox id of a red workflow: its latest failed run.
pub fn inbox_id(e: &Entry) -> String {
    format!("ci-red-{}", e.run)
}

/// What an inbox request without `kinds` gets: the kinds a client up to
/// v1.6.85 can draw. A newer kind goes only to a client that names it.
pub const UNNAMED_KINDS: [&str; 3] = ["ci-red.v1", "flake-report.v1", stuck::KIND];

/// The kinds `warte agent inbox` knows in this release.
pub const INBOX_KINDS: [&str; 4] = [
    "ci-red.v1",
    "flake-report.v1",
    stuck::KIND,
    crate::daynote::INBOX_KIND,
];

/// One agent's open items (REQ-ROUTE-005): the red workflows of the
/// repositories it owns that are not answered or fixed, newest red first,
/// each with the newest `ci-red.v1` row written to it for that workflow
/// (`rows`: the agent's own rows). `mine` is the agent's row ids.
pub fn inbox(
    s: &State,
    owners: &BTreeMap<String, String>,
    mine: &BTreeSet<String>,
    rows: &[Value],
    now: i64,
) -> Vec<Value> {
    let mut items: Vec<&Entry> = s
        .entries
        .values()
        .filter(|e| owners.get(&e.repo).is_some_and(|a| mine.contains(a)))
        .filter(|e| e.notified && e.answered.is_none() && e.not_ours.is_none())
        .collect();
    items.sort_by(|a, b| b.since.cmp(&a.since).then(a.repo.cmp(&b.repo)));
    items
        .into_iter()
        .map(|e| {
            let row = rows.iter().find(|r| {
                r["repo"] == e.repo.as_str()
                    && r["workflow"] == e.workflow.as_str()
                    && r["kind"] == e.kind.as_str()
            });
            json!({
                "kind": "ci-red.v1",
                "id": inbox_id(e),
                "repo": e.repo,
                "workflow": e.workflow,
                "red_kind": e.kind,
                "url": row.and_then(|r| r["url"].as_str()).unwrap_or(""),
                "jobs": row.map(|r| r["jobs"].clone()).unwrap_or(json!([])),
                "errors": row.map(|r| r["errors"].clone()).unwrap_or(json!([])),
                "since": e.since,
                "age_s": (now - e.since).max(0),
                "escalated": e.escalated_at.is_some(),
            })
        })
        .collect()
}

/// An ack from `warte agent ack` (REQ-ROUTE-005): the item must be an open
/// red workflow of a repository the agent owns. Returns the agent row to
/// write to and the `ci-red-ack.v1` content.
pub fn ack_for(
    s: &State,
    owners: &BTreeMap<String, String>,
    mine: &BTreeSet<String>,
    id: &str,
    action: &str,
    arg: Option<&str>,
) -> Result<(String, Value), String> {
    let e = s
        .entries
        .values()
        .find(|e| inbox_id(e) == id)
        .ok_or_else(|| "id: no open red run with this id".to_string())?;
    let agent = owners
        .get(&e.repo)
        .filter(|a| mine.contains(*a))
        .ok_or_else(|| "id: the repository is not this agent's".to_string())?;
    let mut v =
        json!({"schema_version": 1, "repo": e.repo, "workflow": e.workflow, "action": action});
    match (action, arg) {
        ("claimed", None) => {}
        ("fix-pr", Some(n)) => {
            v["pr"] = Value::from(
                n.parse::<u64>()
                    .map_err(|_| "fix-pr: a PR number".to_string())?,
            )
        }
        ("not-ours", Some(r)) => v["reason"] = Value::from(r),
        _ => {
            return Err(format!(
                "action: claimed, fix-pr <n>, or not-ours <{}>",
                REASONS.join("|")
            ))
        }
    }
    parse_ack(&v).ok_or_else(|| {
        format!(
            "not-ours: one of {}; fix-pr: a number above 0",
            REASONS.join(", ")
        )
    })?;
    Ok((agent.clone(), v))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::briefing::RedRun;

    fn red(repo: &str, wf: &str, kind: &str, run: u64, at: i64) -> RedRun {
        RedRun {
            repo: repo.into(),
            workflow: wf.into(),
            kind: kind.into(),
            run,
            at,
        }
    }

    fn owners1() -> BTreeMap<String, String> {
        [("jig".to_string(), "agent-jig".to_string())].into()
    }

    const H: i64 = 3600;

    // rivet: verifies REQ-ROUTE-001
    #[test]
    fn a_new_red_run_is_routed_to_its_owner_once() {
        let mut s = State::default();
        let r = [red("jig", "CI", "main", 7, 1000)];
        let out = step(&mut s, &r, &owners1(), &[], 24 * H, 1000 + 60);
        assert_eq!(
            out,
            vec![Out::Notify {
                agent: "agent-jig".into(),
                key: key("jig", "CI", "main")
            }]
        );
        // the next pass, and a later failed run of the same red workflow: no repeat
        let r2 = [red("jig", "CI", "main", 8, 2000)];
        assert!(step(&mut s, &r, &owners1(), &[], 24 * H, 1000 + 120).is_empty());
        assert!(step(&mut s, &r2, &owners1(), &[], 24 * H, 2100).is_empty());
        assert_eq!(s.entries[&key("jig", "CI", "main")].run, 8);
        assert_eq!(s.entries[&key("jig", "CI", "main")].since, 1000);
        // fixed: gone, and red again is a new red state routed again
        assert!(step(&mut s, &[], &owners1(), &[], 24 * H, 3000).is_empty());
        assert!(s.entries.is_empty());
        let out = step(&mut s, &r2, &owners1(), &[], 24 * H, 4000);
        assert_eq!(out.len(), 1);
    }

    // rivet: verifies REQ-ROUTE-003
    #[test]
    fn an_unanswered_red_run_escalates_after_a_day_and_at_most_daily() {
        let mut s = State::default();
        let r = [red("jig", "CI", "schedule", 7, 0)];
        step(&mut s, &r, &owners1(), &[], 24 * H, 60);
        assert!(step(&mut s, &r, &owners1(), &[], 24 * H, 24 * H - 1).is_empty());
        let out = step(&mut s, &r, &owners1(), &[], 24 * H, 24 * H + 300);
        assert_eq!(
            out,
            vec![Out::Escalate {
                key: key("jig", "CI", "schedule"),
                why: "unanswered"
            }]
        );
        // not again within the day, again after it
        assert!(step(&mut s, &r, &owners1(), &[], 24 * H, 40 * H).is_empty());
        assert_eq!(
            step(&mut s, &r, &owners1(), &[], 24 * H, 48 * H + 300).len(),
            1
        );
    }

    // rivet: verifies REQ-ROUTE-003
    #[test]
    fn an_answer_from_the_owner_stops_the_escalation_and_others_do_not() {
        let ack = |action: Value| {
            let mut v = json!({"schema_version": 1, "repo": "jig", "workflow": "CI"});
            for (k, x) in action.as_object().unwrap() {
                v[k] = x.clone();
            }
            v
        };
        for a in [
            json!({"action": "claimed"}),
            json!({"action": "fix-pr", "pr": 47}),
        ] {
            let mut s = State::default();
            let r = [red("jig", "CI", "main", 7, 0)];
            step(&mut s, &r, &owners1(), &[], 24 * H, 60);
            // another agent's ack does not count
            let foreign = [("agent-other".to_string(), ack(a.clone()), 120)];
            assert_eq!(
                step(&mut s, &r, &owners1(), &foreign, 24 * H, 25 * H).len(),
                1
            );
            let mut s = State::default();
            step(&mut s, &r, &owners1(), &[], 24 * H, 60);
            let own = [("agent-jig".to_string(), ack(a), 120)];
            assert!(step(&mut s, &r, &owners1(), &own, 24 * H, 25 * H).is_empty());
        }
        // an ack written before the workflow went red is an old answer
        let mut s = State::default();
        let r = [red("jig", "CI", "main", 7, 1000)];
        let old = [(
            "agent-jig".to_string(),
            ack(json!({"action": "claimed"})),
            500,
        )];
        // found late: the agent is told first and has its time (REQ-ROUTE-010)
        let t0 = 1000 + 25 * H;
        let out = step(&mut s, &r, &owners1(), &old, 24 * H, t0);
        assert!(matches!(&out[..], [Out::Notify { .. }]), "{out:?}");
        let out = step(&mut s, &r, &owners1(), &old, 24 * H, t0 + 24 * H);
        assert!(matches!(&out[..], [Out::Escalate { .. }]), "{out:?}");
    }

    // rivet: verifies REQ-ROUTE-003
    #[test]
    fn not_ours_with_a_reason_escalates_at_once_and_without_one_is_refused() {
        let r = [red("jig", "CI", "main", 7, 0)];
        let mut s = State::default();
        step(&mut s, &r, &owners1(), &[], 24 * H, 60);
        let a = json!({"schema_version": 1, "repo": "jig", "workflow": "CI", "action": "not-ours", "reason": "infra"});
        let out = step(
            &mut s,
            &r,
            &owners1(),
            &[("agent-jig".into(), a, 120)],
            24 * H,
            180,
        );
        assert_eq!(
            out,
            vec![Out::Escalate {
                key: key("jig", "CI", "main"),
                why: "the owner answered not-ours"
            }]
        );
        for bad in [
            json!({"schema_version": 1, "repo": "jig", "workflow": "CI", "action": "not-ours"}),
            json!({"schema_version": 1, "repo": "jig", "workflow": "CI", "action": "not-ours", "reason": "because"}),
            json!({"schema_version": 1, "repo": "jig", "workflow": "CI", "action": "fix-pr"}),
            json!({"schema_version": 2, "repo": "jig", "workflow": "CI", "action": "claimed"}),
            json!({"schema_version": 1, "repo": "../x", "workflow": "CI", "action": "claimed"}),
        ] {
            assert!(parse_ack(&bad).is_none(), "{bad}");
        }
    }

    // rivet: verifies REQ-ROUTE-003
    #[test]
    fn a_repository_without_an_agent_escalates_at_once() {
        let mut s = State::default();
        let r = [red("orphan", "CI", "schedule", 7, 0)];
        let out = step(&mut s, &r, &owners1(), &[], 24 * H, 60);
        assert_eq!(
            out,
            vec![Out::Escalate {
                key: key("orphan", "CI", "schedule"),
                why: "no agent owns the repository"
            }]
        );
    }

    // rivet: verifies REQ-ROUTE-002
    #[test]
    fn only_raised_errors_are_taken_never_echoed_script_text() {
        let log = "\
2026-12-01T20:00:00.0000000Z ##[group]Run set -e
2026-12-01T20:00:00.0000001Z set -e
2026-12-01T20:00:00.0000002Z echo \"##[error]this is script text\"
2026-12-01T20:00:00.0000003Z ##[error]heredoc line in the script
2026-12-01T20:00:00.0000004Z ##[endgroup]
2026-12-01T20:00:01.0000000Z compiling
2026-12-01T20:00:02.0000000Z   ##[error]indented, not a command
2026-12-01T20:00:03.0000000Z ##[error]test kiln::wasm::flaky failed
##[error]no timestamp
2026-12-01T20:00:04.0000000Z ##[error]Process completed with exit code 101.
";
        assert_eq!(
            errors_from_log(log),
            vec!["test kiln::wasm::flaky failed".to_string()]
        );
        let ann = json!([
            {"annotation_level": "failure", "message": "Process completed with exit code 1."},
            {"annotation_level": "warning", "message": "Node 16 is deprecated"},
            {"annotation_level": "failure", "message": "assertion failed: left == right\nmore"},
        ]);
        assert_eq!(
            errors_from_annotations(&ann),
            vec!["assertion failed: left == right".to_string()]
        );
    }

    // rivet: verifies REQ-ROUTE-002
    #[test]
    fn error_lines_are_bounded_and_cleaned() {
        let mut log = String::new();
        for i in 0..30 {
            log.push_str(&format!(
                "2026-12-01T20:00:00.0000000Z ##[error]e{i} {}\x1b[31m\n",
                "x".repeat(400)
            ));
        }
        let e = errors_from_log(&log);
        assert_eq!(e.len(), MAX_ERRORS);
        assert!(e.iter().all(|l| l.chars().count() <= MAX_ERROR_CHARS));
        assert!(e.iter().all(|l| !l.chars().any(char::is_control)));
    }

    #[test]
    fn failing_jobs_name_the_failed_step() {
        let jobs = json!([
            {"id": 1, "name": "build", "conclusion": "success", "steps": []},
            {"id": 2, "name": "test", "conclusion": "failure", "steps": [
                {"name": "checkout", "conclusion": "success"},
                {"name": "cargo test", "conclusion": "failure"},
                {"name": "upload", "conclusion": "skipped"}
            ]},
        ]);
        assert_eq!(
            failing_jobs(&jobs),
            vec![("test".to_string(), "cargo test".to_string(), 2)]
        );
    }

    #[test]
    fn a_pr_names_the_run_by_link_or_id_after_it_went_red() {
        let pr = |body: &str, created: &str| json!({"body": body, "created_at": created});
        let t = rfc3339("2026-12-01T10:00:00Z").unwrap();
        assert!(names_run(
            &pr(
                "fixes https://github.com/o/r/actions/runs/42",
                "2026-12-01T11:00:00Z"
            ),
            42,
            t
        ));
        assert!(names_run(
            &pr("fixes run 42", "2026-12-01T11:00:00Z"),
            42,
            t
        ));
        assert!(!names_run(
            &pr("fixes run 421", "2026-12-01T11:00:00Z"),
            42,
            t
        ));
        assert!(!names_run(
            &pr("see /actions/runs/4200", "2026-12-01T11:00:00Z"),
            42,
            t
        ));
        assert!(!names_run(
            &pr("fixes run 42", "2026-12-01T09:00:00Z"),
            42,
            t
        ));
        assert!(!names_run(&pr("unrelated", "2026-12-01T11:00:00Z"), 42, t));
    }

    #[test]
    fn the_public_view_carries_no_error_text() {
        let mut s = State::default();
        step(
            &mut s,
            &[red("jig", "CI", "main", 7, 0)],
            &owners1(),
            &[],
            24 * H,
            60,
        );
        let v = serde_json::to_string(&public_view(&s, "example-org")).unwrap();
        assert!(!v.contains("errors") && !v.contains("step"));
        assert!(v.contains("https://github.com/example-org/jig/actions/runs/7"));
    }

    #[test]
    fn the_config_names_its_fields() {
        let mut c = RoutingConfig {
            coordinator: "coord".into(),
            escalate_after_h: 24,
            escalate_main_after_h: 1,
            account: "example-org".into(),
            stuck_queue_h: 3,
        };
        assert!(c.check().is_ok());
        c.escalate_after_h = 0;
        assert!(c.check().unwrap_err().contains("escalate_after_h"));
        c.escalate_after_h = 24;
        c.stuck_queue_h = 49;
        assert!(c.check().unwrap_err().contains("stuck_queue_h"));
        c.stuck_queue_h = 3;
        c.coordinator = " ".into();
        assert!(c.check().unwrap_err().contains("coordinator"));
    }

    // rivet: verifies REQ-ROUTE-005
    #[test]
    fn the_inbox_lists_only_the_agents_open_red_runs_and_acks_only_its_own() {
        let mut s = State::default();
        let owners: BTreeMap<String, String> = [
            ("jig".to_string(), "row-jig".to_string()),
            ("kiln".to_string(), "row-kiln".to_string()),
        ]
        .into();
        let r = [
            red("jig", "CI", "main", 7, 100),
            red("jig", "Nightly", "schedule", 8, 200),
            red("kiln", "CI", "main", 9, 300),
        ];
        step(&mut s, &r, &owners, &[], 24 * H, 400);
        let mine: BTreeSet<String> = ["row-jig".to_string()].into();
        let rows = vec![json!({"repo": "jig", "workflow": "CI", "kind": "main",
            "url": "https://github.com/example-org/jig/actions/runs/7",
            "jobs": [{"job": "test", "step": "cargo test"}], "errors": ["boom"]})];
        let items = inbox(&s, &owners, &mine, &rows, 1000);
        let ids: Vec<&str> = items.iter().map(|i| i["id"].as_str().unwrap()).collect();
        assert_eq!(
            ids,
            ["ci-red-8", "ci-red-7"],
            "newest red first, kiln is not mine"
        );
        assert_eq!(items[1]["errors"], json!(["boom"]));
        assert_eq!(items[1]["age_s"], 900);
        // an ack for my item is written to my row; another agent's or an unknown id is refused
        let (row, v) = ack_for(&s, &owners, &mine, "ci-red-7", "fix-pr", Some("47")).unwrap();
        assert_eq!(row, "row-jig");
        assert_eq!(
            parse_ack(&v),
            Some(("jig".into(), "CI".into(), Ack::FixPr(47)))
        );
        assert!(ack_for(&s, &owners, &mine, "ci-red-9", "claimed", None).is_err());
        assert!(ack_for(&s, &owners, &mine, "ci-red-1", "claimed", None).is_err());
        assert!(ack_for(&s, &owners, &mine, "ci-red-7", "not-ours", Some("because")).is_err());
        assert!(ack_for(&s, &owners, &mine, "ci-red-7", "fix-pr", Some("x")).is_err());
        assert!(ack_for(&s, &owners, &mine, "ci-red-7", "claimed", Some("x")).is_err());
        // once acked, the item leaves the inbox
        let acks = [("row-jig".to_string(), v, 1000)];
        step(&mut s, &r, &owners, &acks, 24 * H, 1100);
        let items = inbox(&s, &owners, &mine, &rows, 1200);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0]["id"], "ci-red-8");
    }

    fn agent(id: &str, name: &str, repo: Option<&str>) -> crate::agent::Agent {
        let t = chrono::Utc::now();
        crate::agent::Agent {
            id: id.into(),
            name: name.into(),
            repo: repo.map(Into::into),
            identity_type: "token".into(),
            cert_expires_at: None,
            access_rights: vec![],
            last_heartbeat: None,
            health_status: crate::agent::HealthStatus::Unknown,
            instance_id: "i".into(),
            created_at: t,
            updated_at: t,
        }
    }

    // rivet: verifies REQ-ROUTE-001
    #[test]
    fn a_repository_claim_counts_only_inside_the_org_and_only_when_alone() {
        let o = owners(
            &[
                agent("a-jig", "jig", Some("example-org/jig")),
                agent("a-kit", "kit", Some("kit")),
                agent("a-far", "far", Some("other-org/far")),
                agent("a-ext", "ext", Some("other-org/web")),
                agent("a-x", "x", Some("example-org/both")),
                agent("a-y", "y", Some("both")),
                agent("a-steal", "steal", Some("example-org/loom")),
                agent("a-loom", "loom", None),
                agent("a-deep", "deep", Some("example-org/a/b")),
            ],
            "example-org",
        );
        assert_eq!(o.get("jig").map(String::as_str), Some("a-jig"));
        assert_eq!(o.get("kit").map(String::as_str), Some("a-kit"));
        // a repository of another org is not claimed; the agent keeps its name
        assert!(!o.contains_key("other-org/far"));
        assert_eq!(o.get("far").map(String::as_str), Some("a-far"));
        assert!(!o.contains_key("web"));
        // two claims: nobody owns it, so it escalates
        assert!(!o.contains_key("both"));
        // a claim on a repository named after another agent is ambiguous too
        assert!(!o.contains_key("loom"));
        assert!(!o.contains_key("a/b"));
    }

    // rivet: verifies REQ-ROUTE-003
    #[test]
    fn only_a_member_or_collaborator_pr_answers_a_red_run() {
        for (assoc, ok) in [
            ("OWNER", true),
            ("MEMBER", true),
            ("COLLABORATOR", true),
            ("CONTRIBUTOR", false),
            ("FIRST_TIME_CONTRIBUTOR", false),
            ("NONE", false),
        ] {
            assert_eq!(
                trusted_author(&json!({"author_association": assoc})),
                ok,
                "{assoc}"
            );
        }
        assert!(!trusted_author(&json!({"body": "run 42"})));
    }

    // rivet: verifies REQ-ROUTE-010
    #[test]
    fn a_red_main_escalates_an_hour_after_its_agent_was_told_a_schedule_after_a_day() {
        let after = || After {
            main: H,
            schedule: 24 * H,
        };
        let r = [
            red("jig", "CI", "main", 1, 0),
            red("jig", "Nightly", "schedule", 2, 0),
        ];
        let mut s = State::default();
        // seen three hours late: the agent still has its hour
        let t0 = 3 * H;
        let out = step(&mut s, &r, &owners1(), &[], after(), t0);
        assert!(
            out.iter().all(|o| matches!(o, Out::Notify { .. })),
            "{out:?}"
        );
        assert!(step(&mut s, &r, &owners1(), &[], after(), t0 + H - 1).is_empty());
        let out = step(&mut s, &r, &owners1(), &[], after(), t0 + H);
        assert_eq!(out.len(), 1, "{out:?}");
        assert!(matches!(&out[0], Out::Escalate { key, .. } if key.contains("CI")));
        let out = step(&mut s, &r, &owners1(), &[], after(), 24 * H);
        assert!(matches!(&out[..], [Out::Escalate { key, .. }] if key.contains("Nightly")));
    }
}
