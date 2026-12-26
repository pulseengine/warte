//! API routes.

use crate::agent::{Agent, RegisterRequest};
use crate::names::Names;
use crate::server::AppState;
use axum::{
    extract::{Path, Query, State},
    http::StatusCode,
    response::IntoResponse,
    routing::{get, post},
    Json, Router,
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

/// Build all API routes.
pub fn build_routes() -> Router<AppState> {
    // Mutating routes — require authentication
    let mutating_routes = Router::new()
        .route("/agents/register", post(register_agent))
        .route("/agents/{id}/heartbeat", post(agent_heartbeat))
        .route("/agents/{id}/github-token", post(api_github_token))
        .route("/agents/{id}/inbox", post(api_agent_inbox))
        .route("/agents/{id}/inbox/ack", post(api_agent_inbox_ack))
        // held until one of the agent's decisions is answered (REQ-DECIDE-011)
        .route("/agents/{id}/answers/wait", post(api_agent_answers_wait))
        .route("/agents/{id}/owner-actions", post(api_agent_owner_action))
        .route(
            "/agents/{id}/decisions/recorded",
            post(api_agent_decision_recorded),
        )
        .route("/agents/{id}/rerun", post(api_agent_rerun))
        .route("/agents/{id}/day-note", post(crate::daynote::routes::write))
        .route(
            "/agents/{id}/day-note/goal",
            post(crate::daynote::routes::propose),
        )
        .route(
            "/agents/{id}/day-note/ask",
            post(crate::daynote::routes::ask),
        )
        .route(
            "/agents/{id}/day-note/read",
            post(crate::daynote::routes::read),
        )
        .route(
            "/agents/{id}/next-release",
            post(crate::daynote::routes::next_release),
        )
        .route(
            "/agents/{id}/week-answer",
            post(crate::daynote::routes::answer),
        )
        .route(
            "/agents/{id}/week-answers/read",
            post(crate::daynote::routes::read_answers),
        )
        .route("/day-note", post(crate::daynote::routes::owner))
        .route(
            "/agents/{id}/workflow-changes",
            post(crate::wfchange::routes::submit),
        )
        .route(
            "/agents/{id}/workflow-changes/list",
            post(crate::wfchange::routes::list),
        )
        .route(
            "/agents/{id}/workflow-push/claim",
            post(crate::wfchange::routes::claim),
        )
        .route(
            "/agents/{id}/workflow-push/bundle",
            post(crate::wfchange::routes::bundle),
        )
        .route(
            "/agents/{id}/workflow-push/report",
            post(crate::wfchange::routes::report),
        )
        .route(
            "/workflow-changes/challenge",
            post(crate::wfchange::routes::challenge),
        )
        .route(
            "/workflow-changes/approve",
            post(crate::wfchange::routes::approve),
        )
        .route(
            "/workflow-changes/refuse",
            post(crate::wfchange::routes::refuse),
        )
        .route(
            "/workflow-changes/enrol",
            post(crate::wfchange::routes::enrol),
        )
        .route(
            "/agents/{id}/owner-actions/list",
            post(api_agent_owner_actions),
        )
        .route(
            "/agents/{id}/owner-actions/withdraw",
            post(api_agent_owner_action_withdraw),
        )
        // a repository's session and its adversarial findings (REQ-LANE-004)
        .route(
            "/agents/{id}/findings",
            post(crate::lanes::routes::agent_list),
        )
        .route(
            "/agents/{id}/findings/accept",
            post(crate::lanes::routes::agent_accept),
        )
        .route(
            "/agents/{id}/findings/fixed",
            post(crate::lanes::routes::agent_fixed),
        )
        // the adversarial lane runner (REQ-LANE-003)
        .route("/lanes/{id}/start", post(crate::lanes::routes::start))
        .route(
            "/lanes/{id}/report",
            post(crate::lanes::routes::report)
                .layer(axum::extract::DefaultBodyLimit::max(crate::lanes::MAX_BODY)),
        )
        .route("/agents/{id}/data", post(capture_data))
        .route("/access/grant", post(grant_access))
        .route("/access/revoke", post(revoke_access))
        // a workstation job replaces the notional-cost report whole (REQ-COSTS-001);
        // GET serves it. Larger than axum's 2 MB default: a report carries every session.
        .route(
            "/costs",
            get(api_costs)
                .post(api_costs_post)
                .layer(axum::extract::DefaultBodyLimit::max(crate::costs::MAX_BODY)),
        )
        // the briefing (REQ-BRIEF-001..003): the latest or one period, the
        // facts a model run reads, and its text, checked against them
        .route("/briefing", get(api_briefing).post(api_briefing_post))
        .route("/briefing/facts", get(api_briefing_facts))
        // issues people opened, for the run that replies (REQ-TRIAGE-001/002)
        .route("/triage", get(api_triage))
        .route("/triage/done", post(api_triage_done))
        .route("/news", get(api_news))
        .route("/north-star", get(api_north_star))
        .route("/way/files/{sha256}", get(crate::way::routes::file))
        .route("/news/sources", get(api_news_sources))
        .route("/news/state", post(api_news_state))
        // a workstation job replaces its source's skill-usage report whole
        // (REQ-SKILLS-001); GET serves the latest per source.
        .route(
            "/skill-usage",
            get(api_skill_usage).post(api_skill_usage_post).layer(
                axum::extract::DefaultBodyLimit::max(crate::skills::MAX_BODY),
            ),
        );

    // Read-only routes — public (rate-limited at edge proxy)
    let read_routes = Router::new()
        .route("/health", get(health))
        .route("/agents", get(list_agents))
        .route("/agents/{id}", get(get_agent))
        .route("/agents/{id}/data", get(query_data))
        .route("/access/list/{agent_id}", get(list_access))
        .route("/dashboard/overview", get(dashboard_overview))
        // Agents: machine-readable queue and PR admission (#55)
        .route("/queue", get(api_queue))
        .route("/admission", get(api_admission))
        .route("/admission/trace", get(api_admission_trace))
        .route("/requeue", get(api_requeue))
        .route("/requeue/clear", post(api_requeue_clear))
        .route("/alerts/triage/pending", get(api_alert_triage_pending))
        .route("/alerts/triage/verdict", post(api_alert_triage_verdict))
        .route("/alerts/owner-verdict", post(api_alert_owner_verdict))
        .route("/lanes", get(crate::lanes::routes::list))
        .route("/lanes/pending", get(crate::lanes::routes::pending))
        .route(
            "/lanes/findings/accept",
            post(crate::lanes::routes::owner_accept),
        )
        .route(
            "/lanes/findings/reject",
            post(crate::lanes::routes::owner_reject),
        )
        .route(
            "/lanes/findings/close",
            post(crate::lanes::routes::owner_close),
        )
        .route(
            "/lanes/findings/fixed",
            post(crate::lanes::routes::owner_fixed),
        )
        .route("/watch", get(api_watch))
        .route("/eta", get(api_eta))
        .route("/history/fleet", get(api_history_fleet))
        .route("/status.md", get(api_status_md))
        .route("/report", get(api_report))
        .route("/report.md", get(api_report_md))
        .route("/machines", get(api_machines))
        .route("/history/machines", get(api_history_hosts))
        .route("/history/machines/{host}/metrics", get(api_history_metrics))
        .route("/history/machines/{host}/series", get(api_history_series))
        .route("/fleet", get(api_fleet))
        .route("/airport", get(api_airport))
        .route("/display/ask", post(crate::display::routes::ask))
        .route("/display/claim", post(crate::display::routes::claim))
        .route("/display/confirm", post(crate::display::routes::confirm))
        .route("/display/withdraw", post(crate::display::routes::withdraw))
        .route("/jobs", get(api_jobs))
        .route("/probe/enroll", post(api_probe_enroll))
        .route("/probe/report", post(api_probe_report))
        .route("/probe/renew", post(api_probe_renew))
        // temper's report as CCSDS packets: up to 1 MiB, base64 in JSON
        .route(
            "/probe/feed/temper",
            post(api_probe_feed_temper).layer(axum::extract::DefaultBodyLimit::max(3 << 20)),
        )
        // a host's security findings, the same signed transport (REQ-FINDINGS-001)
        .route(
            "/probe/feed/security",
            post(api_probe_feed_security).layer(axum::extract::DefaultBodyLimit::max(3 << 20)),
        )
        .route("/security/accept", post(api_security_accept))
        .route("/compliance", get(api_compliance))
        .route("/pressure", get(api_pressure))
        .route("/forecast", get(api_forecast))
        .route("/canaries", get(api_canaries))
        .route("/expiry", get(api_expiry))
        .route("/ci-health", get(api_ci_health))
        .route("/runner-usage", get(api_runner_usage))
        .route("/attention", get(api_attention_get).put(api_attention_put))
        .route("/architecture", get(api_architecture))
        .route("/glance", get(api_glance))
        .route("/reviews", get(api_reviews))
        .route("/outside", get(api_outside))
        .route("/ci-red", get(api_ci_red))
        .route("/ci-flaky", get(api_ci_flaky))
        .route("/owner-actions", get(api_owner_actions))
        .route(
            "/owner-actions/done",
            axum::routing::post(api_owner_action_done),
        )
        .route(
            "/owner-actions/undo",
            axum::routing::post(api_owner_action_undo),
        )
        .route(
            "/owner-actions/reopen",
            axum::routing::post(api_owner_action_reopen),
        )
        .route(
            "/decisions/answer",
            axum::routing::post(api_decisions_answer),
        )
        .route("/decisions/star", axum::routing::post(api_decision_star))
        .route("/reviews/done", axum::routing::post(api_reviews_done))
        .route("/reviews/refresh", axum::routing::post(api_reviews_refresh))
        .route(
            "/reports/seam-check",
            axum::routing::post(api_report_seam_check).layer(axum::extract::DefaultBodyLimit::max(
                crate::reports::MAX_BYTES + 1024,
            )),
        )
        .route("/incidents", get(api_incidents))
        .route("/operator", get(api_operator))
        .route("/openapi.json", get(api_openapi));
    // /api/ws and /api/events are not mounted: they broadcast agent and
    // access events without authentication, and nothing uses them (agents
    // use /api/watch). They return with auth in v1.5.0 (REQ-REALTIME-001).

    Router::new()
        .nest("/api", read_routes.merge(mutating_routes))
        // Dashboard HTML frontend
        .route("/", get(crate::dashboard::dashboard_page))
        .route("/dashboard.css", get(crate::dashboard::dashboard_css))
        .route("/htmx.min.js", get(crate::dashboard::htmx_js))
        .route("/idle.js", get(crate::dashboard::idle_js))
        .route(
            "/api/dashboard/overview-partial",
            get(crate::dashboard::overview_partial),
        )
        .route(
            "/api/dashboard/agents-partial",
            get(crate::dashboard::agents_partial),
        )
        .route(
            "/api/dashboard/ask-partial",
            // a read-only query: GET, so it needs no auth (REQ-API-002 covers mutations)
            get(crate::dashboard::ask_partial),
        )
        .route("/api/dashboard/ask-live", get(crate::dashboard::ask_live))
        .route(
            "/api/dashboard/queue-partial",
            get(crate::dashboard::queue_partial),
        )
        .route(
            "/api/dashboard/critical-path-partial",
            get(crate::dashboard::critical_path_partial),
        )
        .route(
            "/api/dashboard/resources-partial",
            get(crate::dashboard::resources_partial),
        )
        .route(
            "/api/dashboard/outages-partial",
            get(crate::dashboard::outages_partial),
        )
        .route(
            "/api/dashboard/friction-partial",
            get(crate::dashboard::friction_partial),
        )
        .route(
            "/api/dashboard/schedule-partial",
            get(crate::dashboard::schedule_partial),
        )
        .route(
            "/api/dashboard/ci-history-partial",
            get(crate::dashboard::ci_history_partial),
        )
        .route(
            "/api/dashboard/flaky-partial",
            get(crate::server::api::flaky_partial),
        )
        .route("/airport.js", get(crate::dashboard::airport_js))
        .route(
            "/api/dashboard/briefing-partial",
            get(crate::dashboard::briefing_partial),
        )
        .route(
            "/api/dashboard/airport-partial",
            get(crate::dashboard::airport_partial),
        )
        .route(
            "/api/dashboard/jobs-partial",
            get(crate::dashboard::jobs_partial),
        )
        .route(
            "/api/dashboard/machines-partial",
            get(crate::dashboard::machines_partial),
        )
        .route(
            "/api/dashboard/machine-history-partial",
            get(crate::dashboard::machine_history_partial),
        )
        .route(
            "/api/dashboard/compliance-partial",
            get(crate::dashboard::compliance_partial),
        )
        .route("/api/dashboard/nav-state", get(crate::dashboard::nav_state))
        .route(
            "/api/dashboard/north-star-partial",
            get(crate::dashboard::north_star_partial),
        )
        .route(
            "/api/dashboard/owner-actions-partial",
            get(owner_actions_partial),
        )
        .route("/api/dashboard/decisions-partial", get(decisions_partial))
        .route(
            "/api/dashboard/day-note-partial",
            get(crate::daynote::routes::partial),
        )
        .route("/api/dashboard/seams-partial", get(seams_partial))
        .route("/api/dashboard/reviews-partial", get(reviews_partial))
        .route("/api/dashboard/outside-partial", get(outside_partial))
        .route(
            "/api/dashboard/way-partial",
            get(crate::way::routes::partial),
        )
        .route(
            "/api/dashboard/releases-partial",
            get(crate::way::routes::releases),
        )
        .route("/api/dashboard/security-partial", get(security_partial))
        .route(
            "/api/dashboard/architecture-partial",
            get(crate::dashboard::architecture_partial),
        )
        .route(
            "/api/dashboard/attention-partial",
            get(crate::dashboard::attention_partial),
        )
        .route(
            "/api/dashboard/costs-partial",
            get(crate::dashboard::costs_partial),
        )
        .route(
            "/api/dashboard/skills-partial",
            get(crate::dashboard::skills_partial),
        )
        .route(
            "/api/dashboard/health-partial",
            get(crate::dashboard::health_partial),
        )
}

// ── Health ──────────────────────────────────────────────────────────

#[derive(Serialize)]
struct HealthResponse {
    status: String,
    instance_id: String,
    version: String,
    uptime_secs: u64,
    timestamp: DateTime<Utc>,
    /// Response bytes the GitHub ETag caches hold now (REQ-GHSRC-006).
    github_cache_bytes: u64,
    /// Entries dropped to keep those caches under their cap.
    github_cache_evictions: u64,
    /// The process's resident set and each long-lived store's size
    /// (REQ-MEM-001).
    memory: crate::memory::Memory,
}

// ── Agents: queue and admission (#55) ─────────────────────────────

fn plain(code: StatusCode, msg: &str) -> axum::response::Response {
    (code, msg.to_string()).into_response()
}

/// The hub's latest snapshot and when it arrived, or why there is none (a 503).
pub(crate) fn fleet(
    hub: Option<&crate::hub::Hub>,
) -> Result<(crate::hub::model::Snapshot, i64), &'static str> {
    let hub = hub.ok_or("no ground station configured")?;
    hub.snapshot().ok_or("no snapshot received yet")
}

async fn api_queue(
    State(state): State<AppState>,
    names: Names,
    Query(q): Query<std::collections::HashMap<String, String>>,
) -> axum::response::Response {
    let repo = q.get("repo").map(String::as_str);
    if repo.is_some_and(|r| !crate::admission::valid_repo(r)) {
        return plain(
            StatusCode::BAD_REQUEST,
            "repo must be a repository name without the org, e.g. spar",
        );
    }
    let hub = hub_for(&state, &names);
    match fleet(hub.as_ref()) {
        Ok((s, received)) => {
            let now = crate::hub::now();
            let mut v = crate::admission::queue(&s, received, now, repo);
            // no numbers about a name this reader may not see: 0 would read
            // as "nothing runs there"
            if repo.is_some_and(|r| !names.shows(r)) {
                v.repo = None;
            }
            if let Some(hub) = hub {
                match not_acquired_week(&hub, now, repo).await {
                    Ok(n) => v.not_acquired = n,
                    Err(e) => {
                        tracing::error!(error = %e, "jobs without a runner");
                        v.not_acquired_unread = true;
                    }
                }
            }
            Json(v).into_response()
        }
        Err(why) => plain(StatusCode::SERVICE_UNAVAILABLE, why),
    }
}

/// Not-acquired hosted jobs per pool and day, the last 7 UTC days (REQ-QUEUE-003).
async fn not_acquired_week(
    hub: &crate::hub::Hub,
    now: i64,
    repo: Option<&str>,
) -> anyhow::Result<Vec<crate::requeue::PoolDay>> {
    use crate::hub::report::day_of;
    let recs = hub
        .read_ledger(day_of(now - 6 * 86_400), day_of(now))
        .await?;
    Ok(crate::requeue::counts(&recs, repo))
}

async fn api_admission(
    State(state): State<AppState>,
    names: Names,
    Query(q): Query<std::collections::HashMap<String, String>>,
    headers: axum::http::HeaderMap,
) -> axum::response::Response {
    let Some(repo) = q.get("repo").filter(|r| crate::admission::valid_repo(r)) else {
        return plain(
            StatusCode::BAD_REQUEST,
            "repo is required: a repository name without the org",
        );
    };
    let Some(kind) = q.get("kind").and_then(|k| crate::admission::Kind::parse(k)) else {
        return plain(
            StatusCode::BAD_REQUEST,
            "kind must be one of docs, fix, feature, security, red-main, release",
        );
    };
    // a release waits on adversarial findings only, never on the queue
    // (REQ-LANE-005); the reason never says more than that one is open
    if kind == crate::admission::Kind::Release {
        // whether a finding is open is an answer about that repository, so
        // who may not see it is told to wait, whatever its name
        if !names.shows(repo) {
            return Json(crate::admission::release_unknown()).into_response();
        }
        let blocked = match &state.config.lanes {
            Some(c) => {
                crate::lanes::store::Store::new(state.db.pool().clone(), c.shadow_lanes)
                    .release_blocked(&crate::lanes::norm_repo(repo))
                    .await
            }
            None => false,
        };
        return Json(crate::admission::release(blocked)).into_response();
    }
    // the branch's trace, as `warte admit --trace` found it (REQ-QUEUE-006)
    let missing = match q.get("trace").map(String::as_str) {
        None => None,
        Some("ok") => Some(false),
        Some("missing") => Some(true),
        Some(_) => return plain(StatusCode::BAD_REQUEST, "trace must be ok or missing"),
    };
    let branch = match q.get("branch") {
        None => None,
        Some(b) if crate::admission::trace::valid_branch(b) => Some(b.as_str()),
        Some(_) => return plain(StatusCode::BAD_REQUEST, "branch is not a branch name"),
    };
    // counted only for a request with a valid warte agent token, and only for
    // a name it may see, whether or not the name exists (REQ-NAMES-002); the
    // verdict below answers either way (REQ-QUEUE-006)
    let counts = crate::auth::agent_of(&state.tokens, &headers).is_some()
        && names_for_agent(&state, &headers, names.clone()).shows(repo);
    if let (Some(m), true) = (missing, counts) {
        state.trace.record(repo, branch, m, crate::hub::now());
    }
    if missing == Some(true)
        && names.shows(repo)
        && state
            .config
            .admission
            .trace_blocking
            .iter()
            .any(|r| r == repo)
    {
        return Json(crate::admission::Admission {
            verdict: crate::admission::Verdict::Hold,
            reason: "trace missing: this repository requires a code change to cite its \
                     requirement or change its rivet artifact"
                .into(),
            recheck_s: None,
        })
        .into_response();
    }
    match fleet(hub_for(&state, &names).as_ref()) {
        Ok((s, received)) => {
            let mut a = crate::admission::admit(&s, received, crate::hub::now(), repo, kind);
            // "0 queued" would be a claim about a name this reader may not see
            let counts = matches!(
                kind,
                crate::admission::Kind::Docs | crate::admission::Kind::Fix
            );
            if counts && !names.shows(repo) {
                a.reason = crate::admission::NOT_SHOWN.into();
            }
            Json(a).into_response()
        }
        Err(why) => plain(StatusCode::SERVICE_UNAVAILABLE, why),
    }
}

/// Per repository over the last 30 days: admissions sent with a traced and
/// an untraced branch, the untraced share, and the branches flagged and then
/// fixed (REQ-QUEUE-006).
async fn api_admission_trace(
    State(state): State<AppState>,
    names: Names,
    headers: axum::http::HeaderMap,
) -> (axum::http::HeaderMap, Json<serde_json::Value>) {
    let names = names_for_agent(&state, &headers, names);
    let summary = state.trace.summary(crate::hub::now());
    let all = summary.len();
    let repos: serde_json::Map<String, serde_json::Value> = summary
        .into_iter()
        .filter(|(repo, _)| names.shows(repo))
        .map(|(repo, (ok, missing, fixed))| {
            let total = ok + missing;
            let pct = if total == 0 {
                serde_json::Value::Null
            } else {
                serde_json::json!((f64::from(missing) * 1000.0 / f64::from(total)).round() / 10.0)
            };
            (
                repo,
                serde_json::json!({"traced": ok, "missing": missing,
                        "missing_pct": pct, "flagged_then_fixed": fixed}),
            )
        })
        .collect();
    (
        omitted(all - repos.len()),
        Json(serde_json::json!({"days": crate::admission::trace::KEEP_DAYS, "repos": repos})),
    )
}

