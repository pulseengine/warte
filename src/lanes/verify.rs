//! Checking the evidence of a fix over the GitHub API before a finding stops
//! blocking (REQ-LANE-004). Read-only: an installation token of warte's
//! `[github_app]` limited to contents, actions and pull_requests read, for
//! this one check and dropped after it.

use super::{is_test_path, Evidence};
use serde_json::Value;
use std::collections::BTreeMap;

/// The read permissions the check and the scan ask for.
pub fn permissions() -> BTreeMap<String, String> {
    ["contents", "actions", "pull_requests"]
        .iter()
        .map(|k| (k.to_string(), "read".to_string()))
        .collect()
}

/// A GET against GitHub's REST API; Err is a reason fit to show the caller
/// (never the token).
pub async fn get(
    http: &reqwest::Client,
    api: &str,
    token: &str,
    path: &str,
) -> Result<Value, String> {
    let r = http
        .get(format!("{}{path}", api.trim_end_matches('/')))
        .bearer_auth(token)
        .header("Accept", "application/vnd.github+json")
        .header("X-GitHub-Api-Version", "2022-11-28")
        .send()
        .await
        .map_err(|_| "GitHub could not be reached".to_string())?;
    match r.status().as_u16() {
        200 => r
            .json()
            .await
            .map_err(|_| "GitHub's answer did not parse".to_string()),
        404 => Err("not found".into()),
        s => Err(format!("GitHub answered {s}")),
    }
}

fn run_repo(run: &Value) -> String {
    // compared with the finding's normalised repository (lowercase owner/name)
    super::norm_repo(run["repository"]["full_name"].as_str().unwrap_or_default())
}

/// Check `e` for a finding of `repo` whose default branch is
/// `default_branch`. Ok, or the first check that failed.
pub async fn evidence(
    http: &reqwest::Client,
    api: &str,
    token: &str,
    repo: &str,
    default_branch: &str,
    e: &Evidence,
) -> Result<(), String> {
    let commit = e.commit.to_ascii_lowercase();
    // 1. the fix is on the default branch
    let cmp = get(
        http,
        api,
        token,
        &format!("/repos/{repo}/compare/{default_branch}...{commit}"),
    )
    .await
    .map_err(|w| format!("commit {commit} is not on {default_branch} of {repo} ({w})"))?;
    if !matches!(cmp["status"].as_str(), Some("behind" | "identical")) {
        return Err(format!(
            "commit {commit} is not on {default_branch} of {repo}"
        ));
    }
    // 2. the red run: this repository, failed, its head commit changes a test
    let red = get(
        http,
        api,
        token,
        &format!("/repos/{repo}/actions/runs/{}", e.red_run),
    )
    .await
    .map_err(|w| format!("red_run {} is not a run of {repo} ({w})", e.red_run))?;
    if run_repo(&red) != repo {
        return Err(format!("red_run {} is not a run of {repo}", e.red_run));
    }
    if red["conclusion"].as_str() != Some("failure") {
        return Err(format!("red_run {} did not conclude failure", e.red_run));
    }
    let red_sha = red["head_sha"].as_str().unwrap_or_default();
    let head = get(
        http,
        api,
        token,
        &format!("/repos/{repo}/commits/{red_sha}"),
    )
    .await
    .map_err(|w| {
        format!(
            "red_run {}'s head commit could not be read ({w})",
            e.red_run
        )
    })?;
    let touches_test = head["files"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|f| f["filename"].as_str())
        .any(is_test_path);
    if !touches_test {
        return Err(format!(
            "red_run {}'s head commit changes no test path",
            e.red_run
        ));
    }
    // 3. the green run: same repository and head branch, after the red run,
    // at the fix or at the pull request head squashed into it
    let green = get(
        http,
        api,
        token,
        &format!("/repos/{repo}/actions/runs/{}", e.green_run),
    )
    .await
    .map_err(|w| format!("green_run {} is not a run of {repo} ({w})", e.green_run))?;
    if run_repo(&green) != repo {
        return Err(format!("green_run {} is not a run of {repo}", e.green_run));
    }
    if green["conclusion"].as_str() != Some("success") {
        return Err(format!(
            "green_run {} did not conclude success",
            e.green_run
        ));
    }
    if green["head_branch"].as_str().is_none() || green["head_branch"] != red["head_branch"] {
        return Err(format!(
            "green_run {} is not on red_run {}'s head branch",
            e.green_run, e.red_run
        ));
    }
    let at = |v: &Value| {
        v["created_at"]
            .as_str()
            .and_then(|t| chrono::DateTime::parse_from_rfc3339(t).ok())
            .map(|t| t.timestamp())
    };
    match (at(&red), at(&green)) {
        (Some(r), Some(g)) if g > r => {}
        _ => {
            return Err(format!(
                "green_run {} did not start after red_run {}",
                e.green_run, e.red_run
            ))
        }
    }
    let green_sha = green["head_sha"]
        .as_str()
        .unwrap_or_default()
        .to_ascii_lowercase();
    if green_sha != commit {
        let prs = get(
            http,
            api,
            token,
            &format!("/repos/{repo}/commits/{commit}/pulls"),
        )
        .await
        .map_err(|w| format!("the pull requests of commit {commit} could not be read ({w})"))?;
        let squashed = prs.as_array().into_iter().flatten().any(|p| {
            p["head"]["sha"]
                .as_str()
                .is_some_and(|s| s.to_ascii_lowercase() == green_sha)
        });
        if !squashed {
            return Err(format!(
            "green_run {} is neither at {commit} nor at the head of the pull request merged as it",
            e.green_run
        ));
        }
    }
    // 4. the red run's head is an ancestor of the green run's: the fix was
    // made on top of the failing test, not beside it
    let red_sha = red_sha.to_ascii_lowercase();
    if !is_sha(&red_sha) || !is_sha(&green_sha) {
        return Err("a run's head commit is not a SHA".into());
    }
    let anc = get(
        http,
        api,
        token,
        &format!("/repos/{repo}/compare/{red_sha}...{green_sha}"),
    )
    .await
    .map_err(|w| {
        format!(
            "red_run {}'s head could not be compared with green_run {}'s ({w})",
            e.red_run, e.green_run
        )
    })?;
    if !matches!(anc["status"].as_str(), Some("ahead" | "identical")) {
        return Err(format!(
            "green_run {}'s head does not descend from red_run {}'s head",
            e.green_run, e.red_run
        ));
    }
    Ok(())
}

fn is_sha(s: &str) -> bool {
    (7..=64).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_hexdigit())
}
