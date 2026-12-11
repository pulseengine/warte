//! Adversarial review lanes (REQ-LANE-001..005, owner decision 2026-12-09,
//! `warte docs adversarial-lanes`, `warte.lanes.v1`).
//!
//! Every release candidate of a fleet repository gets one cold adversarial
//! review: a separate agent attacks the candidate commit and must execute
//! probes or mutants. warte schedules the lanes, keeps their findings and
//! blocks a release on an accepted high finding. It never runs an agent and
//! never holds a model credential: a deployment timer polls
//! `GET /api/lanes/pending` with a `lanes:run` token, as alert triage does.
//!
//! This module holds the configuration and the pure rules; [`store`] keeps
//! lanes and findings, [`scan`] finds candidates on GitHub, [`verify`] checks
//! the evidence of a fix, [`routes`] serves the API and [`client`] is
//! `warte agent findings`.

pub mod client;
pub mod kill;
pub mod routes;
pub mod scan;
pub mod store;
pub mod verify;
pub mod views;

use serde::{Deserialize, Serialize};

pub const SCHEMA: &str = "warte.lanes.v1";
/// A lane still running this long past `max_minutes` is capped by warte.
pub const GRACE_MIN: i64 = 5;

/// Text limits of a report, in characters.
pub const MAX_MODEL: usize = 100;
pub const MAX_CLASS: usize = 60;
pub const MAX_SUMMARY: usize = 200;
pub const MAX_REPRO: usize = 4000;
pub const MAX_TARGET: usize = 200;
pub const MAX_RESULT: usize = 500;
pub const MAX_TEST: usize = 200;
/// The most executions, findings and rechecks one report carries.
pub const MAX_EXECUTIONS: usize = 500;
pub const MAX_FINDINGS: usize = 50;
pub const MAX_RECHECKS: usize = 50;
/// The largest report body the route reads.
pub const MAX_BODY: usize = 1 << 20;

fn default_max_minutes() -> u32 {
    45
}
fn default_max_tokens() -> u64 {
    400_000
}
fn default_shadow_lanes() -> u32 {
    4
}
fn default_file_checks() -> u32 {
    60
}
fn default_interval() -> u64 {
    600
}

/// `[lanes]` in warte.toml. Without it there is no scan and the routes
/// answer 404.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LanesConfig {
    /// The accounts (organisations or users) whose open pull requests are
    /// scanned; each needs an installation of the `[github_app]`.
    pub accounts: Vec<String>,
    /// Repositories (owner/name) that never get a lane.
    #[serde(default)]
    pub skip: Vec<String>,
    #[serde(default = "default_max_minutes")]
    pub max_minutes: u32,
    #[serde(default = "default_max_tokens")]
    pub max_tokens: u64,
    /// Each repository's first lanes that end done or capped block nothing.
    #[serde(default = "default_shadow_lanes")]
    pub shadow_lanes: u32,
    /// Fleet-wide `GET /repos/{r}/pulls/{n}/files` calls per hour, at most.
    #[serde(default = "default_file_checks")]
    pub max_file_checks_per_hour: u32,
    /// Seconds between scans.
    #[serde(default = "default_interval")]
    pub interval_s: u64,
}

impl Default for LanesConfig {
    fn default() -> Self {
        LanesConfig {
            accounts: vec![],
            skip: vec![],
            max_minutes: default_max_minutes(),
            max_tokens: default_max_tokens(),
            shadow_lanes: default_shadow_lanes(),
            max_file_checks_per_hour: default_file_checks(),
            interval_s: default_interval(),
        }
    }
}

