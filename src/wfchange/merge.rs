//! When warte may merge an approved workflow change: never on the owner's
//! approval alone. The pull request's head must be exactly the approved
//! commit, the owner must have approved that commit on GitHub too, and every
//! required check must have run on it and succeeded. A job skipped by its
//! condition reports success to GitHub's required-check rule, so warte reads
//! each check run's own conclusion and treats skipped as not passed.

/// One check run or commit status on the head commit.
#[derive(Debug, Clone)]
pub struct Check {
    pub name: String,
    /// The App that reported it (check runs); None for a commit status.
    pub app: Option<String>,
    /// queued, in_progress, completed (check runs); pending, success,
    /// failure, error (statuses).
    pub status: String,
    /// success, failure, neutral, cancelled, skipped, timed_out,
    /// action_required, stale; None while running.
    pub conclusion: Option<String>,
}

/// A required check as the default branch's rules name it.
#[derive(Debug, Clone)]
pub struct Required {
    pub context: String,
    /// The App it must come from, when the rule pins one.
    pub app: Option<String>,
}

/// What warte read from GitHub about the pull request.
#[derive(Debug, Clone)]
pub struct PullState {
    pub head_sha: String,
    pub open: bool,
    /// The base branch moved past the PR's base since it was created.
    pub behind: bool,
    /// The repository puts merges through a merge queue.
    pub merge_queue: bool,
    /// The newest review state per reviewer login, with the commit it was given on.
    pub reviews: Vec<(String, String, String)>,
    pub required: Vec<Required>,
    pub checks: Vec<Check>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Verdict {
    /// Merge now, pinned to the approved head.
    Merge,
    /// Add it to the merge queue, pinned to the approved head.
    Enqueue,
    /// Not yet: something is still running or the owner has not reviewed.
    Wait(String),
    /// Never with this commit: back to the session with the reason.
    Return(String),
}

fn passed(c: &Check) -> bool {
    match &c.app {
        Some(_) => c.status == "completed" && c.conclusion.as_deref() == Some("success"),
        None => c.status == "success",
    }
}

fn running(c: &Check) -> bool {
    match &c.app {
        Some(_) => c.status != "completed",
        None => c.status == "pending",
    }
}

/// The merge rule. `owner` is the owner's GitHub login.
pub fn verdict(approved_sha: &str, owner: &str, pr: &PullState) -> Verdict {
    if !pr.open {
        return Verdict::Return("the pull request is closed".into());
    }
    if pr.head_sha != approved_sha {
        return Verdict::Return(format!(
            "the head moved to {} after approval; submit again",
            short(&pr.head_sha)
        ));
    }
    if pr.behind {
        return Verdict::Return("the branch is behind its base; rebase and submit again".into());
    }
    if pr.required.is_empty() {
        return Verdict::Return(
            "the default branch requires no checks; warte merges only behind checks".into(),
        );
    }
    // Any failure on the head stops it, required or not.
    for c in &pr.checks {
        if c.status == "completed" || c.app.is_none() {
            let bad = match &c.app {
                Some(_) => !matches!(
                    c.conclusion.as_deref(),
                    Some("success" | "skipped" | "neutral")
                ),
                None => matches!(c.status.as_str(), "failure" | "error"),
            };
            if bad {
                return Verdict::Return(format!("check {} did not pass", c.name));
            }
        }
    }
    for r in &pr.required {
        let mine: Vec<&Check> = pr
            .checks
            .iter()
            .filter(|c| c.name == r.context && (r.app.is_none() || c.app == r.app))
            .collect();
        if mine.is_empty() {
            return Verdict::Wait(format!("required check {} has not reported", r.context));
        }
        if mine.iter().any(|c| running(c)) {
            return Verdict::Wait(format!("required check {} is still running", r.context));
        }
        if !mine.iter().all(|c| passed(c)) {
            return Verdict::Return(format!(
                "required check {} did not run to success (skipped or neutral is not a pass)",
                r.context
            ));
        }
    }
    if pr.checks.iter().any(running) {
        return Verdict::Wait("a check is still running".into());
    }
    let owner_ok = pr
        .reviews
        .iter()
        .any(|(login, state, sha)| login == owner && state == "APPROVED" && sha == approved_sha);
    if let Some((_, state, _)) = pr
        .reviews
        .iter()
        .find(|(l, s, _)| l == owner && s == "CHANGES_REQUESTED")
    {
        return Verdict::Return(format!("the owner's review on GitHub is {state}"));
    }
    if !owner_ok {
        return Verdict::Wait("the owner's review on GitHub of this commit".into());
    }
    if pr.merge_queue {
        Verdict::Enqueue
    } else {
        Verdict::Merge
    }
}

fn short(sha: &str) -> &str {
    &sha[..sha.len().min(12)]
}
