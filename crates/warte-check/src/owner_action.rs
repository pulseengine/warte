//! `owner-action.v1` and `owner-action-done.v1` (REQ-OWNERACT-001, warte#254,
//! seam notice-warte/owner-actions): an action only the owner can take,
//! posted by the session that needs it, and its resolution. warte is the
//! provider of both shapes. Every field is data: warte shows the command and
//! never runs it.

use serde::{Deserialize, Serialize};
use std::fmt;

/// The schema version of `owner-action-done.v1`, and the oldest version of an
/// action warte reads; a change is a new version, announced on the seam first.
pub const SCHEMA_VERSION: u32 = 1;
/// The newest action version: v2 adds `unblocks`, `reversible` and
/// `waits_on` (REQ-OWNERACT-005). v1 posts keep working.
pub const ACTION_SCHEMA_MAX: u32 = 2;
/// `unblocks`: one line, short enough for a phone (owner, 2026-12-03).
pub const UNBLOCKS_MAX: usize = 160;
/// At most this many other items one item waits on.
pub const WAITS_ON_MAX: usize = 10;
/// An owner-action id: what warte hands out (a UUID), at most this long.
pub const ID_MAX: usize = 80;
/// The agent_data type of a stored action.
pub const KIND: &str = "owner-action.v1";
/// The agent_data type of a resolution, on the posting agent.
pub const DONE_KIND: &str = "owner-action-done.v1";
pub const COMMAND_MAX: usize = 500;
pub const WHY_MAX: usize = 500;
pub const MACHINE_MAX: usize = 40;
pub const URL_MAX: usize = 2000;
pub const POSTED_BY_MAX: usize = 80;
/// Open items one agent may have at a time: more is refused, so one
/// misbehaving session cannot flood the owner's queue.
pub const MAX_OPEN_PER_AGENT: usize = 20;
/// Days after which an open item is marked stale.
pub const STALE_DAYS: i64 = 7;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Action {
    Push,
    Merge,
    Rerun,
    Review,
    Setting,
    Confirm,
}

impl Action {
    pub const ALL: [Action; 6] = [
        Action::Push,
        Action::Merge,
        Action::Rerun,
        Action::Review,
        Action::Setting,
        Action::Confirm,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Action::Push => "push",
            Action::Merge => "merge",
            Action::Rerun => "rerun",
            Action::Review => "review",
            Action::Setting => "setting",
            Action::Confirm => "confirm",
        }
    }

    pub fn parse(s: &str) -> Option<Action> {
        Action::ALL.into_iter().find(|a| a.as_str() == s)
    }
}

/// When an item is done without the owner saying so.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DoneWhen {
    PrMerged {
        repo: String,
        number: u64,
    },
    RunSuccess {
        repo: String,
        run: u64,
    },
    BranchAt {
        repo: String,
        branch: String,
        sha: String,
    },
    Manual,
}

impl DoneWhen {
    /// `pr-merged:<owner/name>#<n>`, `run-success:<owner/name>:<run-id>`,
    /// `branch-at:<owner/name>:<branch>:<sha>` or `manual`.
    pub fn parse(s: &str) -> Result<DoneWhen, String> {
        let bad = |why: &str| Err(format!("done_when: {why}"));
        if s == "manual" {
            return Ok(DoneWhen::Manual);
        }
        if let Some(rest) = s.strip_prefix("pr-merged:") {
            let Some((repo, n)) = rest.rsplit_once('#') else {
                return bad("pr-merged needs <owner/name>#<number>");
            };
            check_repo(repo).map_err(|e| format!("done_when: {e}"))?;
            return match positive(n) {
                Some(number) => Ok(DoneWhen::PrMerged {
                    repo: repo.to_string(),
                    number,
                }),
                None => bad("pr-merged needs a pull request number"),
            };
        }
        if let Some(rest) = s.strip_prefix("run-success:") {
            let Some((repo, run)) = rest.rsplit_once(':') else {
                return bad("run-success needs <owner/name>:<run-id>");
            };
            check_repo(repo).map_err(|e| format!("done_when: {e}"))?;
            return match positive(run) {
                Some(run) => Ok(DoneWhen::RunSuccess {
                    repo: repo.to_string(),
                    run,
                }),
                None => bad("run-success needs a run id"),
            };
        }
        if let Some(rest) = s.strip_prefix("branch-at:") {
            let parts: Vec<&str> = rest.split(':').collect();
            let [repo, branch, sha] = parts[..] else {
                return bad("branch-at needs <owner/name>:<branch>:<sha>");
            };
            check_repo(repo).map_err(|e| format!("done_when: {e}"))?;
            if !branch_ok(branch) {
                return bad("branch-at: not a branch name");
            }
            if sha.len() != 40 || !sha.bytes().all(|b| b.is_ascii_hexdigit()) {
                return bad("branch-at needs a 40-character commit sha");
            }
            return Ok(DoneWhen::BranchAt {
                repo: repo.to_string(),
                branch: branch.to_string(),
                sha: sha.to_ascii_lowercase(),
            });
        }
        bad("not pr-merged, run-success, branch-at or manual")
    }

