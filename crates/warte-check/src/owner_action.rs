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
/// `waits_on` (REQ-OWNERACT-005); v3 adds `after`, `expect_sha` and the
/// actions `label` and `tag-go` (REQ-OWNERACT-006). v1 and v2 posts keep
/// working.
pub const ACTION_SCHEMA_MAX: u32 = 3;
/// At most this many conditions in `after`.
pub const AFTER_MAX: usize = 10;
/// A status-check context name in `rule:…:context=<name>`, at most this long.
pub const CONTEXT_MAX: usize = 100;
/// A workflow file name in `workflow-green`, at most this long.
pub const WORKFLOW_MAX: usize = 100;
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
/// The same for a v3 post (REQ-OWNERACT-007): a v3 item waits until its
/// conditions hold, so an agent may queue more of them ahead.
pub const MAX_OPEN_PER_AGENT_V3: usize = 100;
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
    /// v3: put a label on a pull request or issue.
    Label,
    /// v3: the owner's go for a release tag.
    #[serde(rename = "tag-go")]
    TagGo,
}

impl Action {
    pub const ALL: [Action; 8] = [
        Action::Push,
        Action::Merge,
        Action::Rerun,
        Action::Review,
        Action::Setting,
        Action::Confirm,
        Action::Label,
        Action::TagGo,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Action::Push => "push",
            Action::Merge => "merge",
            Action::Rerun => "rerun",
            Action::Review => "review",
            Action::Setting => "setting",
            Action::Confirm => "confirm",
            Action::Label => "label",
            Action::TagGo => "tag-go",
        }
    }

    pub fn parse(s: &str) -> Option<Action> {
        Action::ALL.into_iter().find(|a| a.as_str() == s)
    }
}

/// A condition (conditions v1): when an item is done without the owner
/// saying so (`done_when`), and since v3 what must hold before it is ready
/// (`after`). v1 and v2 posts know the first four forms only.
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
    /// v3: the latest run of the workflow file on the head sha or branch
    /// completed with conclusion success.
    WorkflowGreen {
        repo: String,
        workflow: String,
        /// A 40-hex sha (lowercase) or a branch name.
        at: String,
    },
    /// v3: the tag exists.
    Tag {
        repo: String,
        tag: String,
    },
    /// v3: an active ruleset on the branch requires a merge queue.
    RuleMergeQueue {
        repo: String,
        branch: String,
    },
    /// v3: an active ruleset on the branch requires this status check.
    RuleContext {
        repo: String,
        branch: String,
        context: String,
    },
    /// v3: that owner action is resolved.
    Item {
        id: String,
    },
}

/// A query value: letters, digits, `-`, `.`, `_` and `~` as they are, every
/// other byte percent-encoded.
fn query(s: &str) -> String {
    s.bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
                (b as char).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect()
}

