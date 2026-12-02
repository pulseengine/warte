//! The routing pass (REQ-ROUTE-001..004): every five minutes, the red
//! workflows from the ledger, the owners' acks from agent data, one
//! [`super::step`], and for each notice or escalation the run's failing jobs
//! and error lines read from GitHub.
//!
//! Read-only on repositories: every request to GitHub here is a GET with an
//! installation token limited to `actions`, `checks` and `pull_requests`
//! read ([`crate::ghtoken::routing_permissions`]). The token is minted only
//! for a pass that has something to read, and dropped with it.

use super::{Detail, Entry, Out, State};
use serde_json::Value;
use std::path::PathBuf;

/// Seconds between passes.
pub const INTERVAL_S: u64 = 300;
/// Days of the ledger a pass reads: a workflow stays red until a later run
/// passes, so the window is long.
pub const WINDOW_DAYS: i64 = 14;
/// The fix-PR search runs at most this often per red workflow.
pub const SEARCH_EVERY_S: i64 = 3600;
/// The flake counts are taken this often.
pub const FLAKE_EVERY_S: i64 = 3600;
/// Acks older than this are not read.
const ACK_DAYS: i64 = 30;

fn state_path(state: &crate::server::AppState) -> Option<PathBuf> {
    let s = &state.config;
    s.hub
        .as_ref()
        .map(|h| h.data_dir.clone())
        .or_else(|| s.github.as_ref().map(|g| g.data_dir.clone()))
        .map(|d| PathBuf::from(d).join("routing.json"))
}

/// Start the pass. Without `[routing]`, `[github_app]` and a ground station
/// it does not run.
pub fn spawn(state: crate::server::AppState, shared: super::Shared) {
    let (Some(cfg), Some(app), Some(path)) = (
        state.config.routing.clone(),
        state.config.github_app.clone(),
        state_path(&state),
    ) else {
        return;
    };
    if let Ok(mut s) = shared.lock() {
        *s = State::load(&path);
    }
    tokio::spawn(async move {
        let http = reqwest::Client::builder()
            .user_agent("warte")
            .timeout(std::time::Duration::from_secs(30))
            .build()
            .unwrap_or_default();
        loop {
            pass(&state, &cfg, &app, &http, &shared, &path).await;
            tokio::time::sleep(std::time::Duration::from_secs(INTERVAL_S)).await;
        }
    });
}

pub(crate) fn org_of(state: &crate::server::AppState) -> String {
    state
        .briefing
        .as_ref()
        .and_then(|b| b.latest())
        .map(|b| b.facts.org)
        .filter(|o| !o.is_empty())
        .or_else(|| state.config.hub.as_ref().map(|h| h.org.clone()))
        .or_else(|| state.config.github.as_ref().map(|g| g.org.clone()))
        .unwrap_or_default()
}

async fn acks(state: &crate::server::AppState, kind: &str, now: i64) -> Vec<(String, Value, i64)> {
    let since = chrono::DateTime::from_timestamp(now - ACK_DAYS * 86_400, 0)
        .map(|t| t.to_rfc3339())
        .unwrap_or_default();
    sqlx::query_as::<_, (String, String, String)>(
        "SELECT agent_id, content, captured_at FROM agent_data WHERE data_type = ? AND captured_at >= ? ORDER BY captured_at",
    )
    .bind(kind)
    .bind(since)
    .fetch_all(state.db.pool())
    .await
    .unwrap_or_default()
    .into_iter()
    .filter_map(|(a, c, t)| {
        let v = serde_json::from_str(&c).ok()?;
        let at = chrono::DateTime::parse_from_rfc3339(&t).ok()?.timestamp();
        Some((a, v, at))
    })
    .collect()
}

async fn put_row(state: &crate::server::AppState, agent: &str, kind: &str, content: &Value) {
    let r = sqlx::query(
        "INSERT INTO agent_data (id, agent_id, data_type, content, captured_at, instance_id) VALUES (?, ?, ?, ?, ?, ?)",
    )
    .bind(uuid::Uuid::now_v7().to_string())
    .bind(agent)
    .bind(kind)
    .bind(content.to_string())
    .bind(chrono::Utc::now().to_rfc3339())
    .bind(state.config.instance_id())
    .execute(state.db.pool())
    .await;
    if let Err(e) = r {
        tracing::error!(error = %e, "ci-red row");
    }
}