    /// The repository warte reads to resolve it; none for `manual`.
    pub fn repo(&self) -> Option<&str> {
        match self {
            DoneWhen::PrMerged { repo, .. }
            | DoneWhen::RunSuccess { repo, .. }
            | DoneWhen::BranchAt { repo, .. } => Some(repo),
            DoneWhen::Manual => None,
        }
    }
}

impl fmt::Display for DoneWhen {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            DoneWhen::PrMerged { repo, number } => write!(f, "pr-merged:{repo}#{number}"),
            DoneWhen::RunSuccess { repo, run } => write!(f, "run-success:{repo}:{run}"),
            DoneWhen::BranchAt { repo, branch, sha } => {
                write!(f, "branch-at:{repo}:{branch}:{sha}")
            }
            DoneWhen::Manual => f.write_str("manual"),
        }
    }
}

fn positive(s: &str) -> Option<u64> {
    if s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    s.parse().ok().filter(|n| *n > 0)
}

fn name_ok(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 100
        && s != "."
        && s != ".."
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_' || b == b'.')
}

/// `owner/name`, GitHub's characters only.
pub fn check_repo(repo: &str) -> Result<(), String> {
    match repo.split_once('/') {
        Some((o, n)) if name_ok(o) && name_ok(n) => Ok(()),
        _ => Err("repo: not owner/name".into()),
    }
}

fn branch_ok(b: &str) -> bool {
    !b.is_empty()
        && b.len() <= 255
        && !b.contains("..")
        && !b.starts_with('/')
        && !b.ends_with('/')
        && !b.starts_with('-')
        && b.chars()
            .all(|c| !c.is_control() && !c.is_whitespace() && !"~^:?*[\\#%".contains(c))
}

fn one_line(field: &str, s: &str, max: usize) -> Result<(), String> {
    if s.trim().is_empty() {
        return Err(format!("{field}: empty"));
    }
    if s.chars().count() > max {
        return Err(format!("{field}: at most {max} characters"));
    }
    if s.chars().any(char::is_control) {
        return Err(format!("{field}: one line, no control characters"));
    }
    Ok(())
}

/// https on github.com or the GHE host, or a path on this warte.
fn url_ok(u: &str, ghe_host: Option<&str>) -> bool {
    if u.len() > URL_MAX || u.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return false;
    }
    if let Some(p) = u.strip_prefix('/') {
        return !p.starts_with('/') && !p.starts_with('\\');
    }
    let Some(rest) = u.strip_prefix("https://") else {
        return false;
    };
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    host.eq_ignore_ascii_case("github.com")
        || ghe_host.is_some_and(|g| !g.is_empty() && host.eq_ignore_ascii_case(g))
}

/// What a session posts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OwnerAction {
    pub schema_version: u32,
    pub action: Action,
    pub repo: String,
    pub machine: String,
    pub command: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    pub why: String,
    pub done_when: String,
    /// Data only: the poster is the agent whose token posted it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub posted_by: Option<String>,
    /// v2: what happens when it is done, and what stays stuck if not.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unblocks: Option<String>,
    /// v2: whether the step can be undone; the action's default when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reversible: Option<bool>,
    /// v2: ids of other open owner actions this one needs first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub waits_on: Vec<String>,
}