fn sha40(s: &str) -> bool {
    s.len() == 40 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

fn workflow_ok(w: &str) -> bool {
    (w.ends_with(".yml") || w.ends_with(".yaml"))
        && w.len() > 4
        && w.len() <= WORKFLOW_MAX
        && !w.starts_with('.')
        && w.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_' || b == b'.')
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
            if !sha40(sha) {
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

    /// Conditions v1 (REQ-OWNERACT-006): the four forms of [`DoneWhen::parse`]
    /// and `workflow-green:<repo>:<file>:<sha|branch>`, `tag:<repo>:<tag>`,
    /// `rule:<repo>:<branch>:merge_queue`,
    /// `rule:<repo>:<branch>:context=<name>` and `item:<id>`. `field` heads
    /// the error; `manual` is accepted only when `manual_ok` (done_when).
    pub fn parse_cond(field: &str, s: &str, manual_ok: bool) -> Result<DoneWhen, String> {
        let bad = |why: &str| Err(format!("{field}: {why}"));
        let repo_ok = |r: &str| check_repo(r).map_err(|e| format!("{field}: {e}"));
        if s == "manual" {
            return if manual_ok {
                Ok(DoneWhen::Manual)
            } else {
                bad("manual is for done_when only")
            };
        }
        if s.starts_with("pr-merged:")
            || s.starts_with("run-success:")
            || s.starts_with("branch-at:")
        {
            return DoneWhen::parse(s)
                .map_err(|e| format!("{field}: {}", e.strip_prefix("done_when: ").unwrap_or(&e)));
        }
        if let Some(rest) = s.strip_prefix("workflow-green:") {
            let parts: Vec<&str> = rest.split(':').collect();
            let [repo, wf, at] = parts[..] else {
                return bad("workflow-green needs <owner/name>:<workflow file>:<sha or branch>");
            };
            repo_ok(repo)?;
            if !workflow_ok(wf) {
                return bad("workflow-green: not a workflow file name (.yml or .yaml)");
            }
            let at = if sha40(at) {
                at.to_ascii_lowercase()
            } else if branch_ok(at) {
                at.to_string()
            } else {
                return bad("workflow-green: not a 40-character sha or a branch name");
            };
            return Ok(DoneWhen::WorkflowGreen {
                repo: repo.to_string(),
                workflow: wf.to_string(),
                at,
            });
        }
        if let Some(rest) = s.strip_prefix("tag:") {
            let Some((repo, tag)) = rest.split_once(':') else {
                return bad("tag needs <owner/name>:<tag>");
            };
            repo_ok(repo)?;
            if !branch_ok(tag) || tag.len() > 100 {
                return bad("tag: not a tag name");
            }
            return Ok(DoneWhen::Tag {
                repo: repo.to_string(),
                tag: tag.to_string(),
            });
        }
        if let Some(rest) = s.strip_prefix("rule:") {
            let mut it = rest.splitn(3, ':');
            let (Some(repo), Some(branch), Some(what)) = (it.next(), it.next(), it.next()) else {
                return bad("rule needs <owner/name>:<branch>:merge_queue or :context=<name>");
            };
            repo_ok(repo)?;
            if !branch_ok(branch) {
                return bad("rule: not a branch name");
            }
            if what == "merge_queue" {
                return Ok(DoneWhen::RuleMergeQueue {
                    repo: repo.to_string(),
                    branch: branch.to_string(),
                });
            }
            let Some(ctx) = what.strip_prefix("context=") else {
                return bad("rule: merge_queue or context=<name>");
            };
            if ctx.trim().is_empty()
                || ctx.trim() != ctx
                || ctx.chars().count() > CONTEXT_MAX
                || ctx.chars().any(char::is_control)
            {
                return bad("rule: context is 1 to 100 characters, no control characters");
            }
            return Ok(DoneWhen::RuleContext {
                repo: repo.to_string(),
                branch: branch.to_string(),
                context: ctx.to_string(),
            });
        }
        if let Some(id) = s.strip_prefix("item:") {
            if !id_ok(id) {
                return bad("item needs an owner-action id");
            }
            return Ok(DoneWhen::Item { id: id.to_string() });
        }
        bad("not pr-merged, run-success, branch-at, workflow-green, tag, rule, item or manual")
    }

    /// The repository warte reads to resolve it; none for `manual` and `item`.
    pub fn repo(&self) -> Option<&str> {
        match self {
            DoneWhen::PrMerged { repo, .. }
            | DoneWhen::RunSuccess { repo, .. }
            | DoneWhen::BranchAt { repo, .. }
            | DoneWhen::WorkflowGreen { repo, .. }
            | DoneWhen::Tag { repo, .. }
            | DoneWhen::RuleMergeQueue { repo, .. }
            | DoneWhen::RuleContext { repo, .. } => Some(repo),
            DoneWhen::Manual | DoneWhen::Item { .. } => None,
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
            DoneWhen::WorkflowGreen { repo, workflow, at } => {
                write!(f, "workflow-green:{repo}:{workflow}:{at}")
            }
            DoneWhen::Tag { repo, tag } => write!(f, "tag:{repo}:{tag}"),
            DoneWhen::RuleMergeQueue { repo, branch } => {
                write!(f, "rule:{repo}:{branch}:merge_queue")
            }
            DoneWhen::RuleContext {
                repo,
                branch,
                context,
            } => write!(f, "rule:{repo}:{branch}:context={context}"),
            DoneWhen::Item { id } => write!(f, "item:{id}"),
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
    /// v3: conditions that must all hold before the item is ready.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub after: Vec<String>,
    /// v3, push only: the branch head (40 hex) the push was prepared
    /// against. The item is stale once the branch is elsewhere.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expect_sha: Option<String>,
}

/// An id as warte hands it out: letters, digits and `-`.
pub fn id_ok(s: &str) -> bool {
    !s.is_empty() && s.len() <= ID_MAX && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

impl OwnerAction {
    /// The intake rules; the parsed `done_when` when the action passes.
    pub fn check(&self, ghe_host: Option<&str>) -> Result<DoneWhen, String> {
        let v3_only = !self.after.is_empty()
            || self.expect_sha.is_some()
            || matches!(self.action, Action::Label | Action::TagGo);
        if self.schema_version < 3 && v3_only {
            return Err(
                "schema_version: after, expect_sha, label and tag-go need schema_version 3".into(),
            );
        }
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
            2 | 3 => {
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
        if self.schema_version < 3 {
            return DoneWhen::parse(&self.done_when);
        }
        let done = DoneWhen::parse_cond("done_when", &self.done_when, true)?;
        self.after_conds()?;
        if let Some(sha) = &self.expect_sha {
            if self.action != Action::Push {
                return Err("expect_sha: push items only".into());
            }
            if !sha40(sha) {
                return Err("expect_sha: a 40-character commit sha".into());
            }
            let same_repo = matches!(&done, DoneWhen::BranchAt { repo, .. } if repo.eq_ignore_ascii_case(&self.repo));
            if !same_repo {
                return Err(
                    "expect_sha: needs done_when branch-at:<repo>:<branch>:<sha> on the item's repo"
                        .into(),
                );
            }
        }
        Ok(done)
    }

    /// At intake only: every text must show in full to the owner
    /// (REQ-SEC-007). An item stored before this stays in the list and shows
    /// such a character as its code.
    pub fn check_visible(&self) -> Result<(), String> {
        use crate::visible::{code, first_hidden, first_hidden_in_command};
        let refuse = |field: &str, c: char| {
            Err(format!(
                "{field}: {} does not show to the owner; remove it",
                code(c)
            ))
        };
        if let Some(c) = first_hidden_in_command(&self.command) {
            return refuse("command", c);
        }
        let one = [
            ("why", Some(&self.why)),
            ("url", self.url.as_ref()),
            ("unblocks", self.unblocks.as_ref()),
            ("posted_by", self.posted_by.as_ref()),
            ("done_when", Some(&self.done_when)),
        ];
        let after = self.after.iter().map(|a| ("after", Some(a)));
        for (field, s) in one.into_iter().chain(after) {
            if let Some(c) = s.and_then(|s| first_hidden(s)) {
                return refuse(field, c);
            }
        }
        Ok(())
    }

    /// The parsed `after` conditions (v3), or the first broken one.
    pub fn after_conds(&self) -> Result<Vec<DoneWhen>, String> {
        if self.after.len() > AFTER_MAX {
            return Err(format!("after: at most {AFTER_MAX} conditions"));
        }
        self.after
            .iter()
            .map(|c| DoneWhen::parse_cond("after", c, false))
            .collect()
    }

    /// The web page where the owner can do this step on GitHub, e.g. from a
    /// phone (REQ-OWNERACT-018): the poster's `url` if given, else derived
    /// from the item's conditions on `host` (github.com or the GHE host).
    /// None for push, which has no web equivalent, and when nothing names
    /// the pull request, run, tag or ruleset.
    pub fn web_link(&self, host: &str) -> Option<String> {
        if let Some(u) = &self.url {
            return Some(u.clone());
        }
        let host = if host.is_empty() { "github.com" } else { host };
        let conds: Vec<DoneWhen> =
            std::iter::once(DoneWhen::parse_cond("done_when", &self.done_when, true).ok())
                .chain(
                    self.after
                        .iter()
                        .map(|c| DoneWhen::parse_cond("after", c, false).ok()),
                )
                .flatten()
                .collect();
        let base = |repo: &str| format!("https://{host}/{repo}");
        let pr = || {
            conds.iter().find_map(|c| match c {
                DoneWhen::PrMerged { repo, number } => Some((repo.clone(), *number)),
                _ => None,
            })
        };
        match self.action {
            Action::Merge | Action::Label => pr().map(|(r, n)| format!("{}/pull/{n}", base(&r))),
            Action::Review => pr().map(|(r, n)| format!("{}/pull/{n}/files", base(&r))),
            Action::Rerun => conds.iter().find_map(|c| match c {
                DoneWhen::RunSuccess { repo, run } => {
                    Some(format!("{}/actions/runs/{run}", base(repo)))
                }
                _ => None,
            }),
            Action::TagGo => {
                let target = conds.iter().find_map(|c| match c {
                    DoneWhen::WorkflowGreen { at, .. } if sha40(at) => Some(at.clone()),
                    DoneWhen::BranchAt { sha, .. } if sha40(sha) => Some(sha.clone()),
                    _ => None,
                });
                conds.iter().find_map(|c| match c {
                    DoneWhen::Tag { repo, tag } => Some(match &target {
                        Some(t) => format!(
                            "{}/releases/new?tag={}&target={}",
                            base(repo),
                            query(tag),
                            t.to_ascii_lowercase()
                        ),
                        None => format!("{}/releases/new?tag={}", base(repo), query(tag)),
                    }),
                    _ => None,
                })
            }
            Action::Setting => conds.iter().find_map(|c| match c {
                DoneWhen::RuleMergeQueue { repo, .. } | DoneWhen::RuleContext { repo, .. } => {
                    Some(format!("{}/settings/rules", base(repo)))
                }
                _ => None,
            }),
            Action::Push | Action::Confirm => None,
        }
    }

    /// Whether the step needs the owner's computer: a push, or an item no
    /// web page is known for (REQ-OWNERACT-018).
    pub fn needs_computer(&self, host: &str) -> bool {
        self.action == Action::Push || self.web_link(host).is_none()
    }

    /// The branch a push with `expect_sha` goes to: its done_when's branch.
    pub fn push_branch(&self) -> Option<(String, String, String)> {
        let sha = self.expect_sha.as_ref()?;
        match DoneWhen::parse(&self.done_when).ok()? {
            DoneWhen::BranchAt { repo, branch, .. } => {
                Some((repo, branch, sha.to_ascii_lowercase()))
            }
            _ => None,
        }
    }

    /// Whether the step can be undone: as posted, else by the action (rerun,
    /// review, push and label can; merge, setting, confirm and tag-go cannot).
    pub fn is_reversible(&self) -> bool {
        self.reversible.unwrap_or(matches!(
            self.action,
            Action::Rerun | Action::Review | Action::Push | Action::Label
        ))
    }

    /// Two actions with the same key are one item. A v3 push's expect_sha
    /// is part of it: a push prepared against another head is a new item,
    /// which supersedes the older one.
    pub fn dedup_key(&self, done: &DoneWhen) -> String {
        let key = self.dedup_base(done);
        match &self.expect_sha {
            Some(sha) => format!("{key}\u{1f}expect\u{1f}{}", sha.to_ascii_lowercase()),
            None => key,
        }
    }

    fn dedup_base(&self, done: &DoneWhen) -> String {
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
    /// The posting agent took it back (REQ-OWNERACT-019).
    Withdrawn,
}

/// `owner-action-done.v1`, on the posting agent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Done {
    pub schema_version: u32,
    pub id: String,
    pub resolved_by: ResolvedBy,
    pub at: String,
    /// Why the agent withdrew it; withdrawn only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// The owner's result (REQ-OWNERACT-021): `failed` only; absent is done.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outcome: Option<Outcome>,
    /// The owner's note for the agent (REQ-OWNERACT-021).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// How the owner's step went (REQ-OWNERACT-021).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Outcome {
    Done,
    Failed,
}

/// The longest owner note.
pub const NOTE_MAX: usize = 4000;

/// An owner note: at most [`NOTE_MAX`] characters, no control characters
/// other than newline, carriage return and tab (REQ-OWNERACT-021).
pub fn check_note(n: &str) -> Result<(), String> {
    if n.chars().count() > NOTE_MAX {
        return Err(format!("note: at most {NOTE_MAX} characters"));
    }
    if n.chars()
        .any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t'))
    {
        return Err("note: no control characters other than newline and tab".into());
    }
    Ok(())
}

/// At intake only (REQ-OWNERACT-023): a push item whose `done_when` is
/// branch-at must push exactly that commit to that branch, so its command
/// must contain `<sha>:refs/heads/<branch>`. Stored items are not re-checked.
pub fn check_push_refspec(a: &OwnerAction, done: &DoneWhen) -> Result<(), String> {
    if a.action != Action::Push {
        return Ok(());
    }
    let DoneWhen::BranchAt { branch, sha, .. } = done else {
        return Ok(());
    };
    let want = format!("{sha}:refs/heads/{branch}");
    if a.command.contains(&want) {
        Ok(())
    } else {
        Err(format!(
            "command: a push for branch-at must contain the refspec {want}; build it in bash or quote it, a shell modifier may have eaten part of it"
        ))
    }
}

/// The longest withdraw reason.
pub const WITHDRAW_REASON_MAX: usize = 200;

/// A withdraw reason: one line, 1 to [`WITHDRAW_REASON_MAX`] characters.
pub fn check_reason(r: &str) -> Result<(), String> {
    one_line("reason", r, WITHDRAW_REASON_MAX)?;
    match crate::visible::first_hidden(r) {
        Some(c) => Err(format!(
            "reason: {} does not show to the owner; remove it",
            crate::visible::code(c)
        )),
        None => Ok(()),
    }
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
    // REQ-OWNERACT-023: `--force-with-lease=<ref>:` with nothing after the
    // colon expects the branch not to exist
    let empty_lease = command.split_whitespace().any(|w| {
        w.trim_matches(|c| c == '\'' || c == '"')
            .strip_prefix("--force-with-lease=")
            .is_some_and(|v| v.ends_with(':'))
    });
    if empty_lease {
        out.push("expects the branch to be absent");
    }
    out
}