/// When a PR's or branch's next job starts: the ground station's estimate
/// from measured waits (REQ-SMITHY-005).
async fn api_eta(
    State(state): State<AppState>,
    names: Names,
    axum::extract::RawQuery(q): axum::extract::RawQuery,
) -> axum::response::Response {
    hub_for(&state, &names).map_or_else(no_hub, |h| h.eta_response(&q.unwrap_or_default()))
}

fn no_hub() -> axum::response::Response {
    plain(
        StatusCode::SERVICE_UNAVAILABLE,
        "no ground station configured",
    )
}

/// Per-minute fleet points, `hours=` 1 to 168 (REQ-SMITHY-006).
async fn api_history_fleet(
    State(state): State<AppState>,
    axum::extract::RawQuery(q): axum::extract::RawQuery,
) -> axum::response::Response {
    state
        .hub
        .as_ref()
        .map_or_else(no_hub, |h| h.history_response(&q.unwrap_or_default()))
}

/// Fleet status as Markdown, or one PR's start estimate (REQ-SMITHY-006).
async fn api_status_md(
    State(state): State<AppState>,
    names: Names,
    axum::extract::RawQuery(q): axum::extract::RawQuery,
) -> axum::response::Response {
    hub_for(&state, &names).map_or_else(no_hub, |h| h.status_md_response(&q.unwrap_or_default()))
}

/// The monthly conveyor-belt report as JSON (REQ-SMITHY-006).
async fn api_report(
    State(state): State<AppState>,
    names: Names,
    axum::extract::RawQuery(q): axum::extract::RawQuery,
) -> axum::response::Response {
    match hub_for(&state, &names) {
        Some(h) => h.report_response(q, false).await,
        None => no_hub(),
    }
}

/// The monthly conveyor-belt report as Markdown (REQ-SMITHY-006).
async fn api_report_md(
    State(state): State<AppState>,
    names: Names,
    axum::extract::RawQuery(q): axum::extract::RawQuery,
) -> axum::response::Response {
    match hub_for(&state, &names) {
        Some(h) => h.report_response(q, true).await,
        None => no_hub(),
    }
}

/// Long-poll: hold until the PR's or branch's CI state differs from `since`,
/// or `timeout` seconds pass. Without `since`, the state at the call is the
/// baseline.
async fn api_watch(
    State(state): State<AppState>,
    names: Names,
    Query(q): Query<std::collections::HashMap<String, String>>,
    req: axum::extract::Request,
) -> axum::response::Response {
    use crate::watch;
    let Some(repo) = q.get("repo").filter(|r| crate::admission::valid_repo(r)) else {
        return plain(
            StatusCode::BAD_REQUEST,
            "repo is required: a repository name without the org",
        );
    };
    let pr = match q.get("pr").map(|p| p.parse::<u32>()) {
        None => None,
        Some(Ok(n)) => Some(n),
        Some(Err(_)) => return plain(StatusCode::BAD_REQUEST, "pr must be a number"),
    };
    let branch = q.get("branch").map(String::as_str);
    if pr.is_some() == branch.is_some() || branch.is_some_and(|b| b.is_empty() || b.len() > 255) {
        return plain(
            StatusCode::BAD_REQUEST,
            "give exactly one of pr or branch (at most 255 bytes)",
        );
    }
    let since = q.get("since").map(String::as_str);
    if since.is_some_and(|c| !watch::valid_cursor(c)) {
        return plain(
            StatusCode::BAD_REQUEST,
            "since must be a cursor from a previous answer",
        );
    }
    let hold = match q.get("timeout").map(|t| t.parse::<u64>()) {
        None => watch::DEFAULT_HOLD_S,
        Some(Ok(t)) => t.min(watch::MAX_HOLD_S),
        Some(Err(_)) => return plain(StatusCode::BAD_REQUEST, "timeout must be seconds"),
    };
    let Some(hub) = hub_for(&state, &names) else {
        return plain(
            StatusCode::SERVICE_UNAVAILABLE,
            "no ground station configured",
        );
    };
    let peer = req
        .extensions()
        .get::<axum::extract::ConnectInfo<std::net::SocketAddr>>()
        .map(|c| c.0.ip());
    let xff = req
        .headers()
        .get("x-forwarded-for")
        .and_then(|v| v.to_str().ok());
    let _slot = match hub.watch_slots().take(watch::client_of(peer, xff)) {
        Ok(slot) => slot,
        Err(true) => {
            return plain(
                StatusCode::TOO_MANY_REQUESTS,
                "too many held watches from this client; retry later",
            )
        }
        Err(false) => {
            return plain(
                StatusCode::SERVICE_UNAVAILABLE,
                "too many watchers; retry later",
            )
        }
    };
    let mut tick = hub.subscribe();
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(hold);
    let mut baseline = since.map(String::from);
    loop {
        let Some((s, received)) = hub.snapshot_about(repo) else {
            return plain(StatusCode::SERVICE_UNAVAILABLE, "no snapshot received yet");
        };
        let p = watch::picture(&s, hub.org(), repo, pr, branch);
        let since = baseline.get_or_insert_with(|| p.cursor()).clone();
        let a = watch::answer(&p, &since, received, s.taken_at, crate::hub::now());
        if a.changed {
            return Json(a).into_response();
        }
        tokio::select! {
            r = tick.changed() => if r.is_err() { return Json(a).into_response() },
            _ = tokio::time::sleep_until(deadline) => return Json(a).into_response(),
        }
    }
}

/// Report fields `/api/machines` does not publish as they are, each on
/// purpose (REQ-PROBE-008: every field is exposed or listed here, checked by
/// a test). `tools` and `sessions` are published reduced.
pub const HIDDEN_REPORT_FIELDS: [&str; 5] = [
    // reduced to name, installed, version (no paths, no error output)
    "tools",
    // reduced to a count per agent (no pids, no directories, no activity)
    "sessions",
    // reduced: binaries' origins instead of paths, a count of what was not read
    "inventory",
    // published without error text (a count of what was not read)
    "health",
    // published without error text (a count of what was not read)
    "hardware",
];

/// What `/api/machines` publishes of a report. The read API has no auth
/// (warte#46), so it leaves out what only helps an attacker map a machine:
/// tool paths, tool error output, process ids and working directories.
pub fn public_report(r: &crate::probe::Report) -> serde_json::Value {
    let mut sessions: std::collections::BTreeMap<&str, usize> = Default::default();
    for s in &r.sessions {
        *sessions.entry(s.agent.as_str()).or_default() += 1;
    }
    serde_json::json!({
        "host": r.host,
        "taken_at": r.taken_at,
        // REQ-PROBE-013: shown only when it is a plain version string
        "probe_version": crate::probe::version::clean(&r.probe_version),
        "os": r.os,
        "uptime_s": r.uptime_s,
        "cpu": r.cpu,
        "memory": r.memory,
        "disks": r.disks,
        "tools": r.tools.iter().map(|t| serde_json::json!({
            "name": t.name,
            "installed": t.path.is_some(),
            "version": t.version,
        })).collect::<Vec<_>>(),
        "sessions": sessions,
        "io": r.io,
        "inventory": r.inventory.as_ref().map(crate::probe::inventory::public),
        "health": r.health.as_ref().map(crate::probe::health::public),
        "hardware": r.hardware.as_ref().map(crate::probe::hardware::public),
        // GB totals per kind per volume, no paths (REQ-PRESSURE-001)
        "pressure": r.pressure,
    })
}

/// The latest notional-cost report, or `report: null` before the first push.
async fn api_costs(State(state): State<AppState>) -> axum::response::Response {
    let Some(c) = state.costs.as_ref() else {
        return plain(
            StatusCode::SERVICE_UNAVAILABLE,
            "no ground station configured",
        );
    };
    let now = crate::hub::now();
    match c.latest() {
        Some(s) => Json(serde_json::json!({
            "label": crate::costs::LABEL,
            "received_at": s.received_at,
            "age_s": now - s.received_at,
            "stale": now - s.received_at > crate::costs::STALE_S
                || s.report.data_lag_days().is_some(),
            // the newest day with data: a fresh report can carry old data
            "data_through": s.report.data_through(),
            "data_lag_days": s.report.data_lag_days(),
            "report": s.report,
        }))
        .into_response(),
        None => Json(serde_json::json!({
            "label": crate::costs::LABEL,
            "received_at": null,
            "report": null,
            "rejected": c.rejected(),
        }))
        .into_response(),
    }
}

/// Replace the notional-cost report. The read API is public (warte#46), so a
/// report must hold numbers and names only: unknown fields and free text are
/// rejected with a 400 and nothing is stored.
async fn api_costs_post(
    State(state): State<AppState>,
    body: axum::body::Bytes,
) -> axum::response::Response {
    let Some(c) = state.costs.as_ref() else {
        return plain(
            StatusCode::SERVICE_UNAVAILABLE,
            "no ground station configured",
        );
    };
    let report: crate::costs::CostReport = match serde_json::from_slice(&body) {
        Ok(r) => r,
        Err(e) => return plain(StatusCode::BAD_REQUEST, &format!("not a costs report: {e}")),
    };
    if let Err(why) = report.validate() {
        return plain(StatusCode::BAD_REQUEST, &why);
    }
    let sessions = report.sessions.len();
    match c.record(report, crate::hub::now()) {
        Ok(()) => (
            StatusCode::CREATED,
            Json(serde_json::json!({ "stored": true, "sessions": sessions })),
        )
            .into_response(),
        Err(e) => {
            tracing::error!(error = %e, "failed to store the costs report");
            plain(
                StatusCode::INTERNAL_SERVER_ERROR,
                "could not store the report",
            )
        }
    }
}

