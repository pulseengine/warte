//! Finding release candidates (REQ-LANE-001, REQ-LANE-002): per scan, one
//! GitHub GraphQL search for the open pull requests of each configured
//! account, then for each new head commit on a pull request to the default
//! branch at most one `GET /repos/{r}/pulls/{n}/files`, within
//! `max_file_checks_per_hour` fleet-wide and never twice for one head.
//!
//! warte reads with its own `[github_app]`: an installation token per
//! account, limited to contents, actions and pull_requests read
//! ([`super::verify::permissions`]), minted for one scan and dropped.

use super::store::Store;
use super::{cadence_runs, is_version_bump, skip_reason, ChangedFile, LanesConfig, Status};
use serde_json::{json, Value};

/// One open pull request from the search.
#[derive(Debug, Clone, PartialEq)]
pub struct OpenPr {
    pub repo: String,
    pub number: i64,
    pub head_sha: String,
    pub head_ref: String,
    pub base_ref: String,
    pub default_branch: String,
    pub author: String,
}

/// What one scan did, for the log and the tests.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Scanned {
    pub prs: usize,
    pub file_checks: u32,
    pub queued: u32,
    pub skipped: u32,
    pub moved: u32,
    pub withdrawn: u32,
    /// Heads left for a later scan: the hourly file checks were used up.
    pub deferred: u32,
    pub errors: Vec<String>,
}

const QUERY: &str = "query($q: String!) { search(query: $q, type: ISSUE, first: 100) { nodes { ... on PullRequest { number headRefOid headRefName baseRefName author { login } repository { nameWithOwner defaultBranchRef { name } } } } } }";

/// The GraphQL endpoint for a REST API base: `https://api.github.com` →
/// `/graphql`; a GitHub Enterprise `…/api/v3` → `…/api/graphql`.
pub fn graphql_url(api: &str) -> String {
    let a = api.trim_end_matches('/');
    match a.strip_suffix("/api/v3") {
        Some(host) => format!("{host}/api/graphql"),
        None => format!("{a}/graphql"),
    }
}

/// The open pull requests of the search answer.
pub fn parse_search(v: &Value) -> Vec<OpenPr> {
    v["data"]["search"]["nodes"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|n| {
            Some(OpenPr {
                repo: super::norm_repo(n["repository"]["nameWithOwner"].as_str()?),
                number: n["number"].as_i64()?,
                head_sha: n["headRefOid"].as_str()?.to_string(),
                head_ref: n["headRefName"].as_str()?.to_string(),
                base_ref: n["baseRefName"].as_str()?.to_string(),
                default_branch: n["repository"]["defaultBranchRef"]["name"]
                    .as_str()?
                    .to_string(),
                author: n["author"]["login"]
                    .as_str()
                    .unwrap_or_default()
                    .to_string(),
            })
        })
        .filter(|p| crate::ghtoken::valid_repo(&p.repo) && p.number > 0)
        .collect()
}

async fn search(
    http: &reqwest::Client,
    api: &str,
    token: &str,
    account: &str,
) -> Result<Vec<OpenPr>, String> {
    let q = format!("is:pr is:open archived:false user:{account} sort:updated-desc");
    let r = http
        .post(graphql_url(api))
        .bearer_auth(token)
        .json(&json!({"query": QUERY, "variables": {"q": q}}))
        .send()
        .await
        .map_err(|_| format!("{account}: GitHub could not be reached"))?;
    let status = r.status();
    let v: Value = r
        .json()
        .await
        .map_err(|_| format!("{account}: GitHub answered {status} without JSON"))?;
    if !status.is_success() {
        return Err(format!("{account}: GitHub refused the search ({status})"));
    }
    if let Some(e) = v.get("errors") {
        return Err(format!("{account}: {}", crate::reviews::graphql_error(e)));
    }
    Ok(parse_search(&v))
}