fn valid_account(a: &str) -> bool {
    !a.is_empty() && a.len() <= 39 && a.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

impl LanesConfig {
    /// An error names the field and the allowed range.
    pub fn check(&self) -> Result<(), String> {
        if self.accounts.is_empty() {
            return Err(
                "[lanes] accounts: at least one account whose pull requests are scanned".into(),
            );
        }
        if let Some(a) = self.accounts.iter().find(|a| !valid_account(a)) {
            return Err(format!(
                "[lanes] accounts: {a:?} is not a GitHub account name"
            ));
        }
        if let Some(s) = self.skip.iter().find(|s| !crate::ghtoken::valid_repo(s)) {
            return Err(format!("[lanes] skip: {s:?} is not owner/name"));
        }
        if !(1..=480).contains(&self.max_minutes) {
            return Err("[lanes] max_minutes: 1 to 480".into());
        }
        if !(1..=100_000_000).contains(&self.max_tokens) {
            return Err("[lanes] max_tokens: 1 to 100000000".into());
        }
        if self.shadow_lanes > 100 {
            return Err("[lanes] shadow_lanes: 0 to 100".into());
        }
        if !(1..=5000).contains(&self.max_file_checks_per_hour) {
            return Err("[lanes] max_file_checks_per_hour: 1 to 5000".into());
        }
        if !(60..=86_400).contains(&self.interval_s) {
            return Err("[lanes] interval_s: 60 to 86400".into());
        }
        Ok(())
    }

    /// Lowercase the accounts and skipped repositories, once, at startup.
    pub fn normalise(&mut self) {
        for a in self.accounts.iter_mut() {
            *a = a.to_ascii_lowercase();
        }
        for s in self.skip.iter_mut() {
            *s = norm_repo(s);
        }
    }

    /// `repo` must already be normalised ([`norm_repo`]).
    pub fn skips(&self, repo: &str) -> bool {
        self.skip.iter().any(|s| s == repo)
    }
}

// ---------- candidates ----------

/// One changed file of a pull request, as `GET /repos/{r}/pulls/{n}/files`
/// lists it. `patch` is missing for binary or very large changes.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct ChangedFile {
    pub filename: String,
    #[serde(default)]
    pub patch: Option<String>,
}

fn base_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// The quoted value of `key = "v"` at the start of `line` (no indentation
/// when `top` is set), else None.
fn toml_value<'a>(line: &'a str, key: &str, top: bool) -> Option<&'a str> {
    let l = if top { line } else { line.trim_start() };
    let rest = l.strip_prefix(key)?;
    let rest = rest.trim_start().strip_prefix('=')?.trim_start();
    let rest = rest.strip_prefix('"')?;
    let end = rest.find('"')?;
    Some(&rest[..end])
}

/// `"version": "v"` at the top level of a package.json: indented by at most
/// two spaces or one tab (npm writes two).
fn json_version(line: &str) -> Option<&str> {
    let ws = line.len() - line.trim_start().len();
    let indent = &line[..ws];
    if !(indent == "  " || indent == "\t" || indent == " ") {
        return None;
    }
    let rest = line.trim_start().strip_prefix("\"version\"")?;
    let rest = rest.trim_start().strip_prefix(':')?.trim_start();
    let rest = rest.strip_prefix('"')?;
    let end = rest.find('"')?;
    Some(&rest[..end])
}

/// A changed version in one TOML file's patch: a removed and an added
/// `version = "…"` line, both at the start of the line, under a section
/// header seen in the same hunk that is one of `sections`. A dependency's
/// version (`[dependencies]`, `[dependencies.x]`, an inline table) never is.
fn toml_bump(patch: &str, sections: &[&str]) -> bool {
    let mut section: Option<String> = None;
    let (mut old, mut new): (Vec<String>, Vec<String>) = (vec![], vec![]);
    for raw in patch.lines() {
        if raw.starts_with("@@") {
            section = None;
            continue;
        }
        let (sign, line) = match raw.chars().next() {
            Some(c @ ('+' | '-' | ' ')) => (c, &raw[1..]),
            _ => continue,
        };
        let t = line.trim();
        if t.starts_with('[') {
            section = Some(t.split('#').next().unwrap_or("").trim().to_string());
            continue;
        }
        if !section.as_deref().is_some_and(|s| sections.contains(&s)) {
            continue;
        }
        if let Some(v) = toml_value(line, "version", true) {
            match sign {
                '-' => old.push(v.to_string()),
                '+' => new.push(v.to_string()),
                _ => {}
            }
        }
    }
    !old.is_empty() && new.iter().any(|n| !old.contains(n))
}

fn json_bump(patch: &str) -> bool {
    let (mut old, mut new): (Vec<String>, Vec<String>) = (vec![], vec![]);
    for raw in patch.lines() {
        let (sign, line) = match raw.chars().next() {
            Some(c @ ('+' | '-')) if !raw.starts_with("+++") && !raw.starts_with("---") => {
                (c, &raw[1..])
            }
            _ => continue,
        };
        if let Some(v) = json_version(line) {
            if sign == '-' {
                old.push(v.to_string());
            } else {
                new.push(v.to_string());
            }
        }
    }
    !old.is_empty() && new.iter().any(|n| !old.contains(n))
}