/// The triage queue: what the run may take now, and what waits.
async fn api_triage(State(state): State<AppState>) -> axum::response::Response {
    match state.triage.as_deref() {
        Some(t) => Json(t.offer(crate::hub::now())).into_response(),
        None => plain(StatusCode::SERVICE_UNAVAILABLE, "no [triage] configured"),
    }
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct TriageDone {
    repo: String,
    number: u64,
    outcome: String,
}

/// The run is done with an issue (replied, asked or skipped).
async fn api_triage_done(
    State(state): State<AppState>,
    body: axum::body::Bytes,
) -> axum::response::Response {
    let Some(t) = state.triage.as_deref() else {
        return plain(StatusCode::SERVICE_UNAVAILABLE, "no [triage] configured");
    };
    let d: TriageDone = match serde_json::from_slice(&body) {
        Ok(d) => d,
        Err(e) => {
            return plain(
                StatusCode::BAD_REQUEST,
                &format!(
                    "not a triage result ({:?} error at line {} column {})",
                    e.classify(),
                    e.line(),
                    e.column()
                ),
            )
        }
    };
    match t.done(&d.repo, d.number, &d.outcome, crate::hub::now()) {
        Ok(()) => (
            StatusCode::CREATED,
            Json(serde_json::json!({ "done": true })),
        )
            .into_response(),
        Err(why) => plain(StatusCode::UNPROCESSABLE_ENTITY, &why),
    }
}

fn no_news() -> axum::response::Response {
    plain(StatusCode::SERVICE_UNAVAILABLE, "no [news] configured")
}

/// News items, newest first: `?since=YYYY-MM-DD&source=&grep=&state=` (news v1).
/// Exchange the agent's warte token for a GitHub App installation token
/// (REQ-GHTOKEN-001). The middleware has checked the right and that `{id}` is
/// the token's own agent; the broker checks the operator-set scope.
async fn api_github_token(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: axum::http::HeaderMap,
    body: axum::body::Bytes,
) -> axum::response::Response {
    let Some(b) = state.github_tokens.as_deref() else {
        return plain(
            StatusCode::NOT_FOUND,
            "no [github_app] configured on this warte",
        );
    };
    let req: crate::ghtoken::TokenRequest = if body.iter().all(u8::is_ascii_whitespace) {
        Default::default()
    } else {
        match serde_json::from_slice(&body) {
            Ok(r) => r,
            Err(_) => {
                return (
                    StatusCode::BAD_REQUEST,
                    Json(serde_json::json!({"error": "the body is not a token request"})),
                )
                    .into_response()
            }
        }
    };
    let issued = b.mint(&id, req, chrono::Utc::now().timestamp()).await;
    // the agent's token may have been withdrawn since the middleware read it:
    // while the body came in or GitHub answered (REQ-TOKREVOKE-001)
    let still = headers
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .is_some_and(|t| state.tokens.verify_token(t).is_ok());
    if !still {
        if let Ok(t) = &issued {
            b.take_back(&id, t).await;
        }
        return StatusCode::UNAUTHORIZED.into_response();
    }
    match issued {
        Ok(t) => (
            StatusCode::OK,
            [(axum::http::header::CACHE_CONTROL, "no-store")],
            Json(t),
        )
            .into_response(),
        Err(r) => (
            StatusCode::from_u16(r.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR),
            [(axum::http::header::CACHE_CONTROL, "no-store")],
            Json(serde_json::json!({"error": r.why})),
        )
            .into_response(),
    }
}

/// The North Star's objectives with their published indicators (REQ-NS-001).
/// Public: the North Star and its indicator files are public.
async fn api_north_star(State(state): State<AppState>) -> axum::response::Response {
    let Some(n) = state.north_star.as_deref() else {
        return plain(
            StatusCode::NOT_FOUND,
            "no [north_star] configured on this warte",
        );
    };
    let now = crate::hub::now();
    let rows = n.rows(now);
    let last = n.last_poll.lock().map(|g| g.clone()).unwrap_or(None);
    Json(serde_json::json!({
        "rows": rows,
        "line": crate::northstar::glance_line(&rows),
        // REQ-NS-005: the published North Star, commitments and members
        "board": n.board(),
        "stale_after_days": n.config.stale_after_days,
        "last_poll": last.map(|(at, result)| serde_json::json!({"at": at, "result": result})),
    }))
    .into_response()
}

async fn api_news(
    State(state): State<AppState>,
    q: Result<axum::extract::Query<crate::news::Query>, axum::extract::rejection::QueryRejection>,
) -> axum::response::Response {
    let Some(n) = state.news.as_deref() else {
        return no_news();
    };
    let Ok(axum::extract::Query(q)) = q else {
        return plain(
            StatusCode::BAD_REQUEST,
            "the query takes since, source, grep and state only",
        );
    };
    match crate::news::query(&n.pool, &q).await {
        Ok(items) => Json(serde_json::json!({
            "version": crate::news::VERSION,
            "items": items,
        }))
        .into_response(),
        Err(why) => plain(StatusCode::BAD_REQUEST, &why),
    }
}

/// Each feed's last poll.
async fn api_news_sources(State(state): State<AppState>) -> axum::response::Response {
    let Some(n) = state.news.as_deref() else {
        return no_news();
    };
    let st = n.status.lock().map(|s| s.clone()).unwrap_or_default();
    Json(serde_json::json!({ "version": crate::news::VERSION, "sources": st })).into_response()
}

/// A reader marks an item found, decided, landed or dismissed.
async fn api_news_state(
    State(state): State<AppState>,
    body: axum::body::Bytes,
) -> axum::response::Response {
    let Some(n) = state.news.as_deref() else {
        return no_news();
    };
    let c: crate::news::StateChange = match serde_json::from_slice(&body) {
        Ok(c) => c,
        Err(e) => {
            return plain(
                StatusCode::BAD_REQUEST,
                &format!("not a state change ({:?} error)", e.classify()),
            )
        }
    };
    match crate::news::set_state(&n.pool, &c, &crate::news::now()).await {
        Ok(()) => Json(serde_json::json!({ "id": c.id, "state": c.state })).into_response(),
        Err(why) => plain(StatusCode::UNPROCESSABLE_ENTITY, &why),
    }
}

fn no_briefing() -> axum::response::Response {
    plain(StatusCode::SERVICE_UNAVAILABLE, "no [briefing] configured")
}

fn period_query(q: &Option<String>) -> Option<String> {
    q.as_deref()?
        .split('&')
        .find_map(|kv| kv.strip_prefix("from="))
        .map(String::from)
}

/// The latest briefing (or `?from=YYYY-MM-DD`), and the periods kept.
async fn api_briefing(
    State(state): State<AppState>,
    axum::extract::RawQuery(q): axum::extract::RawQuery,
) -> axum::response::Response {
    let Some(s) = state.briefing.as_deref() else {
        return no_briefing();
    };
    let b = match period_query(&q) {
        Some(p) => match s.get(&p) {
            Some(b) => Some(b),
            None => return plain(StatusCode::NOT_FOUND, "no briefing for that period"),
        },
        None => s.latest(),
    };
    Json(serde_json::json!({ "briefing": b, "periods": s.periods() })).into_response()
}

/// The facts of the latest period, for the model run that writes the text.
async fn api_briefing_facts(State(state): State<AppState>) -> axum::response::Response {
    let Some(s) = state.briefing.as_deref() else {
        return no_briefing();
    };
    match s.latest() {
        Some(b) => Json(serde_json::json!({
            "from": b.facts.from,
            "until": b.facts.until,
            "source": b.source,
            "replaces": b.replaces,
            "facts": b.facts,
            "rules": {
                "bullets": 3,
                "max_words": crate::briefing::MAX_WORDS,
                "only_from_facts": "name only repositories, #numbers, versions and counts that are in the facts",
            },
        }))
        .into_response(),
        None => plain(StatusCode::NOT_FOUND, "no briefing yet"),
    }
}

/// A model run's text for a period: kept when every repository, number and
/// version in it is in that period's facts; otherwise 422 and the template
/// stays (REQ-BRIEF-002).
async fn api_briefing_post(
    State(state): State<AppState>,
    body: axum::body::Bytes,
) -> axum::response::Response {
    let Some(s) = state.briefing.as_deref() else {
        return no_briefing();
    };
    let sub: crate::briefing::Submission = match serde_json::from_slice(&body) {
        Ok(x) => x,
        Err(e) => {
            return plain(
                StatusCode::BAD_REQUEST,
                &format!(
                    "not a briefing ({:?} error at line {} column {})",
                    e.classify(),
                    e.line(),
                    e.column()
                ),
            )
        }
    };
    match s.submit(sub, crate::hub::now()) {
        Ok(()) => (
            StatusCode::CREATED,
            Json(serde_json::json!({ "stored": true })),
        )
            .into_response(),
        Err(why) => plain(StatusCode::UNPROCESSABLE_ENTITY, &why),
    }
}

/// The latest skill-usage report of every source; `reports` is empty before
/// the first push.
async fn api_skill_usage(State(state): State<AppState>) -> axum::response::Response {
    let Some(s) = state.skills.as_ref() else {
        return plain(
            StatusCode::SERVICE_UNAVAILABLE,
            "no ground station configured",
        );
    };
    let now = crate::hub::now();
    let reports: Vec<_> = s
        .all()
        .into_iter()
        .map(|r| {
            serde_json::json!({
                "source": r.report.source,
                "received_at": r.received_at,
                "age_s": now - r.received_at,
                "stale": now - r.received_at > crate::skills::STALE_S,
                "report": r.report,
            })
        })
        .collect();
    Json(serde_json::json!({ "reports": reports, "rejected": s.rejected() })).into_response()
}

/// Replace the skill-usage report of its source. The read API is public
/// (warte#46), so a report must hold counts and names only: unknown fields and
/// free text are rejected with a 400, nothing is stored, and the reason never
/// quotes the input.
async fn api_skill_usage_post(
    State(state): State<AppState>,
    body: axum::body::Bytes,
) -> axum::response::Response {
    let Some(s) = state.skills.as_ref() else {
        return plain(
            StatusCode::SERVICE_UNAVAILABLE,
            "no ground station configured",
        );
    };
    let report = match crate::skills::parse(&body) {
        Ok(r) => r,
        Err(why) => return plain(StatusCode::BAD_REQUEST, &why),
    };
    let (source, skills) = (report.source.clone(), report.skills.len());
    match s.record(report, crate::hub::now()) {
        Ok(()) => (
            StatusCode::CREATED,
            Json(serde_json::json!({ "stored": true, "source": source, "skills": skills })),
        )
            .into_response(),
        Err(e) => {
            tracing::error!(error = %e, "failed to store the skill-usage report");
            plain(
                StatusCode::INTERNAL_SERVER_ERROR,
                "could not store the report",
            )
        }
    }
}

/// Accept a signed report from an enrolled probe (REQ-PROBE-006). One answer
/// for every refusal; the reason goes to the server log.
async fn api_probe_report(
    State(state): State<AppState>,
    Json(body): Json<crate::probe::send::SignedReport>,
) -> axum::response::Response {
    let refused = || plain(StatusCode::FORBIDDEN, "report refused");
    let Some(machines) = state.machines.clone() else {
        return plain(
            StatusCode::SERVICE_UNAVAILABLE,
            "machine supervision is off",
        );
    };
    if body.report.len() > 256 * 1024 || body.cert.len() > 16 * 1024 || body.sig.len() > 512 {
        return refused();
    }
    let now = crate::hub::now();
    let v = match crate::probe::send::verify(state.ca.ca_cert_der(), &body, now) {
        Ok(v) => v,
        Err(e) => {
            tracing::warn!(error = %e, "probe report refused");
            return refused();
        }
    };
    match crate::probe::enroll::revoked(&state.db, &v.report.host, v.issued_at).await {
        Ok(false) => {}
        Ok(true) => {
            tracing::warn!(host = %v.report.host, "probe report refused: host revoked");
            return refused();
        }
        Err(e) => {
            tracing::error!(error = %e, "probe report: revocation store");
            return plain(StatusCode::SERVICE_UNAVAILABLE, "reports unavailable");
        }
    }
    let last = machines
        .list()
        .into_iter()
        .find(|m| m.report.host.eq_ignore_ascii_case(&v.report.host) && m.via == "probe")
        .map(|m| m.report.taken_at);
    if last.is_some_and(|t| v.report.taken_at <= t) {
        tracing::warn!(host = %v.report.host, "probe report refused: not newer than the last (replay?)");
        return refused();
    }
    machines.record_cert(v.report, "probe", now, Some(v.cert_until));
    StatusCode::NO_CONTENT.into_response()
}

/// Renew a probe's certificate (REQ-PROBE-007): no token, the current
/// certificate and its key vouch for the new CSR. An expired or revoked
/// certificate is refused; that machine enrolls again.
async fn api_probe_renew(
    State(state): State<AppState>,
    Json(req): Json<crate::probe::send::RenewRequest>,
) -> axum::response::Response {
    use crate::probe::enroll;
    let refused = || plain(StatusCode::FORBIDDEN, "renewal refused");
    if req.cert.len() > 16 * 1024 || req.csr.len() > 16 * 1024 || req.sig.len() > 512 {
        return refused();
    }
    let now = crate::hub::now();
    let r = match crate::probe::send::verify_renew(state.ca.ca_cert_der(), &req, now) {
        Ok(r) => r,
        Err(e) => {
            tracing::warn!(error = %e, "probe renewal refused");
            return refused();
        }
    };
    match enroll::revoked(&state.db, &r.host, r.issued_at).await {
        Ok(false) => {}
        Ok(true) => {
            tracing::warn!(host = %r.host, "probe renewal refused: host revoked");
            return refused();
        }
        Err(e) => {
            tracing::error!(error = %e, "probe renewal: revocation store");
            return plain(StatusCode::SERVICE_UNAVAILABLE, "renewal unavailable");
        }
    }
    match state
        .ca
        .sign_probe_csr(&req.csr, &r.host, enroll::CERT_DAYS)
        .await
    {
        Ok(cert) => {
            tracing::info!(host = %r.host, "probe certificate renewed");
            Json(enroll::EnrollResponse {
                cert,
                ca: state.ca.ca_cert_pem().to_string(),
                spi: None,
                sa_key: None,
            })
            .into_response()
        }
        Err(e) => {
            tracing::warn!(host = %r.host, error = %e, "probe renewal: bad certificate request");
            plain(StatusCode::BAD_REQUEST, "not a valid certificate request")
        }
    }
}

/// temper's report, forwarded by the configured host's probe as a signed CCSDS
/// sequence (REQ-TEMPER-002). One answer for every refusal; the reason goes
/// to the server log, never the input.
async fn api_probe_feed_temper(
    State(state): State<AppState>,
    Json(f): Json<crate::probe::send::SignedFeed>,
) -> axum::response::Response {
    let refused = || plain(StatusCode::FORBIDDEN, "feed refused");
    let (Some(store), Some(cfg)) = (state.temper.clone(), state.config.temper.as_ref()) else {
        return plain(StatusCode::SERVICE_UNAVAILABLE, "no temper feed configured");
    };
    if f.name != "temper" || f.cert.len() > 16 * 1024 || f.sig.len() > 512 {
        return refused();
    }
    let now = crate::hub::now();
    let v = match crate::probe::send::verify_feed(state.ca.ca_cert_der(), &f, now) {
        Ok(v) => v,
        Err(e) => {
            tracing::warn!(error = %e, "temper feed refused");
            return refused();
        }
    };
    if !v.host.eq_ignore_ascii_case(&cfg.host) {
        tracing::warn!(host = %v.host, "temper feed refused: not from the configured host");
        return refused();
    }
    match crate::probe::enroll::revoked(&state.db, &v.host, v.issued_at).await {
        Ok(false) => {}
        Ok(true) => {
            tracing::warn!(host = %v.host, "temper feed refused: host revoked");
            return refused();
        }
        Err(e) => {
            tracing::error!(error = %e, "temper feed: revocation store");
            return plain(StatusCode::SERVICE_UNAVAILABLE, "feed unavailable");
        }
    }
    let report = match crate::temper::report::parse(&v.data) {
        Ok(r) => r,
        Err(why) => {
            tracing::warn!(%why, "temper feed refused: report");
            return plain(
                StatusCode::UNPROCESSABLE_ENTITY,
                &format!("report rejected: {why}"),
            );
        }
    };
    match store.record(crate::temper::Stored {
        received_at: now,
        at: f.at,
        host: v.host,
        report,
    }) {
        Ok(true) => StatusCode::NO_CONTENT.into_response(),
        Ok(false) => {
            tracing::warn!("temper feed refused: not newer than the last (replay?)");
            refused()
        }
        Err(e) => {
            tracing::error!(error = %e, "temper feed: store");
            plain(
                StatusCode::INTERNAL_SERVER_ERROR,
                "could not store the report",
            )
        }
    }
}

/// The latest temper report and how old it is (REQ-TEMPER-002).
async fn api_compliance(State(state): State<AppState>, names: Names) -> axum::response::Response {
    let Some(store) = state.temper.as_ref() else {
        return Json(serde_json::json!({"configured": false})).into_response();
    };
    let now = crate::hub::now();
    let stale_after = state
        .config
        .temper
        .as_ref()
        .map(|t| t.stale_after_s)
        .unwrap_or(26 * 3600);
    match store.latest() {
        None => Json(serde_json::json!({"configured": true, "report": null})).into_response(),
        Some(mut s) => {
            s.report = names.compliance(s.report);
            let sweep_age = s
                .report
                .source
                .last_sweep_at
                .as_deref()
                .and_then(crate::temper::report::time)
                .map(|t| now - t);
            Json(serde_json::json!({
                "configured": true,
                "received_at": s.received_at,
                "host": s.host,
                "sweep_age_s": sweep_age,
                "stale": sweep_age.is_none_or(|a| a > stale_after),
                "failures": s.report.failures().len(),
                "report": s.report,
            }))
            .into_response()
        }
    }
}

/// Enroll a probe: a one-time token for this host, and a CSR (DD-PROBE-002).
/// One answer for every refusal, so a caller learns nothing about tokens.
async fn api_probe_enroll(
    State(state): State<AppState>,
    Json(req): Json<crate::probe::enroll::EnrollRequest>,
) -> axum::response::Response {
    use crate::probe::enroll;
    let refused = || plain(StatusCode::FORBIDDEN, "enrollment refused");
    if !enroll::valid_host(&req.host) || req.token.len() > 200 || req.csr.len() > 16 * 1024 {
        return refused();
    }
    match enroll::consume(&state.db, &req.token, &req.host, crate::hub::now()).await {
        Ok(true) => {}
        Ok(false) => {
            tracing::warn!(host = %req.host, "probe enrollment refused: token unknown, used, expired or for another host");
            return refused();
        }
        Err(e) => {
            tracing::error!(error = %e, "probe enrollment: token store");
            return plain(StatusCode::SERVICE_UNAVAILABLE, "enrollment unavailable");
        }
    }
    match state
        .ca
        .sign_probe_csr(&req.csr, &req.host, enroll::CERT_DAYS)
        .await
    {
        Ok(cert) => {
            // a fresh security association for transport v2 (REQ-SEC-001);
            // enrolling again replaces the old one
            let sa = crate::hub::quic::SaStore::new(state.db.pool().clone())
                .issue(&req.host)
                .await;
            let (spi, sa_key) = match sa {
                Ok((s, k)) => (Some(s), Some(k)),
                Err(e) => {
                    tracing::error!(error = %e, "probe enrollment: security association");
                    return plain(StatusCode::SERVICE_UNAVAILABLE, "enrollment unavailable");
                }
            };
            tracing::info!(host = %req.host, "probe enrolled");
            Json(enroll::EnrollResponse {
                cert,
                ca: state.ca.ca_cert_pem().to_string(),
                spi,
                sa_key,
            })
            .into_response()
        }
        Err(e) => {
            tracing::warn!(host = %req.host, error = %e, "probe enrollment: bad certificate request");
            plain(StatusCode::BAD_REQUEST, "not a valid certificate request")
        }
    }
}

/// The airport map's data (REQ-DASH-015).
async fn api_airport(State(state): State<AppState>, names: Names) -> axum::response::Response {
    let fleet = state.fleet.as_deref().and_then(|r| r.as_ref().ok());
    let machines = machines_for(&state, &names)
        .map(|m| m.list())
        .unwrap_or_default();
    let hub = hub_for(&state, &names).and_then(|h| h.snapshot());
    let jobs = names.jobs(jobs_now(&state).unwrap_or_default());
    Json(crate::dashboard::airport::build(
        fleet,
        &machines,
        hub,
        &jobs,
        crate::hub::now(),
    ))
    .into_response()
}

/// The jobs now, with job host names mapped to machine names
/// ([jobs] hosts); None when no jobs directory is configured.
pub fn jobs_now(state: &AppState) -> Option<Vec<crate::jobs::Job>> {
    let cfg = state.config.jobs.as_ref()?;
    let manifest = cfg
        .expected
        .as_ref()
        .and_then(|p| std::fs::read_to_string(p).ok());
    let mut jobs = crate::jobs::read(&cfg.dir, manifest.as_deref(), crate::hub::now());
    for j in &mut jobs {
        if let Some(m) = cfg.hosts.get(&j.host) {
            j.host = m.clone();
        }
    }
    Some(jobs)
}

/// Scheduled jobs (REQ-JOBS-001), worst first, with the count that need you.
async fn api_jobs(State(state): State<AppState>, names: Names) -> axum::response::Response {
    match jobs_now(&state).map(|j| names.jobs(j)) {
        None => Json(serde_json::json!({ "configured": false, "jobs": [], "overdue": 0 })),
        Some(jobs) => {
            let overdue = jobs.iter().filter(|j| j.bad()).count();
            Json(serde_json::json!({ "configured": true, "jobs": jobs, "overdue": overdue }))
        }
    }
    .into_response()
}

/// The hosts reporting now: probes, and the CI host's agent.
pub fn reporting_hosts(state: &AppState) -> Vec<String> {
    let mut hosts: Vec<String> = state
        .machines
        .as_ref()
        .map(|m| m.list().into_iter().map(|s| s.report.host).collect())
        .unwrap_or_default();
    if let Some((s, _)) = state.hub.as_ref().and_then(|h| h.snapshot()) {
        if !s.host.is_empty() && !hosts.contains(&s.host) {
            hosts.push(s.host);
        }
    }
    hosts
}

/// The fleet model and its differences from what reports in (REQ-FLEET-001).
async fn api_fleet(State(state): State<AppState>) -> axum::response::Response {
    match state.fleet.as_deref() {
        None => plain(
            StatusCode::NOT_FOUND,
            "no fleet model configured (fleet_model / WARTE_FLEET_MODEL)",
        ),
        Some(Err(e)) => plain(
            StatusCode::SERVICE_UNAVAILABLE,
            &format!("fleet model unreadable: {e}"),
        ),
        Some(Ok(f)) => Json(serde_json::json!({
            "model": f,
            "differences": crate::fleet::differences(f, &reporting_hosts(&state)),
        }))
        .into_response(),
    }
}

// ── Machine history (REQ-MHIST-002) ────────────────────────────────

fn history(state: &AppState) -> Option<&crate::history::History> {
    state.machines.as_ref().and_then(|m| m.history())
}

fn no_history() -> axum::response::Response {
    plain(StatusCode::NOT_FOUND, "no machine history on this warte")
}

/// A host the store knows. Hosts are keys, never paths.
fn known_host(h: &crate::history::History, host: &str) -> bool {
    h.hosts().iter().any(|k| k == host)
}

fn unknown_host() -> axum::response::Response {
    plain(StatusCode::NOT_FOUND, "no history for this machine")
}

async fn api_history_hosts(State(state): State<AppState>) -> axum::response::Response {
    match history(&state) {
        Some(h) => Json(serde_json::json!({ "machines": h.hosts() })).into_response(),
        None => no_history(),
    }
}

async fn api_history_metrics(
    State(state): State<AppState>,
    axum::extract::Path(host): axum::extract::Path<String>,
) -> axum::response::Response {
    let Some(h) = history(&state) else {
        return no_history();
    };
    if !known_host(h, &host) {
        return unknown_host();
    }
    let metrics: Vec<serde_json::Value> = h
        .metrics(&host)
        .into_iter()
        .map(|m| serde_json::json!({ "unit": crate::history::unit(&m), "metric": m }))
        .collect();
    Json(serde_json::json!({ "host": host, "metrics": metrics })).into_response()
}

#[derive(Deserialize)]
struct SeriesQuery {
    metric: Option<String>,
    from: Option<i64>,
    to: Option<i64>,
}

/// `from`/`to` defaults and limits, shared with the dashboard. Err: a 400 message.
pub fn history_range(
    from: Option<i64>,
    to: Option<i64>,
    now: i64,
) -> Result<(i64, i64), &'static str> {
    // times are unix seconds between 1970 and a day from now; checked before
    // any arithmetic, so no request can overflow
    let ok = |t: i64| (0..=now + 86_400).contains(&t);
    if !from.is_none_or(ok) || !to.is_none_or(ok) {
        return Err("from and to are unix seconds between 0 and now");
    }
    let to = to.unwrap_or(now);
    let from = from.unwrap_or((to - 86_400).max(0));

    if from > to {
        return Err("from must not be after to");
    }
    if to - from > crate::history::MAX_RANGE_S {
        return Err("the range is limited to 400 days");
    }
    Ok((from, to))
}

async fn api_history_series(
    State(state): State<AppState>,
    axum::extract::Path(host): axum::extract::Path<String>,
    Query(q): Query<SeriesQuery>,
) -> axum::response::Response {
    let Some(h) = history(&state) else {
        return no_history();
    };
    if !known_host(h, &host) {
        return unknown_host();
    }
    let metrics: Vec<String> = q
        .metric
        .as_deref()
        .unwrap_or("")
        .split(',')
        .map(str::trim)
        .filter(|m| !m.is_empty())
        .map(String::from)
        .collect();
    if metrics.is_empty() || metrics.len() > 32 {
        return plain(StatusCode::BAD_REQUEST, "give 1 to 32 metrics: metric=a,b");
    }
    let (from, to) = match history_range(q.from, q.to, crate::hub::now()) {
        Ok(r) => r,
        Err(m) => return plain(StatusCode::BAD_REQUEST, m),
    };
    let h = h.clone();
    let host2 = host.clone();
    match tokio::task::spawn_blocking(move || h.series(&host2, &metrics, from, to)).await {
        Ok(series) => {
            Json(serde_json::json!({ "host": host, "from": from, "to": to, "series": series }))
                .into_response()
        }
        Err(_) => plain(StatusCode::INTERNAL_SERVER_ERROR, "history read failed"),
    }
}

/// Every machine the ground station hears from, with drift findings.
async fn api_machines(State(state): State<AppState>, names: Names) -> axum::response::Response {
    let Some(m) = machines_for(&state, &names) else {
        return plain(
            StatusCode::SERVICE_UNAVAILABLE,
            "no ground station configured",
        );
    };
    let now = crate::hub::now();
    let seen = m.list();
    let machines: Vec<serde_json::Value> = seen
        .iter()
        .map(|s| {
            serde_json::json!({
                "host": s.report.host,
                "via": s.via,
                "received_at": s.received_at,
                "age_s": now - s.received_at,
                "stale": now - s.received_at > crate::probe::MACHINE_STALE_S,
                "cert_until": s.cert_until,
                "report": public_report(&s.report),
            })
        })
        .collect();
    let mut findings = m.findings(now);
    findings.extend(m.history().and_then(|h| h.finding(now)));
    Json(serde_json::json!({
        "machines": machines,
        "findings": findings,
    }))
    .into_response()
}

async fn api_openapi() -> axum::response::Response {
    (
        [(axum::http::header::CONTENT_TYPE, "application/json")],
        include_str!("../admission/openapi.json"),
    )
        .into_response()
}

/// When the server state was built; `/api/health` reports the time since.
static STARTED: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();

/// Record the server's start (the first call wins).
pub(crate) fn mark_started() {
    STARTED.get_or_init(std::time::Instant::now);
}

async fn health(State(state): State<AppState>) -> impl IntoResponse {
    Json(HealthResponse {
        status: "healthy".to_string(),
        instance_id: state.config.instance_id(),
        version: env!("CARGO_PKG_VERSION").to_string(),
        uptime_secs: STARTED.get().map_or(0, |t| t.elapsed().as_secs()),
        timestamp: Utc::now(),
        github_cache_bytes: crate::ghsource::ETAG_BYTES_ALL
            .load(std::sync::atomic::Ordering::Relaxed),
        github_cache_evictions: crate::ghsource::ETAG_EVICTIONS_ALL
            .load(std::sync::atomic::Ordering::Relaxed),
        memory: crate::memory::collect(&state),
    })
}

// ── Agents ──────────────────────────────────────────────────────────

/// The names for the lists of agents: all of them with `agents:any`, else
/// what the name rule gives this reader (REQ-NAMES-002).
fn names_for_agent(state: &AppState, headers: &axum::http::HeaderMap, names: Names) -> Names {
    match crate::auth::agent_of(&state.tokens, headers) {
        Some(p) if p.rights.iter().any(|r| r == crate::auth::RIGHT_ANY_AGENT) => Names::All,
        _ => names,
    }
}

/// Says how many rows a list leaves out for this reader, so that a short list
/// never passes for the whole one (REQ-NAMES-002). Absent when it is whole.
pub const OMITTED_HEADER: &str = "x-warte-omitted";

fn omitted(n: usize) -> axum::http::HeaderMap {
    let mut h = axum::http::HeaderMap::new();
    if n > 0 {
        h.insert(OMITTED_HEADER, n.into());
    }
    h
}

async fn list_agents(
    State(state): State<AppState>,
    names: Names,
    headers: axum::http::HeaderMap,
) -> Result<(axum::http::HeaderMap, Json<Vec<Agent>>), StatusCode> {
    let names = names_for_agent(&state, &headers, names);
    let mut agents = state
        .agents
        .list()
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    let all = agents.len();
    agents.retain(|a| names.shows_agent(&a.name, a.repo.as_deref()));
    Ok((omitted(all - agents.len()), Json(agents)))
}

async fn register_agent(
    State(state): State<AppState>,
    Json(req): Json<RegisterRequest>,
) -> Result<Json<crate::agent::RegisterResponse>, StatusCode> {
    state.agents.register(req).await.map(Json).map_err(|e| {
        tracing::error!(error = %e, "agent registration failed");
        StatusCode::INTERNAL_SERVER_ERROR
    })
}

async fn get_agent(
    State(state): State<AppState>,
    names: Names,
    headers: axum::http::HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<Agent>, StatusCode> {
    let names = names_for_agent(&state, &headers, names);
    state
        .agents
        .get(&id)
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
        .filter(|a| names.shows_agent(&a.name, a.repo.as_deref()))
        .map(Json)
        .ok_or(StatusCode::NOT_FOUND)
}

/// A heartbeat, optionally with `{"status": "ended" | "idle" | "working"}`
/// (seam warte-plugin/heartbeat-status, REQ-GLANCE-001); a bodyless beat is
/// as before. Any other body is 422.
async fn agent_heartbeat(
    State(state): State<AppState>,
    Path(id): Path<String>,
    body: axum::body::Bytes,
) -> impl IntoResponse {
    // Older clients send `{}` or other JSON with a beat: anything without a
    // `status` field is a beat as before. Only a `status` outside the three
    // known values is refused.
    let beat = serde_json::from_slice::<serde_json::Value>(&body).unwrap_or_default();
    let status = match beat.get("status").cloned() {
        None => None,
        Some(serde_json::Value::String(s))
            if ["ended", "idle", "working"].contains(&s.as_str()) =>
        {
            Some(s)
        }
        Some(_) => return StatusCode::UNPROCESSABLE_ENTITY,
    };
    match state.agents.heartbeat_with(&id, status.as_deref()).await {
        Ok(()) => {
            // REQ-AGENT-WATCH-001
            state.unsent_cards.heard(&id, &beat, crate::hub::now());
            StatusCode::NO_CONTENT
        }
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR,
    }
}

// ── Agent data capture ──────────────────────────────────────────────

#[derive(Deserialize)]
struct CaptureDataRequest {
    data_type: String,
    content: String,
}

/// The agent_data kinds `POST /api/agents/{id}/data` refuses: a chat
/// decision record (`decisions:record`, REQ-DECIDE-005), an owner action
/// (its own route gives the id, and it stays as posted, REQ-OWNERACT-036) and
/// its resolution (the owner's Done, warte's own check, or the withdraw route).
pub const RESERVED_KINDS: [&str; 4] = [
    crate::owneractions::KIND,
    crate::decisions::recorded::KIND,
    crate::owneractions::DONE_KIND,
    crate::owneractions::pickup::KIND,
];

async fn capture_data(
    State(state): State<AppState>,
    Path(agent_id): Path<String>,
    Json(req): Json<CaptureDataRequest>,
) -> impl IntoResponse {
    // No such agent is a 404, not the foreign-key failure's 500.
    match state.agents.get(&agent_id).await {
        Ok(Some(_)) => {}
        Ok(None) => {
            return (
                StatusCode::NOT_FOUND,
                Json(serde_json::json!({ "error": "unknown agent" })),
            )
        }
        Err(_) => {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(serde_json::json!({ "error": "internal error" })),
            )
        }
    }
    // kinds with their own routes, each behind its own right or the owner
    if RESERVED_KINDS.contains(&req.data_type.as_str()) {
        return (
            StatusCode::FORBIDDEN,
            Json(
                serde_json::json!({ "error": "data_type: written only by its own route (an owner step: warte agent action post; withdraw it to change it)" }),
            ),
        );
    }
    // a notice.v1 is stored as it is and shown with codes (REQ-SEC-007): its
    // client keeps a refused file and sends nothing after it.
    if req.data_type == crate::decisions::attach::KIND {
        if let Err(e) = crate::decisions::attach::parse(&req.content) {
            return (
                StatusCode::UNPROCESSABLE_ENTITY,
                Json(serde_json::json!({ "error": e })),
            );
        }
    }
    let id = uuid::Uuid::now_v7().to_string();
    let now = Utc::now();

    let result = sqlx::query(
        r#"
        INSERT INTO agent_data (id, agent_id, data_type, content, captured_at, instance_id)
        VALUES (?, ?, ?, ?, ?, ?)
        "#,
    )
    .bind(&id)
    .bind(&agent_id)
    .bind(&req.data_type)
    .bind(&req.content)
    .bind(now.to_rfc3339())
    .bind(state.config.instance_id())
    .execute(state.db.pool())
    .await;

    match result {
        Ok(_) => {
            // an answer given on the machine (notice.py answer) wakes too
            if req.data_type == "answer.v1" {
                state.answer_waiters.wake();
            }
            (StatusCode::CREATED, Json(serde_json::json!({ "id": id })))
        }
        Err(e) => {
            tracing::error!(error = %e, "failed to capture agent data");
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(serde_json::json!({ "error": "internal error" })),
            )
        }
    }
}