/// A GET to GitHub's API; the only verb this module sends to it.
async fn get(http: &reqwest::Client, base: &str, token: &str, path: &str) -> Option<Value> {
    let r = http
        .get(format!("{base}{path}"))
        .bearer_auth(token)
        .header("Accept", "application/vnd.github+json")
        .header("X-GitHub-Api-Version", "2022-11-28")
        .send()
        .await
        .ok()?;
    if !r.status().is_success() {
        tracing::warn!(status = r.status().as_u16(), "routing: GitHub read refused");
        return None;
    }
    r.json().await.ok()
}

/// The end of a job's log, as text. reqwest drops the token on the redirect
/// to the log's download host.
async fn log_tail(http: &reqwest::Client, base: &str, token: &str, path: &str) -> Option<String> {
    let r = http
        .get(format!("{base}{path}"))
        .bearer_auth(token)
        .header("X-GitHub-Api-Version", "2022-11-28")
        .send()
        .await
        .ok()?;
    if !r.status().is_success() {
        return None;
    }
    let b = r.bytes().await.ok()?;
    let cap = crate::incidents::LOG_TAIL;
    let b = if b.len() > cap {
        &b[b.len() - cap..]
    } else {
        &b[..]
    };
    Some(String::from_utf8_lossy(b).into_owned())
}

/// The run's head SHA, failing jobs and steps, and real error lines.
async fn detail(http: &reqwest::Client, base: &str, token: &str, org: &str, e: &Entry) -> Detail {
    let mut d = Detail::default();
    let Some(jobs) = get(
        http,
        base,
        token,
        &format!(
            "/repos/{org}/{}/actions/runs/{}/jobs?filter=latest&per_page=100",
            e.repo, e.run
        ),
    )
    .await
    else {
        return d;
    };
    d.sha = jobs["jobs"][0]["head_sha"]
        .as_str()
        .filter(|s| s.len() == 40 && s.bytes().all(|b| b.is_ascii_hexdigit()))
        .unwrap_or("")
        .to_string();
    for (job, step, id) in super::failing_jobs(&jobs["jobs"]) {
        d.jobs.push((job, step));
        if d.errors.len() >= super::MAX_ERRORS {
            continue;
        }
        let ann = get(
            http,
            base,
            token,
            &format!(
                "/repos/{org}/{}/check-runs/{id}/annotations?per_page=50",
                e.repo
            ),
        )
        .await
        .unwrap_or(Value::Null);
        let mut errs = super::errors_from_annotations(&ann);
        if errs.is_empty() {
            if let Some(log) = log_tail(
                http,
                base,
                token,
                &format!("/repos/{org}/{}/actions/jobs/{id}/logs", e.repo),
            )
            .await
            {
                errs = super::errors_from_log(&log);
            }
        }
        d.errors.extend(errs);
        d.errors.truncate(super::MAX_ERRORS);
    }
    d
}