/// The version inside `module(…)` in MODULE.bazel: a `version = "…"` line
/// after a `module(` line in the same hunk and before its closing `)`, or a
/// one-line `module(…, version = "…")`. `bazel_dep(…)` versions never count.
fn bazel_bump(patch: &str) -> bool {
    let mut in_module = false;
    let (mut old, mut new): (Vec<String>, Vec<String>) = (vec![], vec![]);
    for raw in patch.lines() {
        if raw.starts_with("@@") {
            in_module = false;
            continue;
        }
        let (sign, line) = match raw.chars().next() {
            Some(c @ ('+' | '-' | ' ')) => (c, &raw[1..]),
            _ => continue,
        };
        let t = line.trim();
        let mut value = None;
        if let Some(args) = t.strip_prefix("module(") {
            if let Some(i) = args.find("version") {
                value = toml_value(&args[i..], "version", true);
            }
            in_module = !t.ends_with(')');
        } else if in_module {
            if t.starts_with(')') {
                in_module = false;
            } else {
                value = toml_value(t, "version", true);
            }
        } else if !t.is_empty() && !t.starts_with('#') && t.contains('(') {
            in_module = false;
        }
        if let Some(v) = value {
            match sign {
                '-' => old.push(v.to_string()),
                '+' => new.push(v.to_string()),
                _ => {}
            }
        }
    }
    !old.is_empty() && new.iter().any(|n| !old.contains(n))
}

/// Whether a pull request's changed files change a version: the package's
/// own version in a `Cargo.toml` (`[package]` or `[workspace.package]`), a
/// top-level `"version"` in a `package.json`, `version` under `[project]` or
/// `[tool.poetry]` in a `pyproject.toml`, or the `module(…)` version in
/// `MODULE.bazel`. Conservative: a change it cannot see whole is not a bump.
pub fn is_version_bump(files: &[ChangedFile]) -> bool {
    files.iter().any(|f| {
        let Some(p) = f.patch.as_deref() else {
            return false;
        };
        match base_name(&f.filename) {
            "Cargo.toml" => toml_bump(p, &["[package]", "[workspace.package]"]),
            "package.json" => json_bump(p),
            "pyproject.toml" => toml_bump(p, &["[project]", "[tool.poetry]"]),
            "MODULE.bazel" => bazel_bump(p),
            _ => false,
        }
    })
}

/// Why a pull request is never a candidate, if it is not.
pub fn skip_reason(
    cfg: &LanesConfig,
    repo: &str,
    author: &str,
    head_ref: &str,
) -> Option<&'static str> {
    let a = author.to_ascii_lowercase();
    if a == "dependabot" || a.starts_with("dependabot[") || a == "app/dependabot" {
        return Some("dependabot");
    }
    if head_ref.starts_with("security/") {
        return Some("security branch");
    }
    if cfg.skips(repo) {
        return Some("repository in [lanes] skip");
    }
    None
}

// ---------- cadence, shadow, blocking ----------

/// How a lane ended, or where it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Status {
    Queued,
    Running,
    Done,
    Capped,
    ReadOnly,
    Skipped,
    Withdrawn,
}

impl Status {
    pub fn as_str(self) -> &'static str {
        match self {
            Status::Queued => "queued",
            Status::Running => "running",
            Status::Done => "done",
            Status::Capped => "capped",
            Status::ReadOnly => "read-only",
            Status::Skipped => "skipped",
            Status::Withdrawn => "withdrawn",
        }
    }
    pub fn parse(s: &str) -> Option<Status> {
        Some(match s {
            "queued" => Status::Queued,
            "running" => Status::Running,
            "done" => Status::Done,
            "capped" => Status::Capped,
            "read-only" => Status::ReadOnly,
            "skipped" => Status::Skipped,
            "withdrawn" => Status::Withdrawn,
            _ => return None,
        })
    }
    pub fn ended(self) -> bool {
        matches!(self, Status::Done | Status::Capped | Status::ReadOnly)
    }
}

/// One ended lane, for the streak: its status, when it ended, and whether
/// anyone accepted a finding it reported (or re-found).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ended {
    pub status: Status,
    pub ended_at: i64,
    pub accepted: bool,
}

/// The clean streak: the most recent ended lanes, newest first, that ended
/// `done` with no accepted finding. `capped` and `read-only` lanes neither
/// extend nor end it; a lane with an accepted finding ends it, and so does
/// any acceptance (`last_accept`): only lanes ended after it count.
pub fn clean_streak(newest_first: &[Ended], last_accept: Option<i64>) -> u32 {
    let mut n = 0;
    for l in newest_first {
        if last_accept.is_some_and(|a| l.ended_at <= a) || l.accepted {
            break;
        }
        if l.status == Status::Done {
            n += 1;
        }
    }
    n
}