#[derive(Deserialize)]
struct QueryDataParams {
    data_type: Option<String>,
    limit: Option<i64>,
}

async fn query_data(
    State(state): State<AppState>,
    Path(agent_id): Path<String>,
    Query(params): Query<QueryDataParams>,
    headers: axum::http::HeaderMap,
) -> Result<Json<serde_json::Value>, StatusCode> {
    let limit = params.limit.unwrap_or(100).min(1000);

    let rows: Vec<(String, String, String, String)> = if let Some(ref dt) = params.data_type {
        sqlx::query_as(
            r#"
            SELECT id, data_type, content, captured_at FROM agent_data
            WHERE agent_id = ? AND data_type = ?
            ORDER BY captured_at DESC LIMIT ?
            "#,
        )
        .bind(&agent_id)
        .bind(dt)
        .bind(limit)
        .fetch_all(state.db.pool())
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
    } else {
        sqlx::query_as(
            r#"
            SELECT id, data_type, content, captured_at FROM agent_data
            WHERE agent_id = ?
            ORDER BY captured_at DESC LIMIT ?
            "#,
        )
        .bind(&agent_id)
        .bind(limit)
        .fetch_all(state.db.pool())
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
    };
    record_own_pickups(&state, &agent_id, &headers, &rows).await;

    Ok(Json(serde_json::json!({
        "agent_id": agent_id,
        "count": rows.len(),
        "data": rows.into_iter().map(|(id, data_type, content, captured_at)| {
            serde_json::json!({
                "id": id,
                "data_type": data_type,
                "content": content,
                "captured_at": captured_at,
            })
        }).collect::<Vec<_>>(),
    })))
}

/// REQ-OWNERACT-024: when the agent that owns this row reads its answers or
/// owner-action resolutions with its own warte token, record each picked up.
/// Another agent's token (agents:any included), a browser session or no
/// token records nothing.
async fn record_own_pickups(
    state: &AppState,
    agent_row: &str,
    headers: &axum::http::HeaderMap,
    rows: &[(String, String, String, String)],
) {
    let pairs: Vec<(String, String)> = rows
        .iter()
        .filter(|(_, dt, _, _)| dt == "answer.v1" || dt == crate::owneractions::DONE_KIND)
        .map(|(_, dt, c, _)| (dt.clone(), c.clone()))
        .collect();
    if pairs.is_empty() {
        return;
    }
    let Some(token) = headers
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .filter(|t| t.starts_with("warte1."))
    else {
        return;
    };
    let Ok(p) = state.tokens.verify_token(token) else {
        return;
    };
    if !matches!(state.agents.get(agent_row).await, Ok(Some(a)) if a.name == p.agent_id) {
        return;
    }
    let items = crate::owneractions::pickup::read_items(&pairs);
    crate::owneractions::pickup::record(state, agent_row, &items).await;
}

// ── Access control ──────────────────────────────────────────────────

#[derive(Deserialize)]
struct GrantRequest {
    agent_id: String,
    rights: Vec<crate::access::AccessRight>,
    granted_by: String,
}

async fn grant_access(
    State(state): State<AppState>,
    Json(req): Json<GrantRequest>,
) -> impl IntoResponse {
    match state
        .access
        .grant(&req.agent_id, &req.rights, &req.granted_by)
        .await
    {
        Ok(policy_ids) => (
            StatusCode::CREATED,
            Json(serde_json::json!({ "policy_ids": policy_ids })),
        ),
        Err(e) => {
            tracing::error!(error = %e, "failed to grant access");
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(serde_json::json!({ "error": "internal error" })),
            )
        }
    }
}

#[derive(Deserialize)]
struct RevokeRequest {
    agent_id: String,
    rights: Vec<crate::access::AccessRight>,
    revoked_by: String,
}

async fn revoke_access(
    State(state): State<AppState>,
    Json(req): Json<RevokeRequest>,
) -> impl IntoResponse {
    match state
        .access
        .revoke(&req.agent_id, &req.rights, &req.revoked_by)
        .await
    {
        Ok(()) => StatusCode::NO_CONTENT,
        Err(e) => {
            tracing::error!(error = %e, "failed to revoke access");
            StatusCode::INTERNAL_SERVER_ERROR
        }
    }
}

async fn list_access(
    State(state): State<AppState>,
    Path(agent_id): Path<String>,
) -> Result<Json<Vec<crate::access::AccessRight>>, StatusCode> {
    state
        .access
        .list_rights(&agent_id)
        .await
        .map(Json)
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)
}

// ── Dashboard ───────────────────────────────────────────────────────

async fn dashboard_overview(State(state): State<AppState>) -> axum::response::Response {
    let agents = match state.agents.list().await {
        Ok(a) => a,
        Err(e) => return unread(&e),
    };

    let healthy = agents
        .iter()
        .filter(|a| a.health_status == crate::agent::HealthStatus::Healthy)
        .count();
    let unhealthy = agents
        .iter()
        .filter(|a| a.health_status == crate::agent::HealthStatus::Unhealthy)
        .count();

    Json(serde_json::json!({
        "instance_id": state.config.instance_id(),
        "timestamp": Utc::now(),
        "agents": {
            "total": agents.len(),
            "healthy": healthy,
            "unhealthy": unhealthy,
        },
        "freshness": "green", // TODO: compute from actual data age
    }))
    .into_response()
}

/// Whether a host's disks are low (REQ-PRESSURE-001): a verdict per volume
/// from its latest report, the host's being the worst, with the GB agents
/// hold there as totals per kind. No names or paths (DD-PRESSURE-001).
/// Which operator duties are met, late or not set up (REQ-OPS-003).
async fn api_operator(State(state): State<AppState>) -> Json<serde_json::Value> {
    let now = crate::hub::now();
    Json(serde_json::json!({
        "generated_at": now,
        "duties": crate::operator::judge(&crate::operator::inputs(&state, now)),
    }))
}

/// What is forecast to reach its limit (REQ-PREDICT-001).
async fn api_forecast(State(state): State<AppState>) -> axum::response::Response {
    match state
        .machines
        .as_ref()
        .and_then(|m| crate::forecast::of_machines(m, crate::hub::now()))
    {
        Some(f) => Json(f).into_response(),
        None => plain(
            StatusCode::SERVICE_UNAVAILABLE,
            "no ground station with history configured",
        ),
    }
}

/// Do the names CI depends on resolve (REQ-PREDICT-003)?
async fn api_canaries(State(state): State<AppState>) -> axum::response::Response {
    match &state.canaries {
        None => plain(StatusCode::SERVICE_UNAVAILABLE, "no canaries configured"),
        Some(c) => match c.latest() {
            Some(r) => Json(serde_json::json!({
                "report": r,
                "findings": crate::canary::judge(&r, crate::hub::now())
                    .iter()
                    .map(|d| serde_json::json!({"key": d.key, "sev": d.sev, "text": d.text}))
                    .collect::<Vec<_>>(),
            }))
            .into_response(),
            None => plain(
                StatusCode::SERVICE_UNAVAILABLE,
                "the first canary round has not finished",
            ),
        },
    }
}

/// What runs out and when (REQ-PREDICT-004).
async fn api_expiry(State(state): State<AppState>, names: Names) -> axum::response::Response {
    let now = crate::hub::now();
    let r = state.expiry.report(&names.tokens(state.tokens.seen(now)));
    let findings: Vec<_> = crate::expiry::detected(&r, now)
        .iter()
        .map(|d| serde_json::json!({"key": d.key, "sev": d.sev, "text": d.text}))
        .collect();
    Json(serde_json::json!({"report": r, "findings": findings})).into_response()
}

/// CI health trends, this week against the week before (REQ-PREDICT-005).
async fn api_ci_health(State(state): State<AppState>, names: Names) -> axum::response::Response {
    match &state.hub {
        Some(h) => match state.ci_health.get(h, crate::hub::now()).await {
            Ok(health) => Json(names.health(&health)).into_response(),
            Err(e) => ledger_unread(&e),
        },
        None => plain(StatusCode::SERVICE_UNAVAILABLE, "no CI source configured"),
    }
}

/// The attention schedule (REQ-ATTN-001, warte#181): a signed-in user reads
/// their own; a warte token with `agents:read` reads its owner's (`--owner`);
/// 404 when none is set or the token names no owner, 401 otherwise.
async fn api_attention_get(
    State(state): State<AppState>,
    headers: axum::http::HeaderMap,
) -> axum::response::Response {
    let now = crate::hub::now();
    let subject = if let Some((_, who)) = state
        .login
        .as_ref()
        .and_then(|l| l.identity_of(&headers, now))
    {
        Some(who.sub)
    } else {
        let bearer = headers
            .get(axum::http::header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.strip_prefix("Bearer "));
        let Some(p) = bearer.and_then(|b| state.tokens.verify_token(b).ok()) else {
            return plain(StatusCode::UNAUTHORIZED, "sign in, or use an agent token");
        };
        if !p.rights.iter().any(|r| r == crate::auth::RIGHT_AGENTS_READ) {
            return plain(StatusCode::FORBIDDEN, "the token needs agents:read");
        }
        p.owner
    };
    let Some(subject) = subject else {
        return plain(StatusCode::NOT_FOUND, "no attention schedule");
    };
    match state.attention.get(&subject).await {
        Ok(Some(doc)) => Json(doc).into_response(),
        Ok(None) => plain(StatusCode::NOT_FOUND, "no attention schedule"),
        Err(e) => {
            tracing::warn!("attention: {e}");
            plain(StatusCode::INTERNAL_SERVER_ERROR, "database error")
        }
    }
}

/// Is the request's Origin this server (same scheme-less authority as Host)?
pub(crate) fn same_origin(h: &axum::http::HeaderMap) -> bool {
    let get = |k: axum::http::header::HeaderName| h.get(k).and_then(|v| v.to_str().ok());
    let (Some(origin), Some(host)) = (
        get(axum::http::header::ORIGIN),
        get(axum::http::header::HOST),
    ) else {
        return false;
    };
    origin
        .strip_prefix("https://")
        .or_else(|| origin.strip_prefix("http://"))
        .is_some_and(|authority| authority == host)
}

/// Replace the signed-in user's own attention schedule (REQ-ATTN-001). Only
/// with a login: from this server's origin, with the session's CSRF token in
/// `X-Warte-CSRF`. Logged as who changed which fields, never the values.
async fn api_attention_put(
    State(state): State<AppState>,
    headers: axum::http::HeaderMap,
    body: axum::body::Bytes,
) -> axum::response::Response {
    let Some(login) = state.login.as_ref() else {
        return plain(StatusCode::FORBIDDEN, "editing a schedule needs [auth]");
    };
    let Some((session, who)) = login.identity_of(&headers, crate::hub::now()) else {
        return plain(StatusCode::UNAUTHORIZED, "sign in first");
    };
    let csrf = headers.get("x-warte-csrf").and_then(|v| v.to_str().ok());
    if !same_origin(&headers) || csrf != Some(state.tokens.csrf_token(&session).as_str()) {
        return plain(StatusCode::FORBIDDEN, "not from this page");
    }
    // like every other change by a login (REQ-AUTH-008)
    if who.role != crate::login::Role::Owner {
        return plain(StatusCode::FORBIDDEN, "only the owner sets the hours");
    }
    let Ok(v) = serde_json::from_slice::<serde_json::Value>(&body) else {
        return plain(StatusCode::UNPROCESSABLE_ENTITY, "the body is not JSON");
    };
    match state.attention.put(&who.sub, &v).await {
        Ok(doc) => {
            let fields: Vec<&str> = doc
                .as_object()
                .map(|m| m.keys().map(String::as_str).collect())
                .unwrap_or_default();
            tracing::info!(user = %who.name, ?fields, "attention schedule changed");
            Json(doc).into_response()
        }
        Err(e) if e.starts_with("database error") => {
            tracing::warn!("attention: {e}");
            plain(StatusCode::INTERNAL_SERVER_ERROR, "database error")
        }
        Err(e) => plain(StatusCode::UNPROCESSABLE_ENTITY, &e),
    }
}

/// Runner usage of one repository over a window of ledger days (REQ-CI-009):
/// runner-minutes and runner wait per pool, with no runner names.
async fn api_runner_usage(
    State(state): State<AppState>,
    names: Names,
    Query(q): Query<std::collections::HashMap<String, String>>,
) -> axum::response::Response {
    let Some(hub) = state.hub.clone() else {
        return plain(StatusCode::SERVICE_UNAVAILABLE, "no CI source configured");
    };
    let arg = |k: &str| q.get(k).cloned().unwrap_or_default();
    let (repo, from, until) = (arg("repo"), arg("from"), arg("until"));
    if let Err(e) = crate::cihealth::usage::check(&repo, &from, &until) {
        return plain(StatusCode::BAD_REQUEST, &e);
    }
    // A name this reader may not see and an unknown one get one answer
    // (REQ-NAMES-001), so the endpoint never confirms that a repository exists.
    if !names.shows(&repo) {
        return plain(StatusCode::NOT_FOUND, "no such public repository");
    }
    let recs = match hub.read_ledger(from.clone(), until.clone()).await {
        Ok(r) => r,
        Err(e) => return ledger_unread(&e),
    };
    Json(crate::cihealth::usage::usage(&recs, &repo, &from, &until)).into_response()
}

/// Shared incidents: one error failing jobs in several repositories (REQ-CI-005).
async fn api_incidents(State(state): State<AppState>, names: Names) -> axum::response::Response {
    match (&state.hub, &state.incidents) {
        (Some(h), Some(i)) => {
            let r = match i.latest() {
                Some(r) => Some(r),
                None => i.refresh(h, crate::hub::now()).await,
            };
            match r.filter(|_| !i.unread()) {
                Some(r) => Json(names.incidents(&r)).into_response(),
                None => plain(StatusCode::SERVICE_UNAVAILABLE, crate::hub::LEDGER_UNREAD),
            }
        }
        _ => plain(StatusCode::SERVICE_UNAVAILABLE, "no CI source configured"),
    }
}

async fn api_pressure(
    State(state): State<AppState>,
    Query(q): Query<std::collections::HashMap<String, String>>,
) -> axum::response::Response {
    use crate::probe::pressure::{free_gb, worst, Verdict};
    let Some(m) = state.machines.as_ref() else {
        return plain(
            StatusCode::SERVICE_UNAVAILABLE,
            "no ground station configured",
        );
    };
    let seen = m.list();
    let Some(host) = q.get("host").filter(|h| !h.is_empty()) else {
        let hosts: Vec<&str> = seen.iter().map(|s| s.report.host.as_str()).collect();
        return (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({"error": "host is required", "hosts": hosts})),
        )
            .into_response();
    };
    let t = state.config.pressure;
    let now = crate::hub::now();
    let Some(s) = seen.iter().find(|s| &s.report.host == host) else {
        return (
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({
                "error": "unknown host",
                "hosts": seen.iter().map(|s| s.report.host.as_str()).collect::<Vec<_>>(),
            })),
        )
            .into_response();
    };
    let r = &s.report;
    let stale = now - s.received_at > crate::probe::MACHINE_STALE_S;
    let held = |mount: &str| {
        r.pressure
            .as_ref()
            .and_then(|p| p.volumes.iter().find(|v| v.mount == mount))
            .map(|v| {
                serde_json::json!({
                    "scratchpad": v.scratchpad_gb,
                    "target": v.target_gb,
                    "worktree": v.worktree_gb,
                })
            })
    };
    let vols: Vec<(Verdict, serde_json::Value, f64, &str)> = r
        .disks
        .iter()
        .map(|d| {
            let free = free_gb(d);
            let v = if stale {
                Verdict::Unknown
            } else {
                t.verdict(free)
            };
            (
                v,
                serde_json::json!({
                    "mount": d.mount,
                    "free_gb": free,
                    "total_gb": d.size_gb,
                    "verdict": v,
                    "held_gb": held(&d.mount),
                }),
                free,
                d.mount.as_str(),
            )
        })
        .collect();
    let verdict = if stale {
        Verdict::Unknown
    } else {
        worst(vols.iter().map(|v| v.0))
    };
    let reason = if stale {
        format!(
            "no report from {host} for {} min",
            (now - s.received_at) / 60
        )
    } else {
        match vols
            .iter()
            .filter(|v| v.0 == verdict)
            .min_by(|a, b| a.2.total_cmp(&b.2))
        {
            Some((_, _, free, mount)) if verdict != Verdict::Ok => format!(
                "{mount} has {free} GB free (low under {} GB, critical under {} GB)",
                t.low_gb, t.critical_gb
            ),
            _ => format!("every volume has at least {} GB free", t.low_gb),
        }
    };
    Json(serde_json::json!({
        "host": r.host,
        "verdict": verdict,
        "reason": reason,
        "measured_at": r.taken_at,
        "held_measured_at": r.pressure.as_ref().map(|p| p.measured_at),
        "recheck_s": verdict.recheck_s(),
        "volumes": vols.into_iter().map(|v| v.1).collect::<Vec<_>>(),
    }))
    .into_response()
}

/// The architecture view's data (REQ-ARCHVIEW-001): with a login, or without
/// one for a token holding `architecture:read` (TOKEN_READ_ROUTES). 404
/// without `[architecture]`; 422 with the errors when the file does not check.
async fn api_architecture(State(state): State<AppState>) -> axum::response::Response {
    match crate::architecture::load(state.config.architecture.as_ref()) {
        None => plain(StatusCode::NOT_FOUND, "no [architecture] file"),
        Some(Ok(c)) => Json(c).into_response(),
        Some(Err(errs)) => (
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(serde_json::json!({ "errors": errs })),
        )
            .into_response(),
    }
}

/// Everything the night glance reads, now (REQ-GLANCE-001).
async fn glance_now(state: &AppState) -> anyhow::Result<crate::glance::Glance> {
    use crate::probe::pressure::{free_gb, Verdict};
    let now = crate::hub::now();
    let notices = crate::decisions::load(state.db.pool()).await?;
    let notices = notices.into_iter().map(|(_, n)| n).collect();
    let red_mains = crate::dashboard::red_runs_now(state, now)
        .await?
        .into_iter()
        .filter(|r| r.kind == "main")
        .map(|r| (r.repo, r.workflow))
        .collect();
    let failed_releases = match state.hub.clone() {
        Some(hub) => {
            let day = |t: i64| crate::hub::report::day_of(t);
            let (from, until) = (day(now - 7 * 86_400), day(now + 86_400));
            let recs = hub.read_ledger(from, until).await?;
            let known = state
                .routing
                .as_ref()
                .and_then(|r| r.lock().ok().map(|s| s.branches.clone()))
                .unwrap_or_default();
            let facts = state.briefing.as_ref().and_then(|b| b.latest());
            let defaults = facts.map(|b| b.facts.default_branches);
            crate::glance::failed_releases(&recs, &known, &defaults.unwrap_or_default())
        }
        None => vec![],
    };
    let t = state.config.pressure;
    let critical_disks = state
        .machines
        .as_ref()
        .map(|m| m.list())
        .unwrap_or_default()
        .into_iter()
        .filter(|s| now - s.received_at <= crate::probe::MACHINE_STALE_S)
        .filter(|s| {
            s.report
                .disks
                .iter()
                .any(|d| t.verdict(free_gb(d)) == Verdict::Critical)
        })
        .map(|s| s.report.host.clone())
        .collect();
    let heartbeats = state
        .agents
        .list()
        .await?
        .into_iter()
        .map(|a| a.last_heartbeat.map(|t| t.timestamp()))
        .collect();
    let always_open = state
        .config
        .glance
        .as_ref()
        .map(|g| g.always_open.clone())
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| crate::glance::ALWAYS_OPEN.map(String::from).to_vec());
    let findings = crate::findings::Store::new(state.db.pool().clone());
    let security_findings = findings
        .open()
        .await?
        .into_iter()
        .filter(|o| o.finding.severity >= crate::findings::Severity::High)
        .map(|o| (o.host, o.finding.rule))
        .collect();
    let silent_detectors = findings.silent(now).await?;
    Ok(crate::glance::glance(&crate::glance::Inputs {
        notices,
        red_mains,
        failed_releases,
        critical_disks,
        security_findings,
        silent_detectors,
        heartbeats,
        always_open,
        now,
    }))
}