/// One scan. The caller holds the clock (`now`).
pub async fn scan_once(
    http: &reqwest::Client,
    cfg: &LanesConfig,
    app: &crate::ghtoken::GithubAppConfig,
    store: &Store,
    now: i64,
) -> Scanned {
    let mut out = Scanned::default();
    let api = app.api_base.clone();
    for account in &cfg.accounts {
        let token = match crate::ghtoken::installation_token_with(
            http,
            app,
            account,
            super::verify::permissions(),
            now,
        )
        .await
        {
            Ok(t) => t,
            Err(e) => {
                out.errors.push(format!("{account}: {e}"));
                continue;
            }
        };
        let prs = match search(http, &api, &token, account).await {
            Ok(p) => p,
            Err(e) => {
                out.errors.push(e);
                continue;
            }
        };
        out.prs += prs.len();
        for pr in prs {
            if pr.base_ref != pr.default_branch
                || skip_reason(cfg, &pr.repo, &pr.author, &pr.head_ref).is_some()
            {
                continue;
            }
            // unread, the pull request waits for the next scan
            let known = async {
                let lanes = store.lanes_of_pr(&pr.repo, pr.number).await?;
                let checked = store.head_checked(&pr.repo, &pr.head_sha).await?;
                Ok::<_, sqlx::Error>((lanes, checked))
            };
            let (lanes, checked) = match known.await {
                Ok(k) => k,
                Err(e) => {
                    tracing::warn!(error = %e, "lanes: a pull request's lanes could not be read");
                    out.deferred += 1;
                    continue;
                }
            };
            let queued = lanes.iter().find(|l| l.status == "queued");
            // a lane started, ended or skipped: this pull request is decided
            if lanes
                .iter()
                .any(|l| !matches!(l.status.as_str(), "queued" | "withdrawn"))
            {
                continue;
            }
            if checked || queued.is_some_and(|l| l.head_sha == pr.head_sha) {
                continue;
            }
            if store.checks_last_hour(now).await >= cfg.max_file_checks_per_hour {
                out.deferred += 1;
                continue;
            }
            // the head is recorded, and counted against the cap, before the
            // call; a failed call is a call and the head is not asked again.
            // If it cannot be recorded, the call is not made this scan.
            if let Err(e) = store
                .record_check(&pr.repo, &pr.head_sha, pr.number, now)
                .await
            {
                tracing::warn!(error = %e, "lanes: could not record a head check; skipping it");
                out.deferred += 1;
                continue;
            }
            out.file_checks += 1;
            let files = match files(http, &api, &token, &pr.repo, pr.number).await {
                Ok(f) => f,
                Err(e) => {
                    out.errors.push(format!("{}#{}: {e}", pr.repo, pr.number));
                    continue;
                }
            };
            let bump = is_version_bump(&files);
            store.set_bump(&pr.repo, &pr.head_sha, bump).await;
            match (queued, bump) {
                (Some(l), true) => {
                    if store
                        .move_queued(l.id, Some((&pr.head_sha, &pr.head_ref)), now)
                        .await
                    {
                        out.moved += 1;
                    }
                }
                (Some(l), false) => {
                    if store.move_queued(l.id, None, now).await {
                        out.withdrawn += 1;
                    }
                }
                (None, false) => {}
                (None, true) => {
                    let streak = store.streak(&pr.repo).await;
                    let skipped = store.skipped_since_run(&pr.repo).await;
                    // the head is not read again: unread, the candidate is
                    // queued, one review too many rather than one too few
                    let due = match (streak, skipped) {
                        (Ok(streak), Ok(skipped)) => cadence_runs(streak, skipped),
                        _ => true,
                    };
                    let status = if due {
                        out.queued += 1;
                        Status::Queued
                    } else {
                        out.skipped += 1;
                        Status::Skipped
                    };
                    store
                        .insert_lane(
                            &pr.repo,
                            pr.number,
                            &pr.head_sha,
                            &pr.head_ref,
                            &pr.base_ref,
                            status,
                            now,
                        )
                        .await;
                }
            }
        }
    }
    out
}

/// The first page (100) of a pull request's changed files: one request.
async fn files(
    http: &reqwest::Client,
    api: &str,
    token: &str,
    repo: &str,
    n: i64,
) -> Result<Vec<ChangedFile>, String> {
    let v = super::verify::get(
        http,
        api,
        token,
        &format!("/repos/{repo}/pulls/{n}/files?per_page=100"),
    )
    .await?;
    serde_json::from_value(v).map_err(|_| "the file list did not parse".to_string())
}

/// Scan every `interval_s`, and cap overdue lanes. Without `[lanes]` or
/// `[github_app]` it does not run.
pub fn spawn(state: crate::server::AppState) {
    let (Some(cfg), Some(app)) = (state.config.lanes.clone(), state.config.github_app.clone())
    else {
        return;
    };
    tokio::spawn(async move {
        let http = crate::tls::http()
            .user_agent(concat!("warte/", env!("CARGO_PKG_VERSION")))
            .timeout(std::time::Duration::from_secs(30))
            .build()
            .unwrap_or_default();
        let store = Store::new(state.db.pool().clone(), cfg.shadow_lanes);
        loop {
            let now = crate::hub::now();
            store.sweep(&cfg, now).await;
            let s = scan_once(&http, &cfg, &app, &store, now).await;
            tracing::info!(
                prs = s.prs,
                file_checks = s.file_checks,
                queued = s.queued,
                skipped = s.skipped,
                deferred = s.deferred,
                errors = s.errors.len(),
                "lanes: scan"
            );
            for e in &s.errors {
                tracing::warn!(error = %e, "lanes: scan");
            }
            super::kill::check(&state, &store, now).await;
            tokio::time::sleep(std::time::Duration::from_secs(cfg.interval_s.max(60))).await;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn graphql_url_for_github_and_enterprise() {
        assert_eq!(
            graphql_url("https://api.github.com"),
            "https://api.github.com/graphql"
        );
        assert_eq!(
            graphql_url("https://ghe.example/api/v3/"),
            "https://ghe.example/api/graphql"
        );
    }
}