/// Run a lane on every how-many-th candidate, from the clean streak.
pub fn every_nth(streak: u32) -> u32 {
    match streak {
        0..=2 => 1,
        3..=5 => 2,
        _ => 4,
    }
}

/// Does the cadence run a lane on this candidate? `skipped_since_run`: the
/// candidates skipped in a row since the repository's last lane.
pub fn cadence_runs(streak: u32, skipped_since_run: u32) -> bool {
    skipped_since_run + 1 >= every_nth(streak)
}

/// The shadow lanes among a repository's ended lanes, in the order they
/// ended: a lane is in the shadow while fewer than `shadow` lanes ended
/// `done` or `capped` before it. Shadow lanes' findings block nothing.
pub fn shadow_ids(ended_in_order: &[(i64, Status)], shadow: u32) -> Vec<i64> {
    let mut counted = 0u32;
    let mut out = vec![];
    for (id, st) in ended_in_order {
        if counted < shadow {
            out.push(*id);
        }
        if matches!(st, Status::Done | Status::Capped) {
            counted += 1;
        }
    }
    out
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    High,
    Medium,
    Low,
}

impl Severity {
    pub fn as_str(self) -> &'static str {
        match self {
            Severity::High => "high",
            Severity::Medium => "medium",
            Severity::Low => "low",
        }
    }
}

/// A finding's state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FindingStatus {
    Open,
    Accepted,
    Rejected,
    Fixed,
    Closed,
}

impl FindingStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            FindingStatus::Open => "open",
            FindingStatus::Accepted => "accepted",
            FindingStatus::Rejected => "rejected",
            FindingStatus::Fixed => "fixed",
            FindingStatus::Closed => "closed",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "open" => FindingStatus::Open,
            "accepted" => FindingStatus::Accepted,
            "rejected" => FindingStatus::Rejected,
            "fixed" => FindingStatus::Fixed,
            "closed" => FindingStatus::Closed,
            _ => return None,
        })
    }
}

/// Does this finding block the repository's release? Accepted, high, and
/// reported by a lane past the shadow. Fixed, closed and rejected never do.
pub fn blocks(status: FindingStatus, severity: &str, in_shadow: bool) -> bool {
    status == FindingStatus::Accepted && severity == "high" && !in_shadow
}

/// What a finding may become, and who may do it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Action {
    Accept,
    Reject,
    Close,
    Fixed,
}

impl Action {
    pub fn parse(s: &str) -> Option<Action> {
        Some(match s {
            "accept" => Action::Accept,
            "reject" => Action::Reject,
            "close" => Action::Close,
            "fixed" => Action::Fixed,
            _ => return None,
        })
    }
    /// Only the owner rejects or closes; a repository session accepts and
    /// marks fixed.
    pub fn owner_only(self) -> bool {
        matches!(self, Action::Reject | Action::Close)
    }
    /// The state this action leads to from `from`, or None when it may not.
    pub fn next(self, from: FindingStatus) -> Option<FindingStatus> {
        use FindingStatus as F;
        match (self, from) {
            (Action::Accept, F::Open) => Some(F::Accepted),
            (Action::Reject, F::Open | F::Accepted) => Some(F::Rejected),
            (Action::Close, F::Open | F::Accepted | F::Fixed) => Some(F::Closed),
            (Action::Fixed, F::Accepted) => Some(F::Fixed),
            _ => None,
        }
    }
}

// ---------- the report ----------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ExecKind {
    Probe,
    Mutant,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Execution {
    pub kind: ExecKind,
    pub target: String,
    pub exit_code: i64,
    pub result: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FindingIn {
    pub severity: Severity,
    pub class: String,
    pub summary: String,
    pub repro: String,
    pub confidential: bool,
}

/// A fixed finding the lane ran the reproducing test of, before and after
/// the fix: `red_then_green` false sends it back to accepted.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Recheck {
    pub finding_id: i64,
    pub red_then_green: bool,
}

/// `POST /api/lanes/{id}/report`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Report {
    pub model: String,
    pub tokens: u64,
    pub minutes: u32,
    pub executions: Vec<Execution>,
    pub findings: Vec<FindingIn>,
    #[serde(default)]
    pub rechecks: Vec<Recheck>,
}