/// The night glance as JSON (REQ-GLANCE-001): the owner only; without
/// [auth] it is 401, since it reads notices.
async fn api_glance(State(state): State<AppState>) -> axum::response::Response {
    if state.login.is_none() {
        return plain(
            StatusCode::UNAUTHORIZED,
            "the glance needs a login: configure [auth]",
        );
    }
    match glance_now(&state).await {
        Ok(g) => Json(g).into_response(),
        Err(e) => unread(&e),
    }
}

/// The night glance as one phone-sized page (REQ-GLANCE-001).
pub async fn glance_page(State(state): State<AppState>) -> axum::response::Response {
    if state.login.is_none() {
        return plain(
            StatusCode::UNAUTHORIZED,
            "the glance needs a login: configure [auth]",
        );
    }
    match glance_now(&state).await {
        Ok(g) => axum::response::Html(crate::glance::page(&g)).into_response(),
        Err(e) => unread(&e),
    }
}

/// The same for the CI ledger, where an empty list reads as "no failures".
fn ledger_unread(e: &anyhow::Error) -> axum::response::Response {
    tracing::error!(error = %e, "the CI ledger cannot be read");
    plain(StatusCode::SERVICE_UNAVAILABLE, crate::hub::LEDGER_UNREAD)
}

/// What an API or a whole page answers when the store cannot be read: never
/// an empty list, which reads as "nothing waits" (REQ-OWNERACT-032).
pub(crate) fn unread(e: &impl std::fmt::Display) -> axum::response::Response {
    tracing::error!(error = %e, "what waits for the owner could not be read");
    plain(
        StatusCode::SERVICE_UNAVAILABLE,
        "warte can't read its database right now. Something may be waiting for you.",
    )
}

/// The same inside the dashboard, which tries again by itself. 200, because
/// the dashboard keeps the view before it on an error.
fn unread_view(e: &impl std::fmt::Display, title: &str, path: &str) -> axum::response::Response {
    tracing::error!(error = %e, view = title, "what waits for the owner could not be read");
    axum::response::Html(format!(
        r##"<div class="overview" hx-get="api/dashboard/{path}" hx-trigger="load delay:30s" hx-target="#content"><h2>{title}</h2><p class="err" role="alert"><b>warte can't read its database right now.</b> Something may be waiting for you that this page can't show. It tries again every 30 seconds.</p></div>"##
    ))
    .into_response()
}

type Rows = Vec<(String, serde_json::Value)>;

/// Every row of a decision and every answer, for the decisions (REQ-DECIDE-001).
async fn decision_rows(state: &AppState) -> Result<(Rows, Vec<serde_json::Value>), sqlx::Error> {
    let rows = crate::decisions::load(state.db.pool()).await?;
    let answers: Vec<serde_json::Value> = sqlx::query_as::<_, (String,)>(
        "SELECT content FROM agent_data WHERE data_type = 'answer.v1' ORDER BY captured_at DESC",
    )
    .fetch_all(state.db.pool())
    .await?
    .into_iter()
    .filter_map(|(c,)| serde_json::from_str(&c).ok())
    .collect();
    Ok((rows, answers))
}

/// The decisions answered in the Answered window: those answered in warte
/// and those answered in chat and recorded afterwards (REQ-DECIDE-005),
/// newest first.
async fn answered_all(
    state: &AppState,
    rows: &[(String, serde_json::Value)],
    answers: &[serde_json::Value],
    now: i64,
) -> Result<Vec<crate::decisions::Answered>, sqlx::Error> {
    let mut out = crate::decisions::answered_recent(rows, answers, now);
    let recorded: Vec<(String, serde_json::Value)> = sqlx::query_as::<_, (String, String)>(
        "SELECT agent_id, content FROM agent_data WHERE data_type = ? ORDER BY captured_at ASC",
    )
    .bind(crate::decisions::recorded::KIND)
    .fetch_all(state.db.pool())
    .await?
    .into_iter()
    .filter_map(|(a, c)| serde_json::from_str(&c).ok().map(|v| (a, v)))
    .collect();
    let names = agent_names(state).await;
    out.extend(crate::decisions::recorded::answered(&recorded, &names, now));
    let at = |a: &crate::decisions::Answered| {
        a.answer["answered_at"]
            .as_str()
            .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
            .map(|t| t.timestamp())
            .unwrap_or(0)
    };
    out.sort_by_key(|a| std::cmp::Reverse(at(a)));
    Ok(out)
}

fn always_open(state: &AppState) -> Vec<String> {
    state
        .config
        .glance
        .as_ref()
        .map(|g| g.always_open.clone())
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| crate::glance::ALWAYS_OPEN.map(String::from).to_vec())
}

