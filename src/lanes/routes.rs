//! HTTP routes for adversarial lanes (REQ-LANE-003, REQ-LANE-004): the
//! runner polls, starts and reports with `lanes:run`; a repository's session
//! (`lanes:findings`, the repository assigned to it) lists, accepts and marks
//! its findings fixed; the owner, signed in on this page, does the same and
//! alone rejects or closes. No answer here is unauthenticated, and no log
//! line carries a finding's text.

// The helpers return the refusal itself; the handlers return it at once.
#![allow(clippy::result_large_err)]

use super::store::{Finding, Refused, Store};
use super::{Action, Evidence, LanesConfig, Report};
use crate::server::AppState;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde::Deserialize;
use serde_json::json;

fn plain(code: StatusCode, msg: &str) -> Response {
    (code, msg.to_string()).into_response()
}

fn cfg(state: &AppState) -> Result<&LanesConfig, Response> {
    state
        .config
        .lanes
        .as_ref()
        .ok_or_else(|| plain(StatusCode::NOT_FOUND, "no [lanes] configured on this warte"))
}

fn store(state: &AppState, c: &LanesConfig) -> Store {
    Store::new(state.db.pool().clone(), c.shadow_lanes)
}

fn refused(r: Refused) -> Response {
    match r {
        Refused::NotFound => plain(StatusCode::NOT_FOUND, "no such lane or finding"),
        Refused::Conflict(why) => plain(StatusCode::CONFLICT, &why),
        Refused::Db => plain(StatusCode::INTERNAL_SERVER_ERROR, "database error"),
    }
}

fn lane_id(s: &str) -> Option<i64> {
    s.parse::<i64>().ok().filter(|n| *n > 0)
}

/// Whether the request carries a warte token with `lanes:run`.
fn runner(state: &AppState, headers: &HeaderMap) -> Result<(), Response> {
    let Some(t) = headers
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
    else {
        return Err(plain(
            StatusCode::UNAUTHORIZED,
            "a warte token with lanes:run",
        ));
    };
    match state.tokens.verify_token(t) {
        Ok(p) if p.rights.iter().any(|r| r == crate::auth::RIGHT_LANES_RUN) => Ok(()),
        Ok(_) => Err(plain(StatusCode::FORBIDDEN, "this token has no lanes:run")),
        Err(_) => Err(plain(
            StatusCode::UNAUTHORIZED,
            "a warte token with lanes:run",
        )),
    }
}

/// `GET /api/lanes/pending`: at most one lane, the oldest queued, while none
/// runs, for a repository whose admission verdict is open. Every poll is the
/// runner's heartbeat.
pub async fn pending(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let c = match cfg(&state) {
        Ok(c) => c.clone(),
        Err(r) => return r,
    };
    if let Err(r) = runner(&state, &headers) {
        return r;
    }
    let now = crate::hub::now();
    let s = store(&state, &c);
    s.polled(now).await;
    s.sweep(&c, now).await;
    let mut lanes = vec![];
    let (running, queued) = match (s.running().await, s.queued().await) {
        (Ok(r), Ok(q)) => (r, q),
        (Err(e), _) | (_, Err(e)) => return crate::server::api::unread(&e),
    };
    if running.is_none() {
        let fleet = crate::server::api::fleet(state.hub.as_ref()).ok();
        for l in queued {
            if c.skips(&l.repo) {
                continue;
            }
            let name = l.repo.rsplit('/').next().unwrap_or(&l.repo);
            let open = fleet.as_ref().is_none_or(|(snap, received)| {
                crate::admission::admit(snap, *received, now, name, crate::admission::Kind::Feature)
                    .verdict
                    == crate::admission::Verdict::Open
            });
            if !open {
                continue;
            }
            let fixed = match s.fixed_since_last_lane(&l.repo, l.id).await {
                Ok(f) => f,
                Err(e) => return crate::server::api::unread(&e),
            };
            let recheck: Vec<serde_json::Value> = fixed
                .iter()
                .map(|f| {
                    // a confidential finding's text stays with the agents of
                    // its repository: the runner gets what identifies the fix
                    if f.confidential {
                        json!({
                            "finding_id": f.id, "severity": f.severity, "class": f.class,
                            "confidential": true,
                            "test": f.fix_test, "commit": f.fix_commit,
                        })
                    } else {
                        json!({
                            "finding_id": f.id, "severity": f.severity, "class": f.class,
                            "summary": f.summary, "repro": f.repro, "confidential": false,
                            "test": f.fix_test, "commit": f.fix_commit,
                        })
                    }
                })
                .collect();
            lanes.push(json!({
                "id": l.id,
                "repo": l.repo,
                "pr": l.pr,
                "head_sha": l.head_sha,
                "head_ref": l.head_ref,
                "base_ref": l.base_ref,
                "caps": {"minutes": c.max_minutes, "tokens": c.max_tokens},
                "recheck": recheck,
            }));
            break;
        }
    }
    Json(json!({"schema": super::SCHEMA, "lanes": lanes})).into_response()
}