fn too_long(s: &str, n: usize) -> bool {
    s.chars().count() > n
}

impl Report {
    /// The first field over its limit, or empty where text is required.
    pub fn check(&self) -> Result<(), String> {
        if self.model.trim().is_empty() || too_long(&self.model, MAX_MODEL) {
            return Err(format!("model: 1 to {MAX_MODEL} characters"));
        }
        if self.executions.len() > MAX_EXECUTIONS {
            return Err(format!("executions: at most {MAX_EXECUTIONS}"));
        }
        if self.findings.len() > MAX_FINDINGS {
            return Err(format!("findings: at most {MAX_FINDINGS}"));
        }
        if self.rechecks.len() > MAX_RECHECKS {
            return Err(format!("rechecks: at most {MAX_RECHECKS}"));
        }
        for (i, e) in self.executions.iter().enumerate() {
            if e.target.trim().is_empty() || too_long(&e.target, MAX_TARGET) {
                return Err(format!(
                    "executions[{i}].target: 1 to {MAX_TARGET} characters"
                ));
            }
            if too_long(&e.result, MAX_RESULT) {
                return Err(format!(
                    "executions[{i}].result: at most {MAX_RESULT} characters"
                ));
            }
        }
        for (i, f) in self.findings.iter().enumerate() {
            if f.class.trim().is_empty() || too_long(&f.class, MAX_CLASS) {
                return Err(format!("findings[{i}].class: 1 to {MAX_CLASS} characters"));
            }
            if f.summary.trim().is_empty() || too_long(&f.summary, MAX_SUMMARY) {
                return Err(format!(
                    "findings[{i}].summary: 1 to {MAX_SUMMARY} characters"
                ));
            }
            if too_long(&f.repro, MAX_REPRO) {
                return Err(format!(
                    "findings[{i}].repro: at most {MAX_REPRO} characters"
                ));
            }
        }
        Ok(())
    }

    /// How the lane ends: no execution is `read-only`, over a cap `capped`,
    /// else `done`.
    pub fn outcome(&self, cfg: &LanesConfig) -> Status {
        if self.executions.is_empty() {
            Status::ReadOnly
        } else if self.tokens > cfg.max_tokens
            || u64::from(self.minutes) > u64::from(cfg.max_minutes)
        {
            Status::Capped
        } else {
            Status::Done
        }
    }
}

/// Evidence that a finding is fixed: the fix on the default branch, the
/// reproducing test, a run with the test but not the fix (red), and a run
/// with both (green).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Evidence {
    pub commit: String,
    pub test: String,
    pub red_run: u64,
    pub green_run: u64,
}

impl Evidence {
    pub fn check(&self) -> Result<(), String> {
        if self.commit.len() != 40 || !self.commit.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err("commit: the full 40-character SHA".into());
        }
        if self.test.trim().is_empty() || too_long(&self.test, MAX_TEST) {
            return Err(format!("test: 1 to {MAX_TEST} characters"));
        }
        if self.red_run == 0 || self.green_run == 0 || self.red_run == self.green_run {
            return Err("red_run and green_run: two different run ids".into());
        }
        Ok(())
    }
}

/// Directory names that hold tests.
const TEST_DIRS: [&str; 6] = ["test", "tests", "spec", "specs", "__tests__", "testdata"];

/// Is `path` a test path, by its segments: a directory named `test`,
/// `tests`, `spec`, `specs`, `__tests__` or `testdata`, or a file named
/// `*_test.*`, `*.test.*`, `test_*.*`, `*_spec.*` or `*.spec.*`. A name that
/// merely contains "test" or "spec" (`src/attestation.rs`) is not.
pub fn is_test_path(path: &str) -> bool {
    let p = path.to_ascii_lowercase();
    let mut parts: Vec<&str> = p.split('/').filter(|s| !s.is_empty()).collect();
    let Some(file) = parts.pop() else {
        return false;
    };
    if parts.iter().any(|d| TEST_DIRS.contains(d)) {
        return true;
    }
    let dotted: Vec<&str> = file.split('.').collect();
    if dotted.len() < 2 {
        return false;
    }
    let stem = dotted[0];
    let middle = &dotted[1..dotted.len() - 1];
    let named = |s: &str| s.len() > 5;
    (stem.ends_with("_test") && named(stem))
        || (stem.ends_with("_spec") && named(stem))
        || (stem.starts_with("test_") && named(stem))
        || (!stem.is_empty() && middle.iter().any(|m| *m == "test" || *m == "spec"))
}