async fn pass(
    state: &crate::server::AppState,
    cfg: &super::RoutingConfig,
    app: &crate::ghtoken::GithubAppConfig,
    http: &reqwest::Client,
    shared: &super::Shared,
    path: &std::path::Path,
) {
    let now = crate::hub::now();
    // no briefing yet: the public repositories and default branches are
    // unknown, so nothing is red rather than everything forgotten
    if state.briefing.as_ref().and_then(|b| b.latest()).is_none() {
        return;
    }
    let red = crate::dashboard::red_runs_within(state, now, WINDOW_DAYS).await;
    let agents = state.agents.list().await.unwrap_or_default();
    let org = org_of(state);
    let owners = super::owners(&agents, &org);
    let coordinator = agents
        .iter()
        .find(|a| a.name == cfg.coordinator)
        .map(|a| a.id.clone());
    let red_acks = acks(state, "ci-red-ack.v1", now).await;
    let mut st = shared.lock().map(|s| s.clone()).unwrap_or_default();
    let outs = super::step(
        &mut st,
        &red,
        &owners,
        &red_acks,
        cfg.escalate_after_h as i64 * 3600,
        now,
    );
    let due: Vec<String> = st
        .entries
        .iter()
        .filter(|(_, e)| {
            e.notified
                && e.answered.is_none()
                && e.searched_at.is_none_or(|t| now - t >= SEARCH_EVERY_S)
        })
        .map(|(k, _)| k.clone())
        .collect();
    if !outs.is_empty() || !due.is_empty() {
        let base = app.api_base.trim_end_matches('/').to_string();
        match crate::ghtoken::installation_token_with(
            http,
            app,
            &cfg.account,
            crate::ghtoken::routing_permissions(),
            now,
        )
        .await
        {
            Ok(token) => {
                for o in &outs {
                    let (key, to, why) = match o {
                        Out::Notify { agent, key } => (key, Some(agent.clone()), None),
                        Out::Escalate { key, why } => (key, coordinator.clone(), Some(*why)),
                    };
                    let Some(e) = st.entries.get(key).cloned() else {
                        continue;
                    };
                    let d = detail(http, &base, &token, &org, &e).await;
                    match to {
                        Some(agent) => {
                            put_row(
                                state,
                                &agent,
                                "ci-red.v1",
                                &super::notice(&e, &org, &d, why),
                            )
                            .await
                        }
                        None => tracing::warn!(
                            repo = %e.repo,
                            "routing: no coordinator agent registered; the escalation shows on the attention strip only"
                        ),
                    }
                }
                for k in due {
                    let Some(e) = st.entries.get_mut(&k) else {
                        continue;
                    };
                    e.searched_at = Some(now);
                    let q = format!(
                        "/search/issues?q=repo:{org}/{}+is:pr+is:open+{}+in:body&per_page=10",
                        e.repo, e.run
                    );
                    if let Some(v) = get(http, &base, &token, &q).await {
                        if let Some(n) = v["items"].as_array().and_then(|items| {
                            items
                                .iter()
                                .find(|pr| {
                                    super::trusted_author(pr)
                                        && super::names_run(pr, e.run, e.since)
                                })
                                .and_then(|pr| pr["number"].as_u64())
                        }) {
                            e.answered = Some("fix-pr".into());
                            e.fix_pr = Some(n);
                        }
                    }
                }
            }
            Err(err) => {
                tracing::warn!(error = %err, "routing: no App token this pass");
                // nothing was sent: keep the old state so the next pass sends it
                if !outs.is_empty() {
                    return;
                }
            }
        }
    }
    // flake rate (REQ-FLAKE-001..003): from the ledger alone, once an hour
    if st.flake.counted_at.is_none_or(|t| now - t >= FLAKE_EVERY_S) {
        if let Some(hub) = state.hub.clone() {
            let day = crate::hub::report::day_of;
            let (from, until) = (day(now - super::flaky::WINDOW_DAYS * 86_400), day(now));
            let recs = tokio::task::spawn_blocking(move || hub.ledger_days(&from, &until))
                .await
                .unwrap_or_default();
            let counts = super::flaky::count(&recs, now);
            let facks = acks(state, "flake-report-ack.v1", now).await;
            let org = org_of(state);
            let outs = super::flaky::step(&mut st.flake, counts, &owners, &facks, now);
            st.flake.counted_at = Some(now);
            for o in outs {
                let (to, row) = match &o {
                    super::flaky::FlakeOut::Report { agent, repo } => (
                        Some(agent.clone()),
                        super::flaky::report(repo, &st.flake.counts, &org, None),
                    ),
                    super::flaky::FlakeOut::Escalate { repo, why } => (
                        coordinator.clone(),
                        super::flaky::report(repo, &st.flake.counts, &org, Some(why)),
                    ),
                    super::flaky::FlakeOut::Infra => (
                        coordinator.clone(),
                        super::flaky::infra_report(&st.flake.counts),
                    ),
                };
                match to {
                    Some(a) => put_row(state, &a, "flake-report.v1", &row).await,
                    None => tracing::warn!("routing: no coordinator agent for a flake report"),
                }
            }
        }
    }
    if let Ok(b) = serde_json::to_vec_pretty(&st) {
        let tmp = path.with_extension("json.tmp");
        if std::fs::write(&tmp, b).is_ok() {
            let _ = std::fs::rename(&tmp, path);
        }
    }
    if let Ok(mut s) = shared.lock() {
        *s = st;
    }
}