/// An id as warte hands it out: letters, digits and `-`.
pub fn id_ok(s: &str) -> bool {
    !s.is_empty() && s.len() <= ID_MAX && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

impl OwnerAction {
    /// The intake rules; the parsed `done_when` when the action passes.
    pub fn check(&self, ghe_host: Option<&str>) -> Result<DoneWhen, String> {
        match self.schema_version {
            1 => {
                if self.unblocks.is_some() || self.reversible.is_some() || !self.waits_on.is_empty()
                {
                    return Err(
                        "schema_version: unblocks, reversible and waits_on need schema_version 2"
                            .into(),
                    );
                }
            }
            2 => {
                one_line(
                    "unblocks",
                    self.unblocks.as_deref().unwrap_or(""),
                    UNBLOCKS_MAX,
                )?;
                if self.waits_on.len() > WAITS_ON_MAX {
                    return Err(format!("waits_on: at most {WAITS_ON_MAX} ids"));
                }
                if !self.waits_on.iter().all(|i| id_ok(i)) {
                    return Err("waits_on: not owner-action ids".into());
                }
            }
            _ => {
                return Err(format!(
                    "schema_version: this warte reads {SCHEMA_VERSION} to {ACTION_SCHEMA_MAX}"
                ))
            }
        }
        check_repo(&self.repo)?;
        if self.machine.is_empty()
            || self.machine.len() > MACHINE_MAX
            || !self
                .machine
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        {
            return Err(format!(
                "machine: 1 to {MACHINE_MAX} letters, digits, - or _"
            ));
        }
        one_line("command", &self.command, COMMAND_MAX)?;
        one_line("why", &self.why, WHY_MAX)?;
        if let Some(u) = &self.url {
            if !url_ok(u, ghe_host) {
                return Err("url: https on github.com or the GHE host, or a warte path".into());
            }
        }
        if let Some(p) = &self.posted_by {
            one_line("posted_by", p, POSTED_BY_MAX)?;
        }
        DoneWhen::parse(&self.done_when)
    }

    /// Whether the step can be undone: as posted, else by the action (rerun,
    /// review and push can; merge, setting and confirm cannot).
    pub fn is_reversible(&self) -> bool {
        self.reversible.unwrap_or(matches!(
            self.action,
            Action::Rerun | Action::Review | Action::Push
        ))
    }

    /// Two actions with the same key are one item.
    pub fn dedup_key(&self, done: &DoneWhen) -> String {
        match done {
            DoneWhen::Manual => format!(
                "{}\u{1f}{}\u{1f}manual\u{1f}{}",
                self.action.as_str(),
                self.repo,
                self.command
            ),
            d => format!("{}\u{1f}{}\u{1f}{d}", self.action.as_str(), self.repo),
        }
    }
}

/// How warte stores an accepted action.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Stored {
    pub id: String,
    pub received_at: String,
    pub item: OwnerAction,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ResolvedBy {
    Warte,
    Owner,
}

/// `owner-action-done.v1`, on the posting agent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Done {
    pub schema_version: u32,
    pub id: String,
    pub resolved_by: ResolvedBy,
    pub at: String,
}

/// Red marks for a command: a pipe into a shell, eval, more than 2 chained
/// commands. Every command also runs as the owner, which the view always
/// says; these are the ones to read twice.
pub fn red_marks(command: &str) -> Vec<&'static str> {
    const SHELLS: [&str; 6] = ["sh", "bash", "zsh", "dash", "ksh", "fish"];
    let mut out = vec![];
    let piped_shell = command.split('|').skip(1).any(|seg| {
        let mut words = seg.split_whitespace();
        let mut w = words.next().unwrap_or("");
        if w == "sudo" {
            w = words.next().unwrap_or("");
        }
        let base = w.rsplit('/').next().unwrap_or(w);
        SHELLS.contains(&base)
    });
    if piped_shell {
        out.push("pipes into a shell");
    }
    let eval = command
        .split(|c: char| c.is_whitespace() || ";&|()`$".contains(c))
        .any(|w| w == "eval");
    if eval {
        out.push("uses eval");
    }
    let chained = command.matches("&&").count()
        + command.matches("||").count()
        + command.matches(';').count();
    if chained + 1 > 2 {
        out.push("chains more than 2 commands");
    }
    out
}