/// A repository name as warte keeps it: lowercase owner/name. Every
/// repository entering the lanes (scan, config, API) passes through this,
/// and is compared exactly afterwards.
pub fn norm_repo(repo: &str) -> String {
    repo.trim().to_ascii_lowercase()
}

/// Verification attempts of fixes per hour, fleet-wide: each one may make
/// several GitHub calls.
pub const MAX_FIX_CHECKS_PER_HOUR: u32 = 30;

#[cfg(test)]
mod tests {
    use super::*;

    fn f(name: &str, patch: &str) -> ChangedFile {
        ChangedFile {
            filename: name.into(),
            patch: Some(patch.into()),
        }
    }

    // rivet: verifies REQ-LANE-001
    #[test]
    fn a_package_version_change_in_cargo_toml_is_a_bump() {
        let p = "@@ -1,5 +1,5 @@\n [package]\n name = \"tool\"\n-version = \"1.2.3\"\n+version = \"1.2.4\"\n edition = \"2021\"";
        assert!(is_version_bump(&[f("Cargo.toml", p)]));
        let w = "@@ -10,4 +10,4 @@ members = [\n [workspace.package]\n-version = \"0.9.0\"\n+version = \"0.10.0\"\n license = \"Apache-2.0\"";
        assert!(is_version_bump(&[f("crates/x/Cargo.toml", w)]));
    }

    // rivet: verifies REQ-LANE-001
    #[test]
    fn a_dependency_version_change_in_cargo_toml_is_not_a_bump() {
        let deps = "@@ -8,4 +8,4 @@\n [dependencies]\n-serde = { version = \"1.0.1\" }\n+serde = { version = \"1.0.2\" }\n tokio = \"1\"";
        assert!(!is_version_bump(&[f("Cargo.toml", deps)]));
        let table = "@@ -20,4 +20,4 @@\n [dependencies.serde]\n-version = \"1.0.1\"\n+version = \"1.0.2\"\n features = [\"derive\"]";
        assert!(!is_version_bump(&[f("Cargo.toml", table)]));
        let ws = "@@ -20,4 +20,4 @@\n [workspace.dependencies]\n-version = \"1.0.1\"\n+version = \"1.0.2\"";
        assert!(!is_version_bump(&[f("Cargo.toml", ws)]));
        // no section header in the hunk: not seen whole, not a bump
        let blind = "@@ -40,3 +40,3 @@\n name = \"x\"\n-version = \"1.0.1\"\n+version = \"1.0.2\"";
        assert!(!is_version_bump(&[f("Cargo.toml", blind)]));
        // added only (a new crate) and an unchanged value
        let added = "@@ -0,0 +1,3 @@\n+[package]\n+name = \"new\"\n+version = \"0.1.0\"";
        assert!(!is_version_bump(&[f("Cargo.toml", added)]));
        let same = "@@ -1,3 +1,3 @@\n [package]\n-version = \"1.0.0\"\n+version = \"1.0.0\" # same";
        assert!(!is_version_bump(&[f("Cargo.toml", same)]));
        // an indented version (inside an array of tables' inline) never counts
        let indented = "@@ -1,3 +1,3 @@\n [package]\n-  version = \"1\"\n+  version = \"2\"";
        assert!(!is_version_bump(&[f("Cargo.toml", indented)]));
        // Cargo.lock and a file named like Cargo.toml.bak are not looked at
        let lock = "@@ -1,3 +1,3 @@\n [package]\n-version = \"1\"\n+version = \"2\"";
        assert!(!is_version_bump(&[f("Cargo.lock", lock)]));
        assert!(!is_version_bump(&[f("Cargo.toml.bak", lock)]));
        // no patch (binary or too large): not a bump
        assert!(!is_version_bump(&[ChangedFile {
            filename: "Cargo.toml".into(),
            patch: None
        }]));
    }