/// HTMX partial: the open decisions (REQ-DECIDE-001), the owner only.
pub async fn decisions_partial(
    State(state): State<AppState>,
    headers: axum::http::HeaderMap,
) -> axum::response::Response {
    let Some((session, who)) = state
        .login
        .as_ref()
        .and_then(|l| l.identity_of(&headers, crate::hub::now()))
    else {
        return axum::response::Html(r#"<div class="overview"><h2>Decisions</h2><p class="empty">Answering the agents' decisions needs a login: configure <code>[auth]</code> and sign in.</p></div>"#.to_string()).into_response();
    };
    let (rows, answers) = match decision_rows(&state).await {
        Ok(x) => x,
        Err(e) => return unread_view(&e, "Decisions", "decisions-partial"),
    };
    let ds = crate::decisions::open(&rows, &answers, &always_open(&state));
    let now = crate::hub::now();
    let recent = match answered_all(&state, &rows, &answers, now).await {
        Ok(r) => r,
        Err(e) => return unread_view(&e, "Decisions", "decisions-partial"),
    };
    let closed = crate::decisions::closed_recent(&rows, &answers, now);
    let (last_seen, picked, marks_line) = pickup_marks(&state).await;
    let csrf = state.tokens.csrf_token(&session);
    let (overview, attached, extras_line) = extras(&state, &who, &ds).await;
    let page = crate::decisions::page(&crate::decisions::Board {
        open: &ds,
        answered: &recent,
        closed: &closed,
        last_seen: &last_seen,
        picked: &picked,
        csrf: &csrf,
        now_s: now,
        overview: &overview,
        attached: &attached,
    });
    axum::response::Html(format!("{marks_line}{extras_line}{page}")).into_response()
}

/// What a page with decisions shows besides them (REQ-DECIDE-013, -014): this
/// login's stars, the background of each decision, and the line that says it
/// when one of the two cannot be read (REQ-OWNERACT-032). The goal and the
/// next steps have no source yet.
async fn extras(
    state: &AppState,
    who: &crate::login::Identity,
    ds: &[crate::decisions::Decision],
) -> (
    crate::decisions::board::Overview,
    std::collections::BTreeMap<String, crate::decisions::attach::Attachment>,
    &'static str,
) {
    let pool = state.db.pool();
    let stars = crate::decisions::board::stars(pool, &who.sub).await;
    // pages of free text can name any repository: the owner's alone
    let attached = match who.role {
        crate::login::Role::Owner => crate::decisions::attach::of(pool, ds).await,
        _ => Ok(Default::default()),
    };
    let line = match (&stars, &attached) {
        (Ok(_), Ok(_)) => "",
        (s, a) => {
            let (stars, background) = (s.as_ref().err(), a.as_ref().err());
            tracing::error!(?stars, ?background, "decision extras");
            r#"<p class="empty">The stars or the background of the decisions can't be read right now.</p>"#
        }
    };
    let overview = crate::decisions::board::Overview {
        stars: stars.unwrap_or_default(),
        ..Default::default()
    };
    (overview, attached.unwrap_or_default(), line)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StarRequest {
    project: String,
    on: bool,
}

/// Star or unstar a project for this login only (REQ-DECIDE-013): the owner
/// role, whose page it is, from this origin with the session's CSRF token. It
/// changes the order on that login's page and nothing else.
async fn api_decision_star(
    State(state): State<AppState>,
    headers: axum::http::HeaderMap,
    body: axum::body::Bytes,
) -> axum::response::Response {
    use crate::decisions::board;
    let Some(login) = state.login.as_ref() else {
        return plain(StatusCode::UNAUTHORIZED, "stars need [auth]");
    };
    let now = crate::hub::now();
    let Some((session, who)) = login.identity_of(&headers, now) else {
        return plain(StatusCode::UNAUTHORIZED, "sign in first");
    };
    let csrf = headers.get("x-warte-csrf").and_then(|v| v.to_str().ok());
    if !same_origin(&headers) || csrf != Some(state.tokens.csrf_token(&session).as_str()) {
        return plain(StatusCode::FORBIDDEN, "not from this page");
    }
    if who.role != crate::login::Role::Owner {
        return plain(StatusCode::FORBIDDEN, "only the owner stars projects");
    }
    let req = match serde_json::from_slice::<StarRequest>(&body) {
        Ok(r) if board::valid_project(&r.project) => r,
        _ => return plain(StatusCode::UNPROCESSABLE_ENTITY, "not a star"),
    };
    match board::set_star(state.db.pool(), &who.sub, &req.project, req.on, now).await {
        Ok(true) => StatusCode::NO_CONTENT.into_response(),
        Ok(false) => plain(StatusCode::CONFLICT, "too many starred projects"),
        Err(_) => plain(StatusCode::INTERNAL_SERVER_ERROR, "database error"),
    }
}

/// Each agents row's last heartbeat (REQ-DECIDE-003), epoch seconds. Not
/// the rows posted on it: warte writes rows on an agent's row itself
/// (answers, alerts, lanes), so they are no sign the agent lives.
async fn agents_last_seen(
    state: &AppState,
) -> anyhow::Result<std::collections::BTreeMap<String, i64>> {
    let agents = state.agents.list().await?;
    Ok(agents
        .into_iter()
        .filter_map(|a| a.last_heartbeat.map(|t| (a.id, t.timestamp())))
        .collect())
}

/// Each agents row's last heartbeat, what the agents picked up, and the line
/// that says it when one of the two cannot be read: "not picked up yet" would
/// then be a guess (REQ-OWNERACT-032).
async fn pickup_marks(
    state: &AppState,
) -> (
    std::collections::BTreeMap<String, i64>,
    std::collections::BTreeMap<(String, String), i64>,
    &'static str,
) {
    let read = (
        agents_last_seen(state).await,
        crate::owneractions::pickup::all(state).await,
    );
    let line = match &read {
        (Ok(_), Ok(_)) => "",
        (seen, picked) => {
            let (seen, picked) = (seen.as_ref().err(), picked.as_ref().err());
            tracing::error!(?seen, ?picked, "pickup marks");
            r#"<p class="empty">The agents' names, when they were last heard, or what they picked up can't be read right now.</p>"#
        }
    };
    (read.0.unwrap_or_default(), read.1.unwrap_or_default(), line)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AnswerRequest {
    notice_id: String,
    revision: u64,
    option_id: String,
    #[serde(default)]
    note: Option<String>,
    /// What the page measured (pulseengine.eu#467); absent from other clients.
    #[serde(default)]
    reading: Option<crate::decisions::ReadingIn>,
}

/// Answer a decision (REQ-DECIDE-001): the owner role only, from this
/// origin with the session's CSRF token. Stores an `answer.v1` row on the
/// agent that asked; logged with who and which notice, never the note.
async fn api_decisions_answer(
    State(state): State<AppState>,
    headers: axum::http::HeaderMap,
    body: axum::body::Bytes,
) -> axum::response::Response {
    let Some(login) = state.login.as_ref() else {
        return plain(StatusCode::UNAUTHORIZED, "answering needs [auth]");
    };
    let Some((session, who)) = login.identity_of(&headers, crate::hub::now()) else {
        return plain(StatusCode::UNAUTHORIZED, "sign in first");
    };
    let csrf = headers.get("x-warte-csrf").and_then(|v| v.to_str().ok());
    if !same_origin(&headers) || csrf != Some(state.tokens.csrf_token(&session).as_str()) {
        return plain(StatusCode::FORBIDDEN, "not from this page");
    }
    if who.role != crate::login::Role::Owner {
        return plain(StatusCode::FORBIDDEN, "only the owner answers decisions");
    }
    let Ok(req) = serde_json::from_slice::<AnswerRequest>(&body) else {
        return plain(StatusCode::UNPROCESSABLE_ENTITY, "not an answer");
    };
    let (rows, answers) = match decision_rows(&state).await {
        Ok(x) => x,
        Err(e) => return unread(&e),
    };
    let now = Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    let (agent_row, answer) = match crate::decisions::answer(
        &rows,
        &answers,
        &req.notice_id,
        req.revision,
        &req.option_id,
        req.note.as_deref(),
        req.reading,
        &now,
    ) {
        Ok(x) => x,
        // 410: the decision is closed, answered or gone, so the page takes
        // the card out; 409: reload (changed revision, option not offered)
        Err(e) if crate::decisions::is_gone(&e) => return plain(StatusCode::GONE, &e),
        Err(e) => return plain(StatusCode::CONFLICT, &e),
    };
    let r = sqlx::query(
        "INSERT INTO agent_data (id, agent_id, data_type, content, captured_at, instance_id) VALUES (?, ?, 'answer.v1', ?, ?, ?)",
    )
    .bind(uuid::Uuid::now_v7().to_string())
    .bind(&agent_row)
    .bind(answer.to_string())
    .bind(Utc::now().to_rfc3339())
    .bind(state.config.instance_id())
    .execute(state.db.pool())
    .await;
    match r {
        Ok(_) => {
            state.answer_waiters.wake();
            tracing::info!(user = %who.name, notice = %req.notice_id, option = %req.option_id, "decision answered");
            (StatusCode::CREATED, Json(answer)).into_response()
        }
        Err(e) => {
            tracing::error!(error = %e, "decision answer");
            plain(StatusCode::INTERNAL_SERVER_ERROR, "database error")
        }
    }
}

fn owner_ghe(state: &AppState) -> Option<String> {
    crate::owneractions::ghe_host(state.config.github.as_ref().map(|g| g.api_url.as_str()))
}

/// The agents row names, for the view; a view shows the row's id for a name
/// that is missing.
async fn agent_names(state: &AppState) -> std::collections::BTreeMap<String, String> {
    state
        .agents
        .list()
        .await
        .unwrap_or_default()
        .into_iter()
        .map(|a| (a.id, a.name))
        .collect()
}

/// A session queues an action for the owner (REQ-OWNERACT-001): the poster is
/// the token's agent, bound by the middleware, never the body. A refusal
/// stores nothing; an action equal to an open one returns that one; an action
/// whose condition already holds is stored resolved (REQ-OWNERACT-003).
/// Logged with the agent, id and action, never the command.
async fn api_agent_owner_action(
    State(state): State<AppState>,
    Path(name): Path<String>,
    body: axum::body::Bytes,
) -> axum::response::Response {
    use crate::owneractions as oa;
    let Ok(a) = serde_json::from_slice::<oa::OwnerAction>(&body) else {
        return plain(
            StatusCode::UNPROCESSABLE_ENTITY,
            "not an owner action (schema_version 1, no unknown fields)",
        );
    };
    let ghe = owner_ghe(&state);
    let dw = match a.check(ghe.as_deref()) {
        Ok(d) => d,
        Err(e) => return plain(StatusCode::UNPROCESSABLE_ENTITY, &e),
    };
    // at intake only, so nothing already queued disappears (REQ-OWNERACT-023,
    // REQ-SEC-007)
    if let Err(e) = oa::check_push_refspec(&a, &dw).and_then(|()| a.check_visible()) {
        return plain(StatusCode::UNPROCESSABLE_ENTITY, &e);
    }
    let mine = match inbox_scope(&state, &name).await {
        Ok((_, mine)) => mine,
        Err(e) => return unread(&e),
    };
    let Some(agent_row) = mine.iter().next().cloned() else {
        return plain(StatusCode::CONFLICT, "register the agent first");
    };
    let f = match oa::resolve::try_folded(&state).await {
        Ok(f) => f,
        Err(e) => return unread(&e),
    };
    if let Some(d) = oa::duplicate_of(&f.open, &a, &dw) {
        return Json(serde_json::json!({"id": d.id, "status": "duplicate"})).into_response();
    }
    // waits_on names open items only (REQ-OWNERACT-005)
    if let Some(w) = a
        .waits_on
        .iter()
        .find(|w| !f.open.iter().any(|i| &i.id == *w))
    {
        return plain(
            StatusCode::UNPROCESSABLE_ENTITY,
            &format!(
                "waits_on: {} is not an open owner action",
                w.chars().take(80).collect::<String>()
            ),
        );
    }
    // item:<id> names an owner action, open or resolved (REQ-OWNERACT-006)
    let known = |id: &str| f.open.iter().chain(f.resolved.iter()).any(|i| i.id == id);
    for c in a.after_conds().unwrap_or_default() {
        if let oa::DoneWhen::Item { id } = &c {
            if !known(id) {
                return plain(
                    StatusCode::UNPROCESSABLE_ENTITY,
                    &format!("after: item:{id} is not an owner action"),
                );
            }
        }
    }
    // a capped queue per agent: 20 open for v1 and v2, 100 for v3
    // (REQ-OWNERACT-007); a stale item no longer counts, and a duplicate
    // above still answers
    let open_mine = f
        .open
        .iter()
        .filter(|i| mine.contains(&i.agent_row) && !i.is_stale())
        .count();
    if open_mine >= oa::open_cap(a.schema_version) {
        return plain(
            StatusCode::TOO_MANY_REQUESTS,
            &format!(
                "this agent has {open_mine} open owner actions, the most it may have; wait until some are done"
            ),
        );
    }
    let id = uuid::Uuid::now_v7().to_string();
    let action = a.action.as_str();
    let stored = oa::Stored {
        id: id.clone(),
        received_at: Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
        item: a,
    };
    let content = serde_json::to_value(&stored).unwrap_or(serde_json::Value::Null);
    if !oa::resolve::put(&state, &agent_row, oa::KIND, &content).await {
        return plain(StatusCode::INTERNAL_SERVER_ERROR, "database error");
    }
    let status = if oa::resolve::at_intake(&state, &agent_row, &id).await {
        "resolved"
    } else {
        "open"
    };
    tracing::info!(agent = %name, id = %id, action, status, "owner action queued");
    (
        StatusCode::CREATED,
        Json(serde_json::json!({"id": id, "status": status})),
    )
        .into_response()
}

/// The posting agent withdraws its own item, with a reason
/// (REQ-OWNERACT-019): body `{"id", "reason"}`. 200 `{"id", "status":
/// "withdrawn"}`; an item resolved already answers its current resolution
/// and changes nothing; 403 another agent's, 404 unknown, 422 bad reason.
async fn api_agent_owner_action_withdraw(
    State(state): State<AppState>,
    Path(name): Path<String>,
    body: axum::body::Bytes,
) -> axum::response::Response {
    use crate::owneractions as oa;
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Body {
        id: String,
        reason: String,
    }
    let Ok(b) = serde_json::from_slice::<Body>(&body) else {
        return plain(StatusCode::UNPROCESSABLE_ENTITY, "not {\"id\", \"reason\"}");
    };
    let mine = match inbox_scope(&state, &name).await {
        Ok((_, mine)) => mine,
        Err(e) => return unread(&e),
    };
    let f = match oa::resolve::try_folded(&state).await {
        Ok(f) => f,
        Err(e) => return unread(&e),
    };
    let now = Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    match oa::withdraw(&f, &mine, &b.id, &b.reason, &now) {
        Err((code, why)) => plain(
            StatusCode::from_u16(code).unwrap_or(StatusCode::UNPROCESSABLE_ENTITY),
            &why,
        ),
        Ok(oa::Withdrawal::Already(i)) => {
            let d = i.resolved.as_ref();
            Json(serde_json::json!({
                "id": i.id,
                "status": "resolved",
                "resolved_by": d.map(|d| d.resolved_by),
                "reason": d.and_then(|d| d.reason.clone()),
            }))
            .into_response()
        }
        Ok(oa::Withdrawal::Store(row, done)) => {
            let content = serde_json::to_value(&done).unwrap_or(serde_json::Value::Null);
            if !oa::resolve::put(&state, &row, oa::DONE_KIND, &content).await {
                return plain(StatusCode::INTERNAL_SERVER_ERROR, "database error");
            }
            tracing::info!(agent = %name, id = %done.id, "owner action withdrawn");
            Json(serde_json::json!({"id": done.id, "status": "withdrawn"})).into_response()
        }
    }
}

/// An agent records a decision the owner answered in chat (REQ-DECIDE-005):
/// needs `decisions:record`, bound to the token's agent, which is the
/// recorder; the body cannot name one. A record with an id this agent used
/// before is stored once. It opens, answers and changes no decision.
async fn api_agent_decision_recorded(
    State(state): State<AppState>,
    Path(name): Path<String>,
    body: axum::body::Bytes,
) -> axum::response::Response {
    use crate::decisions::recorded::{Record, KIND};
    let Ok(r) = serde_json::from_slice::<Record>(&body) else {
        return plain(
            StatusCode::UNPROCESSABLE_ENTITY,
            "not a decision record (schema_version 1, no unknown fields)",
        );
    };
    if let Err(e) = r.check(crate::hub::now()).and_then(|()| r.check_visible()) {
        return plain(StatusCode::UNPROCESSABLE_ENTITY, &e);
    }
    let mine = match inbox_scope(&state, &name).await {
        Ok((_, mine)) => mine,
        Err(e) => return unread(&e),
    };
    let Some(agent_row) = mine.iter().next().cloned() else {
        return plain(StatusCode::CONFLICT, "register the agent first");
    };
    let before: Result<Vec<(String,)>, _> =
        sqlx::query_as("SELECT content FROM agent_data WHERE data_type = ? AND agent_id = ?")
            .bind(KIND)
            .bind(&agent_row)
            .fetch_all(state.db.pool())
            .await;
    let before = match before {
        Ok(b) => b,
        Err(e) => return unread(&e),
    };
    let used = before.iter().any(|(c,)| {
        serde_json::from_str::<serde_json::Value>(c)
            .ok()
            .is_some_and(|v| v["id"] == serde_json::json!(r.id))
    });
    if used {
        return Json(serde_json::json!({"id": r.id, "status": "duplicate"})).into_response();
    }
    let content = serde_json::to_value(&r).unwrap_or(serde_json::Value::Null);
    if !crate::owneractions::resolve::put(&state, &agent_row, KIND, &content).await {
        return plain(StatusCode::INTERNAL_SERVER_ERROR, "database error");
    }
    tracing::info!(agent = %name, id = %r.id, "decision recorded");
    (
        StatusCode::CREATED,
        Json(serde_json::json!({"id": r.id, "status": "recorded"})),
    )
        .into_response()
}

/// A session asks warte to re-run a failed or cancelled run
/// (REQ-GHTOKEN-009): bound to the token's agent by the middleware; the
/// broker checks the grant, the cap and GitHub's answer. Each re-run is a
/// `rerun.v1` row on the agent; one re-run at a time, so the cap holds.
async fn api_agent_rerun(
    State(state): State<AppState>,
    Path(name): Path<String>,
    body: axum::body::Bytes,
) -> axum::response::Response {
    let Some(b) = state.github_tokens.as_deref() else {
        return plain(
            StatusCode::NOT_FOUND,
            "no [github_app] configured on this warte",
        );
    };
    let Ok(req) = serde_json::from_slice::<crate::rerun::Request>(&body) else {
        return plain(
            StatusCode::UNPROCESSABLE_ENTITY,
            "not a re-run request (repo, run, reason; no other fields)",
        );
    };
    if let Err(why) = crate::rerun::valid_reason(&req.reason) {
        return plain(StatusCode::UNPROCESSABLE_ENTITY, why);
    }
    let mine = match inbox_scope(&state, &name).await {
        Ok((_, mine)) => mine,
        Err(e) => return unread(&e),
    };
    let Some(agent_row) = mine.iter().next().cloned() else {
        return plain(StatusCode::CONFLICT, "register the agent first");
    };
    let _one = b.rerun_lock.lock().await;
    // unread is not "never re-run": without the count the cap cannot hold
    let prior = match crate::rerun::load(&state).await {
        Ok(rows) => crate::rerun::count(&rows, &req.repo, req.run),
        Err(e) => return unread(&e),
    };
    let done = match b
        .rerun(
            &name,
            &req.repo,
            req.run,
            req.reason.trim(),
            prior,
            crate::hub::now(),
        )
        .await
    {
        Ok(d) => d,
        Err(r) => {
            return plain(
                StatusCode::from_u16(r.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR),
                &r.why,
            )
        }
    };
    let row = crate::rerun::Row {
        schema_version: 1,
        repo: req.repo.clone(),
        run: req.run,
        at: Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
        conclusion: done.conclusion,
        event: done.event,
        reason: req.reason.trim().to_string(),
        jobs: done.jobs,
    };
    let content = serde_json::to_value(&row).unwrap_or(serde_json::Value::Null);
    if !crate::owneractions::resolve::put(&state, &agent_row, crate::rerun::KIND, &content).await {
        tracing::error!(agent = %name, run = req.run, "re-run done but not recorded");
    }
    tracing::info!(agent = %name, repo = %req.repo, run = req.run, jobs = %row.jobs.join(", "), "re-run through warte");
    (
        StatusCode::CREATED,
        Json(serde_json::json!({
            "repo": req.repo,
            "run": req.run,
            "reruns": prior + 1,
            "max": crate::ghtoken::MAX_RERUNS_PER_RUN,
        })),
    )
        .into_response()
}

/// The token's agent's own owner actions, open and resolved
/// (REQ-OWNERACT-003), for `warte agent action list`.
async fn api_agent_owner_actions(
    State(state): State<AppState>,
    Path(name): Path<String>,
    auth: Option<axum::Extension<crate::auth::AuthInfo>>,
) -> axum::response::Response {
    use crate::owneractions as oa;
    let mine = match inbox_scope(&state, &name).await {
        Ok((_, mine)) => mine,
        Err(e) => return unread(&e),
    };
    // the poster sees its stale items too (REQ-OWNERACT-007)
    let f = match oa::resolve::try_folded(&state).await {
        Ok(f) => f,
        Err(e) => return unread(&e),
    };
    let items: Vec<&oa::Item> = f
        .open
        .iter()
        .chain(f.resolved.iter())
        .filter(|i| mine.contains(&i.agent_row))
        .collect();
    // REQ-OWNERACT-024: the posting agent's own token read its resolutions;
    // agents:any reading another agent's list marks nothing
    if auth.is_some_and(|a| a.agent_id == name) {
        let mut by_row: std::collections::BTreeMap<&str, Vec<oa::pickup::Read>> =
            Default::default();
        for i in items.iter().filter(|i| {
            i.resolved
                .as_ref()
                .is_some_and(|d| d.resolved_by != oa::ResolvedBy::Withdrawn)
        }) {
            by_row.entry(i.agent_row.as_str()).or_default().push((
                oa::pickup::OWNER_ACTION,
                i.id.clone(),
                None,
            ));
        }
        for (row, v) in by_row {
            oa::pickup::record(&state, row, &v).await;
        }
    }
    Json(serde_json::json!({ "items": items })).into_response()
}

/// Hold until one of the token's own agent's decisions is answered
/// (REQ-DECIDE-011), for `warte agent answers wait`: bound to the token's
/// agent name, right agents:data. Returns the answered notice ids and a
/// cursor, or the cursor at the timeout; never an answer's option or note.
async fn api_agent_answers_wait(
    State(state): State<AppState>,
    Path(name): Path<String>,
    body: axum::body::Bytes,
) -> axum::response::Response {
    use crate::decisions::wait as w;
    let req: w::WaitRequest = if body.is_empty() {
        Default::default()
    } else {
        match serde_json::from_slice(&body) {
            Ok(r) => r,
            Err(_) => return plain(StatusCode::UNPROCESSABLE_ENTITY, "not a wait request"),
        }
    };
    if let Err(e) = req.check() {
        return plain(StatusCode::BAD_REQUEST, &e);
    }
    let rows = match inbox_scope(&state, &name).await {
        Ok((_, rows)) => rows,
        Err(e) => return unread(&e),
    };
    if rows.is_empty() {
        return plain(StatusCode::NOT_FOUND, "unknown agent");
    }
    let _slot = match state.answer_waiters.take(&name) {
        Ok(s) => s,
        Err(w::Full::Agent) => {
            return plain(
                StatusCode::TOO_MANY_REQUESTS,
                "this agent already holds 2 waits",
            )
        }
        Err(w::Full::All) => {
            return plain(
                StatusCode::SERVICE_UNAVAILABLE,
                "too many waits; retry later",
            )
        }
    };
    match w::wait(&state.answer_waiters, state.db.pool(), &rows, &req).await {
        Ok(out) => Json(out).into_response(),
        Err(w::Ended::Closing) => plain(
            StatusCode::SERVICE_UNAVAILABLE,
            "warte is restarting; retry",
        ),
        Err(w::Ended::Db(e)) => {
            tracing::error!(error = %e, "answer wait");
            plain(StatusCode::INTERNAL_SERVER_ERROR, "database error")
        }
    }
}

/// The open owner actions (REQ-OWNERACT-002), the owner only: each with the
/// posting agent's name, its state and what it waits on, and the refused
/// rows counted by reason. Stale items are the poster's only (REQ-OWNERACT-007).
async fn api_owner_actions(State(state): State<AppState>, who: Reader) -> axum::response::Response {
    let read = ranked_chores(&state, owner_reads(&state, &who)).await;
    let (f, chores, names) = match read {
        Ok((f, c, n, None)) => (f, c, n),
        Ok((.., Some(e))) => return ledger_unread(&e),
        Err(e) => return unread(&e),
    };
    let open: Vec<serde_json::Value> = f
        .open
        .iter()
        .filter(|i| !i.is_stale())
        .map(|i| {
            let mut v = serde_json::to_value(i).unwrap_or(serde_json::Value::Null);
            v["agent"] = names.get(&i.agent_row).cloned().unwrap_or_default().into();
            v
        })
        .collect();
    Json(serde_json::json!({"open": open, "chores": chores, "refused": f.refused})).into_response()
}

/// HTMX partial: My actions (REQ-OWNERACT-002), the owner only.
pub async fn owner_actions_partial(
    State(state): State<AppState>,
    reader: Reader,
    headers: axum::http::HeaderMap,
) -> axum::response::Response {
    use crate::owneractions as oa;
    let Some((session, who)) = state
        .login
        .as_ref()
        .and_then(|l| l.identity_of(&headers, crate::hub::now()))
    else {
        return axum::response::Html(r#"<div class="overview"><h2>My actions</h2><p class="empty">Your actions need a login: configure <code>[auth]</code> and sign in.</p></div>"#.to_string()).into_response();
    };
    let csrf = state.tokens.csrf_token(&session);
    let read = async {
        let c = ranked_chores(&state, owner_reads(&state, &reader)).await?;
        Ok::<_, anyhow::Error>((c, decision_rows(&state).await?))
    };
    let ((f, chores, names, red_unread), (drows, answers)) = match read.await {
        Ok(x) => x,
        Err(e) => return unread_view(&e, "My actions", "owner-actions-partial"),
    };
    let mut ds = crate::decisions::open(&drows, &answers, &always_open(&state));
    ds.sort_by_key(|d| crate::decisions::prio(d).0);
    let now = crate::hub::now();
    let recent = match answered_all(&state, &drows, &answers, now).await {
        Ok(r) => r,
        Err(e) => return unread_view(&e, "My actions", "owner-actions-partial"),
    };
    let closed = crate::decisions::closed_recent(&drows, &answers, now);
    let (last_seen, picked, marks_line) = pickup_marks(&state).await;
    let (overview, attached, extras_line) = extras(&state, &who, &ds).await;
    let decisions = crate::decisions::view(&crate::decisions::Board {
        open: &ds,
        answered: &recent,
        closed: &closed,
        last_seen: &last_seen,
        picked: &picked,
        csrf: &csrf,
        now_s: now,
        overview: &overview,
        attached: &attached,
    });
    // REQ-OWNERACT-020: what the page lists, for its poll; no ages in it
    let mut keys: Vec<String> = ds.iter().map(|d| format!("d:{}", d.notice)).collect();
    keys.extend(
        recent
            .iter()
            .map(|a| format!("a:{}:{}", a.notice["id"], a.answer)),
    );
    keys.extend(
        closed
            .iter()
            .map(|c| format!("x:{}:{}", c.notice["id"], c.at)),
    );
    // background that arrived or changed after the page was drawn
    keys.extend(attached.iter().map(|(id, a)| format!("b:{id}:{a:?}")));
    // a star set on another device
    keys.extend(overview.stars.iter().map(|p| format!("s:{p}")));
    keys.extend(chores.iter().map(oa::chore_key));
    keys.extend(f.open.iter().map(|i| format!("o:{}:{}", i.id, i.state)));
    keys.extend(f.resolved.iter().map(|i| format!("r:{}", i.id)));
    keys.extend(f.refused.iter().map(|(r, n)| format!("f:{r}:{n}")));
    // a pickup (REQ-OWNERACT-024) updates the marks
    keys.push(format!("p:{}", picked.len()));
    if !marks_line.is_empty() {
        keys.push("p:unread".into());
    }
    if !extras_line.is_empty() {
        keys.push("e:unread".into());
    }
    let owner = who.role == crate::login::Role::Owner;
    let ending = match owner {
        true => crate::display::routes::note(&state, now).await,
        false => String::new(),
    };
    keys.push(format!("n:{ending}"));
    // REQ-DAYNOTE-001: a note or goal that goes nowhere without the owner
    let hint = match crate::daynote::waiting(state.db.pool()).await {
        Ok((n, g)) if owner && (n.is_some() || g.is_some()) => {
            keys.push(format!(
                "w:{:?}:{:?}",
                n.map(|n| n.version),
                g.map(|g| g.version)
            ));
            r##"<p class="dn-hint">A briefing waits for your OK. <a href="#briefing">Open the briefing</a></p>"##
        }
        Err(e) if owner => {
            tracing::warn!("day note: {e}");
            keys.push("w:unread".into());
            r#"<p class="empty">Whether a briefing waits for your OK can't be read right now.</p>"#
        }
        _ => "",
    };
    // the rest of the list stays: the ledger is a file of its own
    let red_line = match red_unread {
        Some(e) => {
            tracing::error!(error = %e, "red default branches cannot be read");
            keys.push("red:unread".into());
            r#"<p class="empty">Whether a main is red can't be read right now.</p>"#
        }
        None => "",
    };
    let rev = oa::revision(keys.iter().map(String::as_str));
    let blocked = oa::blocked_view(&f, &names);
    let closed = oa::closed_view_marked(&f, &names, now, owner, Some((&picked, &last_seen)));
    let standing = oa::standing::outdated(&f, &names, now);
    let html = oa::ranked_view(
        &decisions, &chores, &blocked, &f.refused, &closed, &csrf, owner, &standing,
    );
    let html = oa::held::mark(&html, &state.held_done.held(crate::hub::now()));
    let html = match owner {
        true => oa::held::mark_unsaved(&html, &state.held_done.not_saved()),
        false => html,
    };
    let body = oa::with_rev(&html, &rev);
    axum::response::Html(format!(
        "{ending}{hint}{red_line}{marks_line}{extras_line}{body}"
    ))
    .into_response()
}

/// Every chore on the owner, ranked (REQ-OWNERACT-005): the open posted
/// items, and what warte collects itself: red default-branch workflows,
/// critical security findings, and from the review scan the green pull
/// requests waiting for the owner's merge and the review requests. Those come
/// from the owner's queue, so they are left out unless `owner_reads`. An error
/// when one of these cannot be read, never a shorter list (REQ-OWNERACT-032);
/// for the red workflows it is the last part, so a page can show the rest.
async fn ranked_chores(
    state: &AppState,
    owner_reads: bool,
) -> anyhow::Result<(
    crate::owneractions::Folded,
    Vec<crate::owneractions::priority::Chore>,
    std::collections::BTreeMap<String, String>,
    Option<anyhow::Error>,
)> {
    use crate::owneractions as oa;
    let now = crate::hub::now();
    let f = oa::resolve::try_folded(state).await?;
    let names = agent_names(state).await;
    let (red, red_unread) = match crate::dashboard::red_runs_within(state, now, 14).await {
        Ok(r) => (r, None),
        Err(e) => (vec![], Some(e)),
    };
    let org = crate::routing::run::org_of(state);
    let ctx = oa::priority::Ctx {
        red_runs: red
            .iter()
            .map(|r| (r.repo.to_ascii_lowercase(), r.run))
            .collect(),
        now,
        web_host: owner_ghe(state).unwrap_or_default(),
    };
    // REQ-OWNERACT-014: a red run on the default branch gates merges (P1);
    // red scheduled runs fold into one P3 line
    let (sched, gating): (Vec<_>, Vec<_>) = red.iter().partition(|r| r.kind == "schedule");
    let mut collected: Vec<oa::priority::Chore> = gating
        .iter()
        .map(|r| oa::priority::red_main(&org, r, now))
        .collect();
    collected.extend(oa::priority::red_scheduled(&sched, now));
    // REQ-ROUTE-007: jobs waiting for a runner too long, one P3 line
    let hours = state.config.routing.as_ref().map_or(3, |r| r.stuck_queue_h);
    collected.extend(oa::priority::stuck_queue(
        &stuck_jobs(state, now),
        hours,
        now,
    ));
    collected.extend(
        crate::findings::Store::new(state.db.pool().clone())
            .open()
            .await?
            .iter()
            .filter(|o| o.finding.severity == crate::findings::Severity::Critical)
            .map(|o| oa::priority::finding(o, now)),
    );
    if let Some(r) = state.reviews.as_ref().filter(|_| owner_reads) {
        let q = r.lock().map(|g| g.clone()).unwrap_or_default();
        let prs: Vec<crate::reviews::Pr> = q.accounts.into_iter().flat_map(|a| a.prs).collect();
        let rule = state
            .config
            .owner_actions
            .as_ref()
            .map(|o| o.merge_rule())
            .unwrap_or_default();
        collected.extend(oa::priority::pull_requests(&prs, &rule, now));
    }
    if let Some(w) = &state.workflow_push {
        let items = w
            .store
            .try_in_states(&[
                crate::wfchange::store::SUBMITTED,
                crate::wfchange::store::PUSHED,
            ])
            .await?;
        collected.extend(crate::wfchange::view::chores(&items, now));
    }
    // adversarial findings to decide, and those holding a release (REQ-LANE-006)
    if let Some(c) = &state.config.lanes {
        let s = crate::lanes::store::Store::new(state.db.pool().clone(), c.shadow_lanes);
        collected.extend(crate::lanes::views::chores(
            &s.findings(None, 1000).await?,
            now,
        ));
    }
    let chores = oa::chores(&f, &names, &ctx, collected);
    Ok((f, chores, names, red_unread))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct OwnerActionDoneRequest {
    id: String,
    /// `done` or `failed` (REQ-OWNERACT-021); Done only.
    #[serde(default)]
    outcome: Option<String>,
    /// The owner's note for the agent (REQ-OWNERACT-021); Done only.
    #[serde(default)]
    note: Option<String>,
    /// Keep it for 10 s, so it can be undone (REQ-OWNERACT-027); Done only.
    #[serde(default)]
    hold: bool,
    /// The countdown ended: pass on what is held, never this body.
    #[serde(default)]
    held: bool,
    /// The press whose countdown ended or that is undone, as the 202 or the
    /// page named it. A tab opened before v1.6.88 names none and means the
    /// press that counts.
    #[serde(default)]
    seq: Option<u64>,
}

/// The owner marks an action done (REQ-OWNERACT-002): the owner role only,
/// from this origin with the session's CSRF token, and only an open item.
/// Stores owner-action-done.v1 on the posting agent (REQ-OWNERACT-003).
async fn api_owner_action_done(
    State(state): State<AppState>,
    headers: axum::http::HeaderMap,
    body: axum::body::Bytes,
) -> axum::response::Response {
    use crate::owneractions as oa;
    let Some(login) = state.login.as_ref() else {
        return plain(StatusCode::UNAUTHORIZED, "marking done needs [auth]");
    };
    let Some((session, who)) = login.identity_of(&headers, crate::hub::now()) else {
        return plain(StatusCode::UNAUTHORIZED, "sign in first");
    };
    let csrf = headers.get("x-warte-csrf").and_then(|v| v.to_str().ok());
    if !same_origin(&headers) || csrf != Some(state.tokens.csrf_token(&session).as_str()) {
        return plain(StatusCode::FORBIDDEN, "not from this page");
    }
    if who.role != crate::login::Role::Owner {
        return plain(
            StatusCode::FORBIDDEN,
            "only the owner marks owner actions done",
        );
    }
    let Ok(req) = serde_json::from_slice::<OwnerActionDoneRequest>(&body) else {
        return plain(StatusCode::UNPROCESSABLE_ENTITY, "not a done request");
    };
    // the countdown on the page ended: pass on what is held, not this body
    if !req.hold {
        // in its own task: a page that leaves meanwhile must not stop it
        // between taking the Done and storing it
        let (s, id, seq) = (state.clone(), req.id.clone(), req.seq);
        let passed = tokio::spawn(async move { pass_on_held(&s, &id, seq).await });
        match passed.await.unwrap_or(Some(Err((
            StatusCode::INTERNAL_SERVER_ERROR,
            "storing it stopped",
        )))) {
            Some(Ok(content)) => return (StatusCode::CREATED, Json(content)).into_response(),
            Some(Err((code, e))) => return plain(code, e),
            // warte restarted meanwhile: storing a plain Done here would turn
            // a Didn't work with a note into a Done without one
            None if req.held => {
                return plain(
                    StatusCode::CONFLICT,
                    "warte no longer holds this answer: it was undone, or warte restarted. This is still open: press Done again.",
                )
            }
            None => {}
        }
    }
    let f = match oa::resolve::try_folded(&state).await {
        Ok(f) => f,
        Err(e) => return unread(&e),
    };
    let now = Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    let (agent_row, done) = match oa::mark_done(&f.open, &req.id, &now) {
        Ok(x) => x,
        Err(e) => return plain(StatusCode::CONFLICT, &e),
    };
    let done = match oa::with_result(done, req.outcome.as_deref(), req.note.as_deref()) {
        Ok(d) => d,
        Err(e) => return plain(StatusCode::UNPROCESSABLE_ENTITY, &e),
    };
    if req.hold {
        let Some(seq) = state.held_done.hold(agent_row, done, crate::hub::now()) else {
            return plain(StatusCode::CONFLICT, "already passed on to the agent");
        };
        let (s, id) = (state.clone(), req.id.clone());
        tokio::spawn(async move {
            let wait = (oa::held::HOLD_S + oa::held::GRACE_S) as u64;
            tokio::time::sleep(std::time::Duration::from_secs(wait)).await;
            pass_on_held(&s, &id, Some(seq)).await;
        });
        tracing::info!(user = %who.name, id = %req.id, "owner action done, held");
        return (
            StatusCode::ACCEPTED,
            Json(serde_json::json!({"id": req.id, "hold_s": oa::held::HOLD_S, "seq": seq})),
        )
            .into_response();
    }
    let content = serde_json::to_value(&done).unwrap_or(serde_json::Value::Null);
    if !oa::resolve::put(&state, &agent_row, oa::DONE_KIND, &content).await {
        return plain(StatusCode::INTERNAL_SERVER_ERROR, "database error");
    }
    // an item waiting on this one is ready now (REQ-OWNERACT-007)
    oa::resolve::refresh(&state).await;
    tracing::info!(user = %who.name, id = %req.id, "owner action done");
    (StatusCode::CREATED, Json(content)).into_response()
}

/// Store a held Done (REQ-OWNERACT-027), once: None when nothing is held.
async fn pass_on_held(
    state: &AppState,
    id: &str,
    seq: Option<u64>,
) -> Option<Result<serde_json::Value, (StatusCode, &'static str)>> {
    use crate::owneractions as oa;
    let json = |d: &oa::Done| serde_json::to_value(d).unwrap_or(serde_json::Value::Null);
    let unsaved = (StatusCode::SERVICE_UNAVAILABLE, oa::held::UNSAVED);
    let _storing = state.held_done.storing.lock().await;
    let (agent_row, done) = match state.held_done.take(id, seq) {
        oa::held::Take::Store(a, d) => (a, d),
        oa::held::Take::Sent(d) => return Some(Ok(json(&d))),
        oa::held::Take::Other => {
            return Some(Err((
                StatusCode::CONFLICT,
                "A later press of yours counts. Reload to see it.",
            )))
        }
        oa::held::Take::Unsaved => return Some(Err(unsaved)),
        oa::held::Take::None => return None,
    };
    // the agent may have withdrawn it, or its condition closed it, meanwhile
    let open = match oa::resolve::try_folded(state).await {
        Ok(f) => f.open,
        // unread is not closed (REQ-OWNERACT-033)
        Err(e) => {
            tracing::error!(%id, %e, "a held Done not stored: the steps cannot be read");
            state.held_done.unsaved(id);
            return Some(Err(unsaved));
        }
    };
    if !open.iter().any(|i| i.id == id) {
        state.held_done.forget(id);
        return Some(Err((StatusCode::CONFLICT, "it closed by itself meanwhile")));
    }
    let content = json(&done);
    if !oa::resolve::put(state, &agent_row, oa::DONE_KIND, &content).await {
        tracing::error!(%id, "a held Done not stored: writing it failed");
        state.held_done.unsaved(id);
        return Some(Err(unsaved));
    }
    // an item waiting on this one is ready now (REQ-OWNERACT-007)
    oa::resolve::refresh(state).await;
    tracing::info!(id = %id, "owner action done, passed on");
    Some(Ok(content))
}

/// The owner takes back a Done within its 10 s (REQ-OWNERACT-027): owner
/// role, this origin, the session's CSRF token.
async fn api_owner_action_undo(
    State(state): State<AppState>,
    headers: axum::http::HeaderMap,
    body: axum::body::Bytes,
) -> axum::response::Response {
    let Some(login) = state.login.as_ref() else {
        return plain(StatusCode::UNAUTHORIZED, "undo needs [auth]");
    };
    let Some((session, who)) = login.identity_of(&headers, crate::hub::now()) else {
        return plain(StatusCode::UNAUTHORIZED, "sign in first");
    };
    let csrf = headers.get("x-warte-csrf").and_then(|v| v.to_str().ok());
    if !same_origin(&headers) || csrf != Some(state.tokens.csrf_token(&session).as_str()) {
        return plain(StatusCode::FORBIDDEN, "not from this page");
    }
    if who.role != crate::login::Role::Owner {
        return plain(StatusCode::FORBIDDEN, "only the owner takes back a Done");
    }
    let Ok(req) = serde_json::from_slice::<OwnerActionDoneRequest>(&body) else {
        return plain(StatusCode::UNPROCESSABLE_ENTITY, "not an undo request");
    };
    match state.held_done.undo(&req.id, req.seq) {
        Some(true) => {}
        Some(false) => {
            return plain(
                StatusCode::CONFLICT,
                "Nothing to take back: the agent has your answer, or it was undone already. Reload to see which.",
            )
        }
        None => {
            return plain(
                StatusCode::CONFLICT,
                "A later press of yours counts. Reload to see it.",
            )
        }
    }
    tracing::info!(user = %who.name, id = %req.id, "owner action undone");
    StatusCode::NO_CONTENT.into_response()
}

/// The owner reopens an item they marked done by mistake (REQ-OWNERACT-016):
/// owner role, this origin, the session's CSRF token, closed by the owner
/// within 7 days. Done absorbs, so the copy is a new item on the same agent.
async fn api_owner_action_reopen(
    State(state): State<AppState>,
    headers: axum::http::HeaderMap,
    body: axum::body::Bytes,
) -> axum::response::Response {
    use crate::owneractions as oa;
    let Some(login) = state.login.as_ref() else {
        return plain(StatusCode::UNAUTHORIZED, "reopening needs [auth]");
    };
    let Some((session, who)) = login.identity_of(&headers, crate::hub::now()) else {
        return plain(StatusCode::UNAUTHORIZED, "sign in first");
    };
    let csrf = headers.get("x-warte-csrf").and_then(|v| v.to_str().ok());
    if !same_origin(&headers) || csrf != Some(state.tokens.csrf_token(&session).as_str()) {
        return plain(StatusCode::FORBIDDEN, "not from this page");
    }
    if who.role != crate::login::Role::Owner {
        return plain(
            StatusCode::FORBIDDEN,
            "only the owner reopens owner actions",
        );
    }
    let Ok(req) = serde_json::from_slice::<OwnerActionDoneRequest>(&body) else {
        return plain(StatusCode::UNPROCESSABLE_ENTITY, "not a reopen request");
    };
    let f = match oa::resolve::try_folded(&state).await {
        Ok(f) => f,
        Err(e) => return unread(&e),
    };
    let i = match oa::reopenable(&f, &req.id, crate::hub::now()) {
        Ok(i) => i,
        Err(e) => return plain(StatusCode::CONFLICT, &e),
    };
    let id = uuid::Uuid::now_v7().to_string();
    let stored = oa::Stored {
        id: id.clone(),
        received_at: Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
        item: i.action.clone(),
    };
    let content = serde_json::to_value(&stored).unwrap_or(serde_json::Value::Null);
    if !oa::resolve::put(&state, &i.agent_row, oa::KIND, &content).await {
        return plain(StatusCode::INTERNAL_SERVER_ERROR, "database error");
    }
    let status = if oa::resolve::at_intake(&state, &i.agent_row, &id).await {
        "resolved"
    } else {
        "open"
    };
    tracing::info!(user = %who.name, from = %req.id, id = %id, status, "owner action reopened");
    (
        StatusCode::CREATED,
        Json(serde_json::json!({"id": id, "reopened_from": req.id, "status": status})),
    )
        .into_response()
}

/// A producer posts its report (REQ-REPORTS-001): the token's right is
/// checked by the middleware (MUTATING_ROUTES); the body against the kind.
async fn api_report_seam_check(
    State(state): State<AppState>,
    body: axum::body::Bytes,
) -> axum::response::Response {
    let kind = crate::reports::SEAM_CHECK;
    match crate::reports::check(&kind, &body) {
        Ok(v) => match crate::reports::Store::new(state.db.pool().clone())
            .put(&kind, &v)
            .await
        {
            Ok(()) => StatusCode::NO_CONTENT.into_response(),
            Err(e) => {
                tracing::error!(error = %e, "report store");
                plain(StatusCode::INTERNAL_SERVER_ERROR, "database error")
            }
        },
        Err(e) => plain(StatusCode::UNPROCESSABLE_ENTITY, &e),
    }
}

/// HTMX partial: the Seams view (#76), the owner only: seam issues can come
/// from private repositories.
pub async fn seams_partial(State(state): State<AppState>) -> axum::response::Response {
    if state.login.is_none() {
        return axum::response::Html(r#"<div class="overview"><h2>Seams</h2><p class="empty">The Seams view lists issues from private repositories too, so it needs a login: configure <code>[auth]</code>.</p></div>"#.to_string()).into_response();
    }
    let r = crate::reports::Store::new(state.db.pool().clone())
        .get(&crate::reports::SEAM_CHECK)
        .await;
    match r {
        Ok(r) => axum::response::Html(crate::reports::seams_view(r.as_ref(), crate::hub::now()))
            .into_response(),
        Err(e) => unread_view(&e, "Seams", "seams-partial"),
    }
}

/// Who may read the reviews (REQ-PRREVIEW-001): with `[auth]` the login gate
/// already required a signed-in user; without it, only a warte bound to
/// loopback, since PR titles and authors are private work data.
pub(crate) fn reviews_allowed(state: &AppState) -> bool {
    state.login.is_some()
        || state
            .config
            .bind
            .parse::<std::net::SocketAddr>()
            .is_ok_and(|a| a.ip().is_loopback())
}

/// The identity the login gate let in, from a session or a provider token.
pub(crate) type Reader = Option<axum::Extension<crate::login::Identity>>;

/// Whether this request has the owner role (REQ-PRREVIEW-006); without
/// `[auth]`, whether it may read the reviews at all.
pub(crate) fn owner_reads(state: &AppState, who: &Reader) -> bool {
    match (&state.login, who) {
        (None, _) => reviews_allowed(state),
        (Some(_), Some(w)) => w.role == crate::login::Role::Owner,
        (Some(_), None) => false,
    }
}

/// The repository names this request's reader may see (REQ-NAMES-001).
/// Without `[auth]` nobody is known, so only a warte bound to loopback shows
/// all of them.
pub(crate) fn names_for(state: &AppState, who: &Reader) -> Names {
    if owner_reads(state, who) {
        return Names::All;
    }
    match &state.names {
        Some(p) => p.names(crate::hub::now()),
        None => {
            let hub = state.config.hub.as_ref();
            Names::none_of(hub.map_or("", |h| &h.org))
        }
    }
}

/// The names a handler may show: the gate's reader, and with an agent's token
/// that agent's own repository too. A token that is wrong or expired adds
/// nothing and is no error.
impl axum::extract::FromRequestParts<AppState> for Names {
    type Rejection = std::convert::Infallible;

    async fn from_request_parts(
        parts: &mut axum::http::request::Parts,
        state: &AppState,
    ) -> Result<Names, Self::Rejection> {
        // a display the owner signed in shows what the owner put on the wall
        // (REQ-DISPLAY-001); only the airport's data gets this mark
        if parts.extensions.get::<crate::display::Shown>().is_some() {
            return Ok(Names::All);
        }
        let who = parts
            .extensions
            .get::<crate::login::Identity>()
            .cloned()
            .map(axum::Extension);
        let names = names_for(state, &who);
        Ok(match crate::auth::agent_of(&state.tokens, &parts.headers) {
            Some(a) => names.and_own(&a.agent_id),
            None => names,
        })
    }
}

/// The machines as this reader may see them.
pub(crate) fn machines_for(
    state: &AppState,
    names: &Names,
) -> Option<std::sync::Arc<crate::probe::Machines>> {
    let m = state.machines.as_ref()?;
    Some(match names {
        Names::All => m.clone(),
        _ => std::sync::Arc::new(m.for_reader(names)),
    })
}

/// The hub as this reader may see it.
pub(crate) fn hub_for(state: &AppState, names: &Names) -> Option<crate::hub::Hub> {
    Some(state.hub.as_ref()?.for_reader(names.clone()))
}

const OWNER_ONLY: &str = "only the owner sees this list";

async fn api_reviews(State(state): State<AppState>, who: Reader) -> axum::response::Response {
    if !reviews_allowed(&state) {
        return plain(
            StatusCode::UNAUTHORIZED,
            "the reviews need [auth], or a warte bound to loopback",
        );
    }
    if !owner_reads(&state, &who) {
        return plain(StatusCode::FORBIDDEN, OWNER_ONLY);
    }
    match &state.reviews {
        None => plain(StatusCode::NOT_FOUND, "no [reviews] configured"),
        Some(s) => Json(s.lock().map(|g| g.clone()).unwrap_or_default()).into_response(),
    }
}

pub async fn reviews_partial(
    State(state): State<AppState>,
    reader: Reader,
    headers: axum::http::HeaderMap,
    axum::extract::Query(q): axum::extract::Query<std::collections::HashMap<String, String>>,
) -> axum::response::Response {
    let body = if !reviews_allowed(&state) {
        r#"<div class="overview"><h2>My queue</h2><p class="empty">The queue shows private work data: configure <code>[auth]</code>, or run this warte on loopback.</p></div>"#.to_string()
    } else if !owner_reads(&state, &reader) {
        r#"<div class="overview"><h2>My queue</h2><p class="empty">Only the owner sees this list.</p></div>"#.to_string()
    } else {
        match &state.reviews {
            None => r#"<div class="overview"><h2>My queue</h2><p class="empty">No <code>[reviews]</code> configured: it needs your own read-only GitHub token for each host.</p></div>"#.to_string(),
            Some(s) => {
                // the owner's session: Done and Refresh buttons, and the marks
                let csrf = state
                    .login
                    .as_ref()
                    .and_then(|l| l.identity_of(&headers, crate::hub::now()))
                    .filter(|(_, who)| who.role == crate::login::Role::Owner)
                    .map(|(session, _)| state.tokens.csrf_token(&session));
                let done = queue_done_marks(&state).await;
                crate::reviews::view_with(
                    &s.lock().map(|g| g.clone()).unwrap_or_default(),
                    q.get("account").map(String::as_str),
                    &done,
                    csrf.as_deref(),
                    crate::hub::now(),
                )
            }
        }
    };
    axum::response::Html(body).into_response()
}

/// Empty when they cannot be read: the queue then lists more, never less.
async fn queue_done_marks(state: &AppState) -> crate::reviews::DoneMarks {
    sqlx::query_as::<_, (String, String)>("SELECT url, updated_at FROM queue_done")
        .fetch_all(state.db.pool())
        .await
        .unwrap_or_default()
        .into_iter()
        .collect()
}

/// The owner's session from this page, or the answer refusing it.
pub(crate) fn owner_session(
    state: &AppState,
    headers: &axum::http::HeaderMap,
) -> Result<String, Box<axum::response::Response>> {
    let Some(login) = state.login.as_ref() else {
        return Err(Box::new(plain(
            StatusCode::UNAUTHORIZED,
            "this needs [auth]",
        )));
    };
    let Some((session, who)) = login.identity_of(headers, crate::hub::now()) else {
        return Err(Box::new(plain(StatusCode::UNAUTHORIZED, "sign in first")));
    };
    let csrf = headers.get("x-warte-csrf").and_then(|v| v.to_str().ok());
    if !same_origin(headers) || csrf != Some(state.tokens.csrf_token(&session).as_str()) {
        return Err(Box::new(plain(StatusCode::FORBIDDEN, "not from this page")));
    }
    if who.role != crate::login::Role::Owner {
        return Err(Box::new(plain(StatusCode::FORBIDDEN, "only the owner")));
    }
    Ok(who.name)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DoneRequest {
    url: String,
    updated_at: String,
}

/// Mark a queue item done (REQ-PRREVIEW-004): hidden until its updatedAt
/// moves. Only an item the queue lists now, with the updatedAt it has now.
async fn api_reviews_done(
    State(state): State<AppState>,
    headers: axum::http::HeaderMap,
    body: axum::body::Bytes,
) -> axum::response::Response {
    let who = match owner_session(&state, &headers) {
        Ok(w) => w,
        Err(r) => return *r,
    };
    let Ok(req) = serde_json::from_slice::<DoneRequest>(&body) else {
        return plain(StatusCode::UNPROCESSABLE_ENTITY, "not a done mark");
    };
    let Some(shared) = &state.reviews else {
        return plain(StatusCode::NOT_FOUND, "no [reviews] configured");
    };
    let listed = shared
        .lock()
        .map(|q| {
            q.accounts.iter().any(|s| {
                s.prs
                    .iter()
                    .any(|p| p.url == req.url && p.updated_at == req.updated_at)
                    || s.items
                        .iter()
                        .any(|i| i.url == req.url && i.updated_at == req.updated_at)
            })
        })
        .unwrap_or(false);
    if !listed || req.updated_at.is_empty() {
        return plain(
            StatusCode::CONFLICT,
            "the queue does not list it like that any more; reload",
        );
    }
    let r = sqlx::query(
        "INSERT INTO queue_done (url, updated_at, marked_at, marked_by) VALUES (?, ?, ?, ?) \
         ON CONFLICT(url) DO UPDATE SET updated_at = excluded.updated_at, marked_at = excluded.marked_at, marked_by = excluded.marked_by",
    )
    .bind(&req.url)
    .bind(&req.updated_at)
    .bind(crate::hub::now())
    .bind(&who)
    .execute(state.db.pool())
    .await;
    match r {
        Ok(_) => StatusCode::NO_CONTENT.into_response(),
        Err(_) => plain(
            StatusCode::INTERNAL_SERVER_ERROR,
            "could not store the mark",
        ),
    }
}

/// Scan the queue now (REQ-PRREVIEW-004), at most once a minute.
async fn api_reviews_refresh(
    State(state): State<AppState>,
    headers: axum::http::HeaderMap,
) -> axum::response::Response {
    if let Err(r) = owner_session(&state, &headers) {
        return *r;
    }
    if state.reviews.is_none() {
        return plain(StatusCode::NOT_FOUND, "no [reviews] configured");
    }
    match crate::reviews::request_refresh(crate::hub::now()) {
        Ok(()) => (StatusCode::ACCEPTED, "scanning").into_response(),
        Err(wait) => plain(
            StatusCode::TOO_MANY_REQUESTS,
            &format!("scanned a moment ago; try again in {wait} s"),
        ),
    }
}

/// A host's security findings, sent by its enrolled probe as the signed
/// `security` feed (REQ-FINDINGS-001). Any enrolled, unrevoked host may send
/// its own; one answer for every refusal, the reason to the log.
async fn api_probe_feed_security(
    State(state): State<AppState>,
    Json(f): Json<crate::probe::send::SignedFeed>,
) -> axum::response::Response {
    let refused = || plain(StatusCode::FORBIDDEN, "feed refused");
    if f.name != "security" || f.cert.len() > 16 * 1024 || f.sig.len() > 512 {
        return refused();
    }
    let now = crate::hub::now();
    let v = match crate::probe::send::verify_feed(state.ca.ca_cert_der(), &f, now) {
        Ok(v) => v,
        Err(e) => {
            tracing::warn!(error = %e, "security feed refused");
            return refused();
        }
    };
    match crate::probe::enroll::revoked(&state.db, &v.host, v.issued_at).await {
        Ok(false) => {}
        Ok(true) => {
            tracing::warn!(host = %v.host, "security feed refused: host revoked");
            return refused();
        }
        Err(e) => {
            tracing::error!(error = %e, "security feed: revocation store");
            return plain(StatusCode::SERVICE_UNAVAILABLE, "feed unavailable");
        }
    }
    let report = match crate::findings::parse(&v.data) {
        Ok(r) => r,
        Err(why) => {
            return plain(
                StatusCode::UNPROCESSABLE_ENTITY,
                &format!("report rejected: {why}"),
            )
        }
    };
    match crate::findings::Store::new(state.db.pool().clone())
        .record(&v.host, f.at, now, &report)
        .await
    {
        Ok(true) => StatusCode::NO_CONTENT.into_response(),
        Ok(false) => {
            tracing::warn!(host = %v.host, "security feed refused: not newer than the last (replay?)");
            refused()
        }
        Err(e) => {
            tracing::error!(error = %e, "security feed: store");
            plain(
                StatusCode::INTERNAL_SERVER_ERROR,
                "could not store the findings",
            )
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AcceptRequest {
    host: String,
    source: String,
    rule: String,
    subject: String,
}

/// Accept one finding into its host's baseline (REQ-FINDINGS-001): the owner
/// role only, from this origin with the session's CSRF token.
async fn api_security_accept(
    State(state): State<AppState>,
    headers: axum::http::HeaderMap,
    body: axum::body::Bytes,
) -> axum::response::Response {
    let Some(login) = state.login.as_ref() else {
        return plain(StatusCode::UNAUTHORIZED, "accepting needs [auth]");
    };
    let Some((session, who)) = login.identity_of(&headers, crate::hub::now()) else {
        return plain(StatusCode::UNAUTHORIZED, "sign in first");
    };
    let csrf = headers.get("x-warte-csrf").and_then(|v| v.to_str().ok());
    if !same_origin(&headers) || csrf != Some(state.tokens.csrf_token(&session).as_str()) {
        return plain(StatusCode::FORBIDDEN, "not from this page");
    }
    if who.role != crate::login::Role::Owner {
        return plain(StatusCode::FORBIDDEN, "only the owner accepts findings");
    }
    let Ok(r) = serde_json::from_slice::<AcceptRequest>(&body) else {
        return plain(StatusCode::UNPROCESSABLE_ENTITY, "not an accept request");
    };
    match crate::findings::Store::new(state.db.pool().clone())
        .accept(&r.host, &r.source, &r.rule, &r.subject, &who.name)
        .await
    {
        Ok(true) => {
            tracing::info!(user = %who.name, host = %r.host, rule = %r.rule, "finding accepted into the baseline");
            StatusCode::NO_CONTENT.into_response()
        }
        Ok(false) => plain(StatusCode::CONFLICT, "no such open finding"),
        Err(e) => {
            tracing::error!(error = %e, "accept finding");
            plain(StatusCode::INTERNAL_SERVER_ERROR, "database error")
        }
    }
}

/// HTMX partial: open security findings (REQ-FINDINGS-001), the owner only.
pub async fn security_partial(
    State(state): State<AppState>,
    headers: axum::http::HeaderMap,
) -> axum::response::Response {
    let Some(login) = state.login.as_ref() else {
        return axum::response::Html(r#"<div class="overview"><h2>Security findings</h2><p class="empty">Security findings need a login: configure <code>[auth]</code>.</p></div>"#.to_string()).into_response();
    };
    let ident = login.identity_of(&headers, crate::hub::now());
    let store = crate::findings::Store::new(state.db.pool().clone());
    let (open, silent) = match (store.open().await, store.silent(crate::hub::now()).await) {
        (Ok(o), Ok(s)) => (o, s),
        (Err(e), _) | (_, Err(e)) => {
            return unread_view(&e, "Security findings", "security-partial")
        }
    };
    let csrf = ident
        .filter(|(_, who)| who.role == crate::login::Role::Owner)
        .map(|(s, _)| state.tokens.csrf_token(&s));
    axum::response::Html(crate::findings::view(&open, &silent, csrf.as_deref())).into_response()
}

/// Re-queue offers for one repo's agent (REQ-QUEUE-004, seam B
/// `warte.requeue.v1`). No offers is an empty list with 200.
async fn api_requeue(
    State(state): State<AppState>,
    names: Names,
    Query(q): Query<std::collections::HashMap<String, String>>,
) -> axum::response::Response {
    let Some(repo) = q.get("repo").filter(|r| crate::admission::valid_repo(r)) else {
        return plain(
            StatusCode::BAD_REQUEST,
            "repo is required: a repository name without the org",
        );
    };
    let offers = hub_for(&state, &names)
        .map(|h| h.plan().offers_for(repo))
        .unwrap_or_default();
    Json(serde_json::json!({"schema": "warte.requeue.v1", "offers": offers})).into_response()
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RequeueClear {
    repo: String,
}

/// A person looked at a repo whose re-queue offers stopped (REQ-QUEUE-004):
/// the owner role only, from this origin with the session's CSRF token.
async fn api_requeue_clear(
    State(state): State<AppState>,
    headers: axum::http::HeaderMap,
    body: axum::body::Bytes,
) -> axum::response::Response {
    let Some(login) = state.login.as_ref() else {
        return plain(StatusCode::UNAUTHORIZED, "clearing needs [auth]");
    };
    let Some((session, who)) = login.identity_of(&headers, crate::hub::now()) else {
        return plain(StatusCode::UNAUTHORIZED, "sign in first");
    };
    let csrf = headers.get("x-warte-csrf").and_then(|v| v.to_str().ok());
    if !same_origin(&headers) || csrf != Some(state.tokens.csrf_token(&session).as_str()) {
        return plain(StatusCode::FORBIDDEN, "not from this page");
    }
    if who.role != crate::login::Role::Owner {
        return plain(
            StatusCode::FORBIDDEN,
            "only the owner clears stopped offers",
        );
    }
    let Ok(r) = serde_json::from_slice::<RequeueClear>(&body) else {
        return plain(StatusCode::UNPROCESSABLE_ENTITY, "not a clear request");
    };
    if !crate::admission::valid_repo(&r.repo) {
        return plain(StatusCode::UNPROCESSABLE_ENTITY, "not a repository name");
    }
    let Some(hub) = state.hub.as_ref() else {
        return plain(
            StatusCode::SERVICE_UNAVAILABLE,
            "no ground station configured",
        );
    };
    hub.requeue.clear(&r.repo, crate::hub::now());
    tracing::info!(user = %who.name, repo = %r.repo, "re-queue offers cleared");
    StatusCode::NO_CONTENT.into_response()
}

/// Alerts awaiting the triage agent's verdict, with their context
/// (REQ-ALERT-006, `warte.alert-triage.v1`). A token with `alerts:triage`
/// reading this is the triage runner's heartbeat.
async fn api_alert_triage_pending(
    State(state): State<AppState>,
    headers: axum::http::HeaderMap,
) -> axum::response::Response {
    let now = crate::hub::now();
    let runner = headers
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .and_then(|t| state.tokens.verify_token(t).ok())
        .is_some_and(|p| {
            p.rights
                .iter()
                .any(|r| r == crate::auth::RIGHT_ALERT_TRIAGE)
        });
    let store = crate::alerttriage::Store::new(state.db.pool().clone());
    if runner {
        store.polled(now).await;
    }
    let alerts = match store.pending(now).await {
        Ok(a) => a,
        Err(e) => return unread(&e),
    };
    Json(serde_json::json!({
        "schema": crate::alerttriage::SCHEMA,
        "alerts": alerts,
    }))
    .into_response()
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AlertVerdict {
    id: String,
    verdict: crate::alerttriage::Verdict,
    reason: String,
    model: String,
}

/// The triage agent's verdict on one alert, once (REQ-ALERT-006).
async fn api_alert_triage_verdict(
    State(state): State<AppState>,
    body: axum::body::Bytes,
) -> axum::response::Response {
    let Ok(v) = serde_json::from_slice::<AlertVerdict>(&body) else {
        return plain(StatusCode::UNPROCESSABLE_ENTITY, "not a verdict");
    };
    if v.reason.chars().count() > crate::alerttriage::MAX_REASON || v.model.len() > 100 {
        return plain(StatusCode::UNPROCESSABLE_ENTITY, "reason or model too long");
    }
    let now = crate::hub::now();
    let store = crate::alerttriage::Store::new(state.db.pool().clone());
    store.polled(now).await;
    match store
        .verdict(&v.id, v.verdict, &v.reason, &v.model, now)
        .await
    {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(crate::alerttriage::VerdictError::Already) => {
            plain(StatusCode::CONFLICT, "this alert already has a verdict")
        }
        Err(crate::alerttriage::VerdictError::NotFound) => {
            plain(StatusCode::NOT_FOUND, "no such alert")
        }
        Err(crate::alerttriage::VerdictError::Db) => plain(
            StatusCode::SERVICE_UNAVAILABLE,
            "warte can't use its database right now. The verdict is not stored.",
        ),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct OwnerVerdict {
    id: String,
    verdict: crate::alerttriage::Verdict,
}

/// The owner's one-tap Real or Noise on an alert (REQ-ALERT-006): the owner
/// role only, from this origin with the session's CSRF token.
async fn api_alert_owner_verdict(
    State(state): State<AppState>,
    headers: axum::http::HeaderMap,
    body: axum::body::Bytes,
) -> axum::response::Response {
    let Some(login) = state.login.as_ref() else {
        return plain(StatusCode::UNAUTHORIZED, "marking alerts needs [auth]");
    };
    let Some((session, who)) = login.identity_of(&headers, crate::hub::now()) else {
        return plain(StatusCode::UNAUTHORIZED, "sign in first");
    };
    let csrf = headers.get("x-warte-csrf").and_then(|v| v.to_str().ok());
    if !same_origin(&headers) || csrf != Some(state.tokens.csrf_token(&session).as_str()) {
        return plain(StatusCode::FORBIDDEN, "not from this page");
    }
    if who.role != crate::login::Role::Owner {
        return plain(StatusCode::FORBIDDEN, "only the owner marks alerts");
    }
    let Ok(v) = serde_json::from_slice::<OwnerVerdict>(&body) else {
        return plain(StatusCode::UNPROCESSABLE_ENTITY, "not a verdict");
    };
    let store = crate::alerttriage::Store::new(state.db.pool().clone());
    match store
        .owner(&v.id, v.verdict, &who.name, crate::hub::now())
        .await
    {
        Ok(true) => StatusCode::NO_CONTENT.into_response(),
        Ok(false) => plain(StatusCode::NOT_FOUND, "no such alert"),
        Err(e) => {
            tracing::error!(error = %e, "an alert mark is not stored");
            plain(
                StatusCode::SERVICE_UNAVAILABLE,
                "warte can't use its database right now. The mark is not stored.",
            )
        }
    }
}

/// Outside contributions (REQ-OUTSIDE-001): private work data like the
/// queue, under the same rule.
async fn api_outside(State(state): State<AppState>, who: Reader) -> axum::response::Response {
    if !reviews_allowed(&state) {
        return plain(
            StatusCode::UNAUTHORIZED,
            "outside contributions need [auth], or a warte bound to loopback",
        );
    }
    if !owner_reads(&state, &who) {
        return plain(StatusCode::FORBIDDEN, OWNER_ONLY);
    }
    match &state.outside {
        None => plain(StatusCode::NOT_FOUND, "no [outside] configured"),
        Some(s) => Json(s.lock().map(|g| g.clone()).unwrap_or_default()).into_response(),
    }
}

/// Flake rate per job over 14 days (REQ-FLAKE-001): flaky and watch jobs,
/// their reports, and infra re-runs. The owner only, like the work views.
async fn api_ci_flaky(State(state): State<AppState>, names: Names) -> axum::response::Response {
    if !reviews_allowed(&state) {
        return plain(
            StatusCode::UNAUTHORIZED,
            "the flake rate needs [auth], or a warte bound to loopback",
        );
    }
    let (st, left) = match flake_now(&state, &names).await {
        Ok(Some(x)) => x,
        Ok(None) => return plain(StatusCode::NOT_FOUND, "no ground station on this warte"),
        Err(e) => return ledger_unread(&e),
    };
    (omitted(left), Json(crate::routing::flaky::view(&st))).into_response()
}

/// The flake counts over the window from the ledger now, with what routing
/// reported when `[routing]` is on (REQ-FLAKE-005), and how many rows the name
/// rule leaves out; None without a ground station.
async fn flake_now(
    state: &AppState,
    names: &Names,
) -> anyhow::Result<Option<(crate::routing::flaky::FlakeState, usize)>> {
    let Some(hub) = &state.hub else {
        return Ok(None);
    };
    let now = crate::hub::now();
    let day = crate::hub::report::day_of;
    let (from, until) = (
        day(now - crate::routing::flaky::WINDOW_DAYS * 86_400),
        day(now),
    );
    let recs = hub.read_ledger(from, until).await?;
    let mut st = state
        .routing
        .as_ref()
        .and_then(|s| s.lock().ok().map(|g| g.flake.clone()))
        .unwrap_or_default();
    st.counts = crate::routing::flaky::count(&recs, now);
    let all = st.counts.jobs.len() + st.counts.infra.len();
    st.counts.jobs.retain(|c| names.shows(&c.repo));
    st.counts.infra.retain(|repo, _| names.shows(repo));
    let left = all - st.counts.jobs.len() - st.counts.infra.len();
    Ok(Some((st, left)))
}

/// HTMX partial: the Flaky jobs table under CI history (REQ-FLAKE-005),
/// the owner only. Without a ground station it is empty.
pub async fn flaky_partial(
    State(state): State<AppState>,
    names: Names,
) -> axum::response::Response {
    let (st, left) = match flake_now(&state, &names).await {
        Ok(Some(x)) => x,
        Ok(None) => return axum::response::Html(String::new()).into_response(),
        Err(e) => {
            tracing::error!(error = %e, "flaky jobs");
            return axum::response::Html(
                r#"<section class="panel"><h3>Flaky jobs</h3><p class="empty">The CI ledger can't be read right now.</p></section>"#,
            )
            .into_response();
        }
    };
    let org = crate::routing::run::org_of(&state);
    axum::response::Html(crate::routing::flaky::table(
        &st.counts,
        &st.reported,
        &org,
        left,
    ))
    .into_response()
}

/// Red workflows and their routing (REQ-ROUTE-001): ids, links and times,
/// never error text. The owner only, like the work views.
async fn api_ci_red(State(state): State<AppState>, names: Names) -> axum::response::Response {
    if !reviews_allowed(&state) {
        return plain(
            StatusCode::UNAUTHORIZED,
            "red-run routing needs [auth], or a warte bound to loopback",
        );
    }
    match &state.routing {
        None => plain(StatusCode::NOT_FOUND, "no [routing] configured"),
        Some(s) => {
            let mut st = s.lock().map(|g| g.clone()).unwrap_or_default();
            let all = st.entries.len();
            st.entries.retain(|_, e| names.shows(&e.repo));
            let left = all - st.entries.len();
            let org = state
                .briefing
                .as_ref()
                .and_then(|b| b.latest())
                .map(|b| b.facts.org)
                .unwrap_or_default();
            let red = crate::routing::public_view(&st, &org);
            (omitted(left), Json(serde_json::json!({ "red": red }))).into_response()
        }
    }
}

pub async fn outside_partial(
    State(state): State<AppState>,
    who: Reader,
    axum::extract::Query(q): axum::extract::Query<std::collections::HashMap<String, String>>,
) -> axum::response::Response {
    let body = if !reviews_allowed(&state) {
        r#"<div class="overview"><h2>Outside</h2><p class="empty">Outside contributions show private work data: configure <code>[auth]</code>, or run this warte on loopback.</p></div>"#.to_string()
    } else if !owner_reads(&state, &who) {
        r#"<div class="overview"><h2>Outside</h2><p class="empty">Only the owner sees this list.</p></div>"#.to_string()
    } else {
        match &state.outside {
            None => r#"<div class="overview"><h2>Outside</h2><p class="empty">No <code>[outside]</code> configured: name the orgs and accounts to watch per <code>[[reviews.sources]]</code> host.</p></div>"#.to_string(),
            Some(s) => crate::outside::view(
                &s.lock().map(|g| g.clone()).unwrap_or_default(),
                q.get("account").map(String::as_str),
            ),
        }
    };
    axum::response::Html(body).into_response()
}

/// The token's agent: its row ids and the repositories routing gives it.
async fn inbox_scope(
    state: &AppState,
    name: &str,
) -> anyhow::Result<(
    std::collections::BTreeMap<String, String>,
    std::collections::BTreeSet<String>,
)> {
    let agents = state.agents.list().await?;
    let mine = agents
        .iter()
        .filter(|a| a.name == name)
        .map(|a| a.id.clone())
        .collect();
    Ok((
        crate::routing::owners(&agents, &crate::routing::run::org_of(state)),
        mine,
    ))
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct InboxRequest {
    #[serde(default)]
    kinds: Option<Vec<String>>,
}

/// An agent's open red runs (REQ-ROUTE-005), for `warte agent inbox`: bound
/// to the token's own agent name, right agents:data. Kinds this release does
/// not know are named in `unsupported`, never an error, so one hook works
/// across releases.
async fn api_agent_inbox(
    State(state): State<AppState>,
    Path(name): Path<String>,
    body: axum::body::Bytes,
) -> axum::response::Response {
    let req: InboxRequest = if body.iter().all(u8::is_ascii_whitespace) {
        InboxRequest::default()
    } else {
        match serde_json::from_slice(&body) {
            Ok(r) => r,
            Err(_) => return plain(StatusCode::BAD_REQUEST, "the body is not an inbox request"),
        }
    };
    let kinds = req
        .kinds
        .unwrap_or_else(|| crate::routing::UNNAMED_KINDS.map(String::from).to_vec());
    let unsupported: Vec<&String> = kinds
        .iter()
        .filter(|k| !crate::routing::INBOX_KINDS.contains(&k.as_str()))
        .collect();
    // REQ-DAYNOTE-003: the weekly questions this agent still owes an answer
    let week: Vec<serde_json::Value> = if kinds.iter().any(|k| k == crate::daynote::INBOX_KIND) {
        let owed = crate::daynote::owed(state.db.pool(), &name, crate::hub::now()).await;
        let owed = match owed {
            Ok(r) => r,
            Err(e) => return unread(&e),
        };
        owed.map(|r| {
            serde_json::json!({
                "kind": crate::daynote::INBOX_KIND,
                "id": format!("week-{}", r.round),
                "asked_at": r.at,
                "closes_at": r.at + crate::daynote::ROUND_S,
                "questions": crate::daynote::QUESTIONS.map(|q| q.1),
            })
        })
        .into_iter()
        .collect()
    } else {
        vec![]
    };
    let Some(routing) = &state.routing else {
        return Json(
            serde_json::json!({"items": week, "unsupported": unsupported, "routing": false}),
        )
        .into_response();
    };
    let (owners, mine) = match inbox_scope(&state, &name).await {
        Ok(x) => x,
        Err(e) => return unread(&e),
    };
    let mut rows: Vec<serde_json::Value> = vec![];
    for id in &mine {
        let read = sqlx::query_as::<_, (String,)>(
            "SELECT content FROM agent_data WHERE agent_id = ? AND data_type = 'ci-red.v1' ORDER BY captured_at DESC LIMIT 500",
        )
        .bind(id)
        .fetch_all(state.db.pool())
        .await;
        match read {
            Ok(r) => rows.extend(
                r.into_iter()
                    .filter_map(|(c,)| serde_json::from_str(&c).ok()),
            ),
            Err(e) => return unread(&e),
        }
    }
    let st = routing.lock().map(|g| g.clone()).unwrap_or_default();
    let now = crate::hub::now();
    let mut items = week;
    if kinds.iter().any(|k| k == "ci-red.v1") {
        items.extend(crate::routing::inbox(&st, &owners, &mine, &rows, now));
        // REQ-ROUTE-010: what escalated, for the coordinator
        if state
            .config
            .routing
            .as_ref()
            .is_some_and(|c| c.coordinator == name)
        {
            let org = crate::routing::run::org_of(&state);
            items.extend(crate::routing::place::coordinator_inbox(
                &st, &owners, &mine, &org, &rows, now,
            ));
        }
    }
    if kinds.iter().any(|k| k == "flake-report.v1") {
        items.extend(crate::routing::flaky::inbox(&st.flake, &owners, &mine, now));
    }
    // REQ-ROUTE-007: jobs of its repositories waiting for a runner too long
    if kinds.iter().any(|k| k == crate::routing::stuck::KIND) {
        let s = stuck_jobs(&state, now);
        let org = crate::routing::run::org_of(&state);
        items.extend(crate::routing::stuck::inbox(&s, &org, &owners, &mine, now));
    }
    (
        StatusCode::OK,
        [(axum::http::header::CACHE_CONTROL, "no-store")],
        Json(serde_json::json!({"items": items, "unsupported": unsupported, "routing": true})),
    )
        .into_response()
}

/// The queue scan's jobs past `[routing] stuck_queue_h` (default 3 h),
/// oldest first (REQ-ROUTE-007).
fn stuck_jobs(state: &AppState, now: i64) -> Vec<crate::routing::stuck::Stuck> {
    let hours = state.config.routing.as_ref().map_or(3, |r| r.stuck_queue_h);
    state
        .hub
        .as_ref()
        .and_then(|h| h.snapshot())
        .and_then(|(s, _)| s.queue)
        .map(|q| crate::routing::stuck::stuck(&q, now, hours))
        .unwrap_or_default()
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct InboxAck {
    id: String,
    action: String,
    #[serde(default)]
    arg: Option<String>,
}

/// An agent answers one of its red runs (REQ-ROUTE-005): stored as a
/// `ci-red-ack.v1` row on its own agents row, read by the next routing pass.
async fn api_agent_inbox_ack(
    State(state): State<AppState>,
    Path(name): Path<String>,
    body: axum::body::Bytes,
) -> axum::response::Response {
    let Ok(req) = serde_json::from_slice::<InboxAck>(&body) else {
        return plain(StatusCode::BAD_REQUEST, "the body is not an ack");
    };
    let Some(routing) = &state.routing else {
        return plain(StatusCode::NOT_FOUND, "no [routing] configured");
    };
    let (owners, mine) = match inbox_scope(&state, &name).await {
        Ok(x) => x,
        Err(e) => return unread(&e),
    };
    let st = routing.lock().map(|g| g.clone()).unwrap_or_default();
    let (kind, got) = if req.id.starts_with("flake-") {
        (
            "flake-report-ack.v1",
            crate::routing::flaky::ack_for(
                &st.flake,
                &owners,
                &mine,
                &req.id,
                &req.action,
                req.arg.as_deref(),
            ),
        )
    } else {
        (
            "ci-red-ack.v1",
            crate::routing::ack_for(
                &st,
                &owners,
                &mine,
                &req.id,
                &req.action,
                req.arg.as_deref(),
            ),
        )
    };
    let (row, ack) = match got {
        Ok(x) => x,
        Err(e) => return plain(StatusCode::CONFLICT, &e),
    };
    let r = sqlx::query(
        "INSERT INTO agent_data (id, agent_id, data_type, content, captured_at, instance_id) VALUES (?, ?, ?, ?, ?, ?)",
    )
    .bind(uuid::Uuid::now_v7().to_string())
    .bind(&row)
    .bind(kind)
    .bind(ack.to_string())
    .bind(Utc::now().to_rfc3339())
    .bind(state.config.instance_id())
    .execute(state.db.pool())
    .await;
    match r {
        Ok(_) => (StatusCode::CREATED, Json(ack)).into_response(),
        Err(e) => {
            tracing::error!(error = %e, "inbox ack");
            plain(StatusCode::INTERNAL_SERVER_ERROR, "database error")
        }
    }
}
