//! When warte may merge an approved workflow change: never on the owner's
//! approval alone. The pull request's head must be exactly the approved
//! commit, the owner must have approved that commit on GitHub too, and every
//! required check must have run on it and succeeded. A job skipped by its
//! condition reports success to GitHub's required-check rule, so warte reads
//! each check run's own conclusion and treats skipped as not passed.

use serde_json::Value;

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

/// A required check as the default branch's protection names it.
#[derive(Debug, Clone, PartialEq)]
pub struct Required {
    pub context: String,
    /// The App it must come from, when the rule pins one.
    pub app: Option<String>,
}

/// The checks a branch requires, from its rulesets (`rules/branches/{b}`) and
/// its classic protection (`branches/{b}`) together: a repository may use
/// either or both. An answer without the expected fields is an error, never
/// "nothing is required".
pub fn required_of(rules: &[Value], branch: &Value) -> Result<Vec<Required>, String> {
    let unread = || "the branch's required checks could not be read".to_string();
    if rules.iter().any(|r| r["type"] == "workflows") {
        return Err("the branch requires workflows by a ruleset, which warte cannot judge".into());
    }
    let mut out: Vec<Required> = Vec::new();
    let mut add = |c: &Value, context: Option<&str>, app: &str| {
        let r = Required {
            context: context.ok_or_else(unread)?.to_string(),
            // null or -1, or absent in a ruleset: any App may report it
            app: match &c[app] {
                Value::Null => None,
                v => Some(v.as_i64().ok_or_else(unread)?)
                    .filter(|i| *i > 0)
                    .map(|i| i.to_string()),
            },
        };
        if !out.contains(&r) {
            out.push(r);
        }
        Ok::<(), String>(())
    };
    for r in rules
        .iter()
        .filter(|r| r["type"] == "required_status_checks")
    {
        let list = r["parameters"]["required_status_checks"].as_array();
        for c in list.ok_or_else(unread)? {
            add(c, c["context"].as_str(), "integration_id")?;
        }
    }
    let classic = &branch["protection"]["required_status_checks"];
    let names = classic["contexts"].as_array().ok_or_else(unread)?;
    // the two lists must name the same checks, each with its App or null
    let odd = |c: &Value| c.get("app_id").is_none() || !names.contains(&c["context"]);
    if classic["checks"]
        .as_array()
        .is_some_and(|l| l.iter().any(odd))
    {
        return Err(unread());
    }
    for name in names {
        // `checks` says which App; without an entry that is unknown
        let list = classic["checks"].as_array().ok_or_else(unread)?;
        let mut of_name = list.iter().filter(|c| c["context"] == *name).peekable();
        of_name.peek().ok_or_else(unread)?;
        for c in of_name {
            add(c, name.as_str(), "app_id")?;
        }
    }
    Ok(out)
}

/// What warte read from GitHub about the pull request.
#[derive(Debug, Clone)]
pub struct PullState {
    pub head_sha: String,
    pub open: bool,
    /// GitHub merged it, whoever asked for that.
    pub merged: bool,
    /// Who asked for the merge, as GitHub names them.
    pub merged_by: Option<String>,
    /// It would go into another branch than the approved one.
    pub base_changed: bool,
    /// GitHub cannot merge it as it is.
    pub conflicts: bool,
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
    /// Already merged, as approved: only the record is missing.
    Merged,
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
    if pr.merged && pr.head_sha == approved_sha && !pr.base_changed {
        return Verdict::Merged;
    }
    if pr.merged {
        return Verdict::Return("the pull request was merged, but not as approved".into());
    }
    if !pr.open {
        return Verdict::Return("the pull request is closed".into());
    }
    if pr.head_sha != approved_sha {
        return Verdict::Return(format!(
            "the head moved to {} after approval; submit again",
            short(&pr.head_sha)
        ));
    }
    if pr.base_changed {
        return Verdict::Return("the base branch changed after approval; submit again".into());
    }
    if pr.conflicts {
        return Verdict::Return(
            "the branch conflicts with its base; rebase and submit again".into(),
        );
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