    // rivet: verifies REQ-LANE-001
    #[test]
    fn package_json_pyproject_and_module_bazel_bumps() {
        let pj = "@@ -1,5 +1,5 @@\n {\n   \"name\": \"tool\",\n-  \"version\": \"2.0.0\",\n+  \"version\": \"2.1.0\",\n   \"private\": true";
        assert!(is_version_bump(&[f("web/package.json", pj)]));
        let nested = "@@ -9,5 +9,5 @@\n   \"engines\": {\n-    \"version\": \"18\"\n+    \"version\": \"20\"\n   }";
        assert!(!is_version_bump(&[f("package.json", nested)]));
        assert!(!is_version_bump(&[f("package-lock.json", pj)]));

        let py = "@@ -1,4 +1,4 @@\n [project]\n name = \"tool\"\n-version = \"0.3.0\"\n+version = \"0.4.0\"";
        assert!(is_version_bump(&[f("pyproject.toml", py)]));
        let py_dep = "@@ -1,4 +1,4 @@\n [tool.ruff]\n-version = \"0.3.0\"\n+version = \"0.4.0\"";
        assert!(!is_version_bump(&[f("pyproject.toml", py_dep)]));

        let bz = "@@ -1,5 +1,5 @@\n module(\n     name = \"tool\",\n-    version = \"1.0.0\",\n+    version = \"1.1.0\",\n )";
        assert!(is_version_bump(&[f("MODULE.bazel", bz)]));
        let one = "@@ -1,2 +1,2 @@\n-module(name = \"tool\", version = \"1.0.0\")\n+module(name = \"tool\", version = \"1.0.1\")";
        assert!(is_version_bump(&[f("MODULE.bazel", one)]));
        let dep = "@@ -3,5 +3,5 @@\n )\n bazel_dep(\n     name = \"rules_rust\",\n-    version = \"0.50.0\",\n+    version = \"0.51.0\",\n )";
        assert!(!is_version_bump(&[f("MODULE.bazel", dep)]));
        let dep1 = "@@ -3,2 +3,2 @@\n-bazel_dep(name = \"x\", version = \"1\")\n+bazel_dep(name = \"x\", version = \"2\")";
        assert!(!is_version_bump(&[f("MODULE.bazel", dep1)]));
        // a version in another file type is nothing
        assert!(!is_version_bump(&[f("README.md", py)]));
    }

    // rivet: verifies REQ-LANE-001
    #[test]
    fn dependabot_security_branches_and_skipped_repos_are_never_candidates() {
        let mut cfg = LanesConfig {
            accounts: vec!["Example-Org".into()],
            skip: vec!["Example-Org/Docs-Only".into()],
            ..Default::default()
        };
        // names are lowercased once, at the boundary, and compared exactly
        cfg.normalise();
        assert_eq!(
            (cfg.accounts[0].as_str(), cfg.skip[0].as_str()),
            ("example-org", "example-org/docs-only")
        );
        let r = "example-org/tool";
        assert_eq!(
            skip_reason(&cfg, r, "dependabot", "dependabot/cargo/x"),
            Some("dependabot")
        );
        assert_eq!(
            skip_reason(&cfg, r, "dependabot[bot]", "x"),
            Some("dependabot")
        );
        assert_eq!(
            skip_reason(&cfg, r, "example-user", "security/fix-1"),
            Some("security branch")
        );
        assert_eq!(
            skip_reason(
                &cfg,
                &norm_repo("Example-Org/Docs-Only"),
                "example-user",
                "release/1.2"
            ),
            Some("repository in [lanes] skip")
        );
        assert_eq!(skip_reason(&cfg, r, "example-user", "release/1.2"), None);
        // a branch merely containing "security" is a candidate
        assert_eq!(skip_reason(&cfg, r, "example-user", "fix-security/x"), None);
    }

    fn e(status: Status, at: i64, accepted: bool) -> Ended {
        Ended {
            status,
            ended_at: at,
            accepted,
        }
    }

    // rivet: verifies REQ-LANE-002
    #[test]
    fn the_clean_streak_and_the_cadence() {
        use Status::*;
        assert_eq!(clean_streak(&[], None), 0);
        let l = [
            e(Done, 50, false),
            e(Capped, 40, false),
            e(ReadOnly, 30, false),
            e(Done, 20, false),
            e(Done, 10, true),
        ];
        // capped and read-only neither extend nor end; an accepted finding ends it
        assert_eq!(clean_streak(&l, None), 2);
        // an acceptance after lane 20 ended: only lanes after it count
        assert_eq!(clean_streak(&l, Some(25)), 1);
        assert_eq!(clean_streak(&l, Some(60)), 0);

        assert_eq!(
            (
                every_nth(0),
                every_nth(2),
                every_nth(3),
                every_nth(5),
                every_nth(6),
                every_nth(40)
            ),
            (1, 1, 2, 2, 4, 4)
        );
        assert!(cadence_runs(2, 0));
        assert!(!cadence_runs(3, 0));
        assert!(cadence_runs(3, 1));
        assert!(!cadence_runs(6, 2));
        assert!(cadence_runs(6, 3));
    }