/// `POST /api/lanes/{id}/start`.
pub async fn start(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    let c = match cfg(&state) {
        Ok(c) => c.clone(),
        Err(r) => return r,
    };
    let Some(id) = lane_id(&id) else {
        return plain(StatusCode::NOT_FOUND, "no such lane");
    };
    match store(&state, &c).start(id, crate::hub::now()).await {
        Ok(l) => {
            tracing::info!(lane = l.id, repo = %l.repo, pr = l.pr, "lanes: started");
            Json(json!({"id": l.id, "status": l.status, "started_at": l.started_at}))
                .into_response()
        }
        Err(r) => refused(r),
    }
}

/// `POST /api/lanes/{id}/report`: once.
pub async fn report(
    State(state): State<AppState>,
    Path(id): Path<String>,
    body: axum::body::Bytes,
) -> Response {
    let c = match cfg(&state) {
        Ok(c) => c.clone(),
        Err(r) => return r,
    };
    let Some(id) = lane_id(&id) else {
        return plain(StatusCode::NOT_FOUND, "no such lane");
    };
    let r: Report = match serde_json::from_slice(&body) {
        Ok(r) => r,
        Err(e) => {
            return plain(
                StatusCode::UNPROCESSABLE_ENTITY,
                &format!(
                    "not a lane report ({:?} error at line {} column {})",
                    e.classify(),
                    e.line(),
                    e.column()
                ),
            )
        }
    };
    if let Err(e) = r.check() {
        return plain(StatusCode::UNPROCESSABLE_ENTITY, &e);
    }
    match store(&state, &c)
        .report(id, &r, &c, crate::hub::now())
        .await
    {
        Ok(done) => {
            tracing::info!(
                lane = id,
                status = %done.status,
                findings = done.findings.len(),
                reopened = done.reopened.len(),
                executions = r.executions.len(),
                "lanes: reported"
            );
            Json(json!({"id": id, "status": done.status, "findings": done.findings, "reopened": done.reopened})).into_response()
        }
        Err(e) => refused(e),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FindingRef {
    pub id: i64,
}

/// A fixed request: the finding and its evidence, in one flat object.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FixedFlat {
    id: i64,
    commit: String,
    test: String,
    red_run: u64,
    green_run: u64,
}

fn parse_fixed(body: &[u8]) -> Result<(i64, Evidence), Response> {
    let f: FixedFlat = serde_json::from_slice(body).map_err(|_| {
        plain(
            StatusCode::UNPROCESSABLE_ENTITY,
            "not a fix: {id, commit, test, red_run, green_run}",
        )
    })?;
    let e = Evidence {
        commit: f.commit,
        test: f.test,
        red_run: f.red_run,
        green_run: f.green_run,
    };
    e.check()
        .map_err(|w| plain(StatusCode::UNPROCESSABLE_ENTITY, &w))?;
    Ok((f.id, e))
}

fn parse_ref(body: &[u8]) -> Result<i64, Response> {
    serde_json::from_slice::<FindingRef>(body)
        .map(|r| r.id)
        .map_err(|_| plain(StatusCode::UNPROCESSABLE_ENTITY, "not a finding: {id}"))
}

/// Check the evidence over GitHub, then mark the finding fixed.
async fn mark_fixed(state: &AppState, s: &Store, f: &Finding, e: &Evidence, by: &str) -> Response {
    // every attempt counts against the fleet-wide hourly limit, refused ones
    // included, before any GitHub call
    if let Err(wait) = s.fix_attempt(crate::hub::now()).await {
        tracing::info!(finding = f.id, by, "lanes: fix verification limited");
        let mut r = plain(
            StatusCode::TOO_MANY_REQUESTS,
            &format!(
                "at most {} fix verifications an hour, fleet-wide; try again in {wait} s",
                super::MAX_FIX_CHECKS_PER_HOUR
            ),
        );
        if let Ok(v) = axum::http::HeaderValue::from_str(&wait.to_string()) {
            r.headers_mut().insert(axum::http::header::RETRY_AFTER, v);
        }
        return r;
    }
    if f.status != "accepted" {
        return plain(
            StatusCode::CONFLICT,
            &format!(
                "the finding is {}; only an accepted finding is fixed",
                f.status
            ),
        );
    }
    let Some(app) = state.config.github_app.as_ref() else {
        return plain(
            StatusCode::SERVICE_UNAVAILABLE,
            "checking a fix needs [github_app]",
        );
    };
    let default_branch = match s.get(f.lane_id).await {
        Err(e) => return crate::server::api::unread(&e),
        Ok(Some(l)) => l.base_ref,
        Ok(None) => {
            return plain(
                StatusCode::INTERNAL_SERVER_ERROR,
                "the finding's lane is gone",
            )
        }
    };
    let owner = f.repo.split('/').next().unwrap_or_default();
    let http = crate::tls::http()
        .user_agent(concat!("warte/", env!("CARGO_PKG_VERSION")))
        .timeout(std::time::Duration::from_secs(20))
        .build()
        .unwrap_or_default();
    let now = crate::hub::now();
    let token = match crate::ghtoken::installation_token_with(
        &http,
        app,
        owner,
        super::verify::permissions(),
        now,
    )
    .await
    {
        Ok(t) => t,
        Err(e) => return plain(StatusCode::BAD_GATEWAY, &e),
    };
    if let Err(why) =
        super::verify::evidence(&http, &app.api_base, &token, &f.repo, &default_branch, e).await
    {
        tracing::info!(finding = f.id, by, "lanes: fix refused");
        return plain(
            StatusCode::UNPROCESSABLE_ENTITY,
            &format!("not marked fixed: {why}"),
        );
    }
    match s.transition(f.id, Action::Fixed, by, Some(e), now).await {
        Ok(f) => {
            tracing::info!(finding = f.id, by, "lanes: finding fixed");
            Json(f).into_response()
        }
        Err(r) => refused(r),
    }
}

async fn apply(state: &AppState, c: &LanesConfig, id: i64, action: Action, by: &str) -> Response {
    match store(state, c)
        .transition(id, action, by, None, crate::hub::now())
        .await
    {
        Ok(f) => {
            tracing::info!(finding = f.id, to = %f.status, by, "lanes: finding");
            Json(f).into_response()
        }
        Err(r) => refused(r),
    }
}

// ---------- the repository's session ----------

/// The repositories assigned to the agent by name, normalised. An `--all`
/// (all_account) grant names none: it reaches a whole account read-only and
/// confers no lane rights.
fn lane_repos(a: Option<crate::ghtoken::Assignment>) -> Vec<String> {
    match a {
        Some(a) if a.all_account.is_none() => a.repos.iter().map(|r| super::norm_repo(r)).collect(),
        _ => vec![],
    }
}

/// The finding, if its repository is explicitly assigned to the agent. An
/// unknown id and another repository's finding answer the same 404, which
/// names nothing.
async fn assigned(state: &AppState, s: &Store, name: &str, id: i64) -> Result<Finding, Response> {
    let not_found = || plain(StatusCode::NOT_FOUND, "no such finding");
    let f = s.finding(id).await.map_err(|r| match r {
        Refused::NotFound => not_found(),
        r => refused(r),
    })?;
    let a = crate::ghtoken::Store::new(state.db.pool().clone())
        .get(name)
        .await
        .map_err(|_| plain(StatusCode::INTERNAL_SERVER_ERROR, "database error"))?;
    if !lane_repos(a).contains(&f.repo) {
        return Err(not_found());
    }
    Ok(f)
}

/// `POST /api/agents/{name}/findings`: the findings of the agent's
/// repositories, confidential ones included.
pub async fn agent_list(State(state): State<AppState>, Path(name): Path<String>) -> Response {
    let c = match cfg(&state) {
        Ok(c) => c.clone(),
        Err(r) => return r,
    };
    let a = match crate::ghtoken::Store::new(state.db.pool().clone())
        .get(&name)
        .await
    {
        Ok(a) => a,
        Err(_) => return plain(StatusCode::INTERNAL_SERVER_ERROR, "database error"),
    };
    let repos = lane_repos(a);
    let findings: Vec<Finding> = if repos.is_empty() {
        vec![]
    } else {
        match store(&state, &c).findings(Some(&repos), 1000).await {
            Ok(f) => f,
            Err(e) => return crate::server::api::unread(&e),
        }
    };
    Json(json!({"schema": super::SCHEMA, "findings": findings})).into_response()
}

/// `POST /api/agents/{name}/findings/accept`.
pub async fn agent_accept(
    State(state): State<AppState>,
    Path(name): Path<String>,
    body: axum::body::Bytes,
) -> Response {
    let c = match cfg(&state) {
        Ok(c) => c.clone(),
        Err(r) => return r,
    };
    let id = match parse_ref(&body) {
        Ok(i) => i,
        Err(r) => return r,
    };
    let s = store(&state, &c);
    if let Err(r) = assigned(&state, &s, &name, id).await {
        return r;
    }
    apply(&state, &c, id, Action::Accept, &format!("agent {name}")).await
}

/// `POST /api/agents/{name}/findings/fixed`.
pub async fn agent_fixed(
    State(state): State<AppState>,
    Path(name): Path<String>,
    body: axum::body::Bytes,
) -> Response {
    let c = match cfg(&state) {
        Ok(c) => c.clone(),
        Err(r) => return r,
    };
    let (id, e) = match parse_fixed(&body) {
        Ok(x) => x,
        Err(r) => return r,
    };
    let s = store(&state, &c);
    let f = match assigned(&state, &s, &name, id).await {
        Ok(f) => f,
        Err(r) => return r,
    };
    mark_fixed(&state, &s, &f, &e, &format!("agent {name}")).await
}

// ---------- the owner ----------

async fn owner_ref(state: &AppState, headers: &HeaderMap, body: &[u8], action: Action) -> Response {
    let who = match crate::server::api::owner_session(state, headers) {
        Ok(w) => w,
        Err(r) => return *r,
    };
    let c = match cfg(state) {
        Ok(c) => c.clone(),
        Err(r) => return r,
    };
    let id = match parse_ref(body) {
        Ok(i) => i,
        Err(r) => return r,
    };
    apply(state, &c, id, action, &format!("owner {who}")).await
}

/// `POST /api/lanes/findings/accept`: the owner, from this page.
pub async fn owner_accept(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Response {
    owner_ref(&state, &headers, &body, Action::Accept).await
}

/// `POST /api/lanes/findings/reject`: noise; the owner only.
pub async fn owner_reject(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Response {
    owner_ref(&state, &headers, &body, Action::Reject).await
}

/// `POST /api/lanes/findings/close`: the owner only.
pub async fn owner_close(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Response {
    owner_ref(&state, &headers, &body, Action::Close).await
}

/// `POST /api/lanes/findings/fixed`: the owner, with the evidence.
pub async fn owner_fixed(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Response {
    let who = match crate::server::api::owner_session(&state, &headers) {
        Ok(w) => w,
        Err(r) => return *r,
    };
    let c = match cfg(&state) {
        Ok(c) => c.clone(),
        Err(r) => return r,
    };
    let (id, e) = match parse_fixed(&body) {
        Ok(x) => x,
        Err(r) => return r,
    };
    let s = store(&state, &c);
    let f = match s.finding(id).await {
        Ok(f) => f,
        Err(r) => return refused(r),
    };
    mark_fixed(&state, &s, &f, &e, &format!("owner {who}")).await
}

/// `GET /api/lanes`: the lanes and findings, the owner only. Without
/// `[auth]`, on loopback, a confidential finding stays without its text.
pub async fn list(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let c = match cfg(&state) {
        Ok(c) => c.clone(),
        Err(r) => return r,
    };
    if !crate::server::api::reviews_allowed(&state) {
        return plain(
            StatusCode::UNAUTHORIZED,
            "the lanes need [auth], or a warte bound to loopback",
        );
    }
    let now = crate::hub::now();
    let owner = state
        .login
        .as_ref()
        .and_then(|l| l.identity_of(&headers, now))
        .is_some_and(|(_, w)| w.role == crate::login::Role::Owner);
    let s = store(&state, &c);
    let read = (
        s.findings(None, 500).await,
        s.lanes(200).await,
        s.last_poll().await,
    );
    let (findings, lanes, last_poll) = match read {
        (Ok(f), Ok(l), Ok(p)) => (f, l, p),
        (Err(e), ..) | (_, Err(e), _) | (.., Err(e)) => return crate::server::api::unread(&e),
    };
    let findings: Vec<serde_json::Value> = findings
        .iter()
        .map(|f| {
            if owner {
                serde_json::to_value(f).unwrap_or_default()
            } else {
                f.public_view()
            }
        })
        .collect();
    let reopened: i64 = findings.iter().filter_map(|f| f["reopened"].as_i64()).sum();
    Json(json!({
        "schema": super::SCHEMA,
        "runner_last_poll": last_poll,
        "lanes": lanes,
        "findings": findings,
        "reopened_after_fixed": reopened,
    }))
    .into_response()
}