    // rivet: verifies REQ-LANE-005
    #[test]
    fn shadow_lanes_and_what_blocks() {
        use Status::*;
        let ended = [
            (1, Done),
            (2, ReadOnly),
            (3, Capped),
            (4, Done),
            (5, Done),
            (6, ReadOnly),
            (7, Done),
        ];
        // four done-or-capped lanes (1, 3, 4, 5) are the shadow; the
        // read-only lane between them is in it, the one after is not
        assert_eq!(shadow_ids(&ended, 4), vec![1, 2, 3, 4, 5]);
        assert_eq!(shadow_ids(&ended, 0), Vec::<i64>::new());
        use FindingStatus as F;
        assert!(blocks(F::Accepted, "high", false));
        assert!(!blocks(F::Accepted, "high", true));
        assert!(!blocks(F::Accepted, "medium", false));
        for s in [F::Open, F::Fixed, F::Closed, F::Rejected] {
            assert!(!blocks(s, "high", false), "{s:?}");
        }
    }

    // rivet: verifies REQ-LANE-004
    #[test]
    fn finding_transitions() {
        use FindingStatus as F;
        assert_eq!(Action::Accept.next(F::Open), Some(F::Accepted));
        assert_eq!(Action::Accept.next(F::Accepted), None);
        assert_eq!(Action::Fixed.next(F::Open), None);
        assert_eq!(Action::Fixed.next(F::Accepted), Some(F::Fixed));
        assert_eq!(Action::Reject.next(F::Fixed), None);
        assert_eq!(Action::Close.next(F::Fixed), Some(F::Closed));
        assert_eq!(Action::Close.next(F::Rejected), None);
        assert!(Action::Reject.owner_only() && Action::Close.owner_only());
        assert!(!Action::Accept.owner_only() && !Action::Fixed.owner_only());
    }

    // rivet: verifies REQ-LANE-004
    #[test]
    fn test_paths() {
        for p in [
            "tests/a.rs",
            "src/x_test.go",
            "web/a.test.ts",
            "spec/x_spec.rb",
            "lib/x_spec.rb",
            "web/__tests__/a.js",
            "pkg/testdata/in.txt",
            "py/test_parse.py",
            "web/a.spec.ts",
            "crates/x/Tests/a.rs",
        ] {
            assert!(is_test_path(p), "{p}");
        }
        for p in [
            "src/lib.rs",
            "Cargo.toml",
            "docs/guide.md",
            "src/inspect.rs",
            "docs/latest.md",
            "src/attestation.rs",
            "src/testing.rs",
            "src/contest.rs",
            "specification/x.md",
            "src/test_",
            "src/_test.rs",
            "tests",
            "src/.test.rs",
        ] {
            assert!(!is_test_path(p), "{p}");
        }
    }

    // rivet: verifies REQ-LANE-003
    #[test]
    fn config_check_names_the_field() {
        let ok = LanesConfig {
            accounts: vec!["example-org".into()],
            ..Default::default()
        };
        assert!(ok.check().is_ok());
        assert_eq!(
            (
                ok.max_minutes,
                ok.max_tokens,
                ok.shadow_lanes,
                ok.max_file_checks_per_hour,
                ok.interval_s
            ),
            (45, 400_000, 4, 60, 600)
        );
        let bad = |f: &dyn Fn(&mut LanesConfig), field: &str| {
            let mut c = ok.clone();
            f(&mut c);
            let e = c.check().unwrap_err();
            assert!(e.contains(field), "{e}");
        };
        bad(&|c| c.accounts.clear(), "accounts");
        bad(&|c| c.accounts = vec!["a/b".into()], "accounts");
        bad(&|c| c.skip = vec!["nope".into()], "skip");
        bad(&|c| c.max_minutes = 0, "max_minutes");
        bad(&|c| c.max_tokens = 0, "max_tokens");
        bad(&|c| c.shadow_lanes = 101, "shadow_lanes");
        bad(
            &|c| c.max_file_checks_per_hour = 0,
            "max_file_checks_per_hour",
        );
        bad(&|c| c.interval_s = 5, "interval_s");
        assert!(toml::from_str::<LanesConfig>("accounts = [\"x\"]\nunknown = 1").is_err());
    }
}
