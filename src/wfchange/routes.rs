//! HTTP routes for workflow changes (REQ-WFPUSH-001..004): an agent submits
//! and lists its own; the helper claims, fetches and reports; the owner reads,
//! approves with a WebAuthn assertion, or refuses.

// The helpers return the refusal itself; the handlers return it at once.
#![allow(clippy::result_large_err)]

use super::service::{Service, STEP_PUSH};
use super::store::{self, Item};
use super::webauthn;
use crate::server::{api::unread, AppState};
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{Html, IntoResponse, Response};
use axum::Json;
use serde::Deserialize;
use serde_json::json;
use std::sync::Arc;

fn plain(code: StatusCode, msg: &str) -> Response {
    (code, msg.to_string()).into_response()
}

fn svc(state: &AppState) -> Result<&Arc<Service>, Response> {
    state.workflow_push.as_ref().ok_or_else(|| {
        plain(
            StatusCode::NOT_FOUND,
            "no [workflow_push] configured on this warte",
        )
    })
}

fn cut(s: &str, n: usize) -> String {
    s.chars().filter(|c| !c.is_control()).take(n).collect()
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SubmitQuery {
    pub repo: String,
    pub base: String,
}

/// An agent submits a bundle: one signed commit on the default branch's head
/// of a public repository assigned to it.
pub async fn submit(
    State(state): State<AppState>,
    Path(name): Path<String>,
    Query(q): Query<SubmitQuery>,
    body: axum::body::Bytes,
) -> Response {
    let s = match svc(&state) {
        Ok(s) => s.clone(),
        Err(r) => return r,
    };
    if !crate::ghtoken::valid_repo(&q.repo) {
        return plain(StatusCode::UNPROCESSABLE_ENTITY, "repo is owner/name");
    }
    if !super::git::is_sha(&q.base) {
        return plain(
            StatusCode::UNPROCESSABLE_ENTITY,
            "base is the full SHA of the default branch's head",
        );
    }
    let assigned = match crate::ghtoken::Store::new(state.db.pool().clone())
        .get(&name)
        .await
    {
        Ok(a) => a.is_some_and(|a| a.covers(&q.repo)),
        Err(e) => return unread(&e),
    };
    if !assigned {
        return plain(
            StatusCode::FORBIDDEN,
            "the repository is not assigned to this agent",
        );
    }
    if body.is_empty() || body.len() > s.cfg.max_bundle_bytes {
        return plain(
            StatusCode::PAYLOAD_TOO_LARGE,
            "the bundle is empty or over the size limit",
        );
    }
    let _one = s.lock.lock().await;
    let (fleet, mine) = match s.store.open_counts(&q.repo).await {
        Ok(n) => n,
        Err(e) => return unread(&e),
    };
    if fleet >= s.cfg.max_open {
        return plain(
            StatusCode::TOO_MANY_REQUESTS,
            "too many workflow changes are open; wait for the owner",
        );
    }
    if mine > 0 {
        return plain(
            StatusCode::CONFLICT,
            "a workflow change for this repository is already open",
        );
    }
    let (branch, head) = match s.public_default_head(&q.repo).await {
        Ok(x) => x,
        Err(e) => return plain(StatusCode::FORBIDDEN, &e),
    };
    if head != q.base {
        return plain(
            StatusCode::CONFLICT,
            &format!("the default branch is at {head}; rebase onto it and submit again"),
        );
    }
    let scratch = s.scratch.join(format!("submit-{}", rand::random::<u64>()));
    let url = format!("{}/{}.git", s.cfg.git_base.trim_end_matches('/'), q.repo);
    let signers = s.cfg.allowed_signers.clone();
    let base = q.base.clone();
    let bytes = body.to_vec();
    let analysed = tokio::task::spawn_blocking(move || {
        super::git::Scratch::new(&scratch)?.analyse(
            super::git::Base::Https(&url),
            &base,
            &bytes,
            &signers,
        )
    })
    .await
    .unwrap_or_else(|_| Err("the analysis stopped".into()));
    let a = match analysed {
        Ok(a) => a,
        Err(e) => return plain(StatusCode::UNPROCESSABLE_ENTITY, &e),
    };
    if !a.files.iter().any(|(p, _, _)| super::delta::is_workflow(p)) {
        return plain(
            StatusCode::UNPROCESSABLE_ENTITY,
            "the commit changes no workflow file; push it with your own token",
        );
    }
    if a.workflow_lines > s.cfg.max_workflow_lines {
        return plain(
            StatusCode::UNPROCESSABLE_ENTITY,
            &format!(
                "{} workflow lines changed, over the limit of {}; split it",
                a.workflow_lines, s.cfg.max_workflow_lines
            ),
        );
    }
    let flags = super::git::delta_of(&a);
    let delta: Vec<_> = flags
        .iter()
        .map(|f| json!({"level": f.level.word(), "file": f.file, "what": f.what}))
        .collect();
    let paths: Vec<&str> = a.files.iter().map(|(p, _, _)| p.as_str()).collect();
    let id = match s
        .store
        .insert(
            &store::NewItem {
                agent: &name,
                repo: &q.repo,
                base_branch: &branch,
                base_sha: &q.base,
                head_sha: &a.head_sha,
                bundle: &body,
                paths: &serde_json::to_string(&paths).unwrap_or_default(),
                delta: &serde_json::to_string(&delta).unwrap_or_default(),
                diff: &a.diff,
            },
            crate::hub::now(),
        )
        .await
    {
        Ok(id) => id,
        Err(e) => return plain(StatusCode::INTERNAL_SERVER_ERROR, &e),
    };
    tracing::info!(agent = %name, repo = %q.repo, item = id, "workflow change submitted");
    let red = flags
        .iter()
        .filter(|f| f.level == super::delta::Level::Red)
        .count();
    (
        StatusCode::CREATED,
        Json(json!({"item": id, "head": a.head_sha, "red": red, "flags": flags.len(), "page": format!("workflow-changes?id={id}")})),
    )
        .into_response()
}

fn summary(i: &Item) -> serde_json::Value {
    json!({
        "item": i.id, "repo": i.repo, "head": i.head_sha, "state": i.state,
        "reason": i.reason, "pr": i.pr, "branch": super::service::branch_of(i.id),
    })
}

/// An agent's own workflow changes, newest first.
pub async fn list(State(state): State<AppState>, Path(name): Path<String>) -> Response {
    let s = match svc(&state) {
        Ok(s) => s,
        Err(r) => return r,
    };
    let all = s
        .store
        .try_in_states(&[
            store::SUBMITTED,
            store::APPROVED,
            store::REFUSED,
            store::PUSHED,
            store::MERGED,
            store::RETURNED,
        ])
        .await;
    let all = match all {
        Ok(a) => a,
        Err(e) => return unread(&e),
    };
    let mine: Vec<_> = all
        .iter()
        .rev()
        .filter(|i| i.agent == name)
        .map(summary)
        .collect();
    Json(json!({"items": mine})).into_response()
}

fn helper_only(s: &Service, name: &str) -> Result<(), Response> {
    if name != s.cfg.helper_agent {
        return Err(plain(
            StatusCode::FORBIDDEN,
            "only the configured push helper claims",
        ));
    }
    Ok(())
}

/// The helper claims the oldest approved change: once per change, with a
/// one-repository token of the second App that warte revokes after 10 minutes.
pub async fn claim(State(state): State<AppState>, Path(name): Path<String>) -> Response {
    let s = match svc(&state) {
        Ok(s) => s.clone(),
        Err(r) => return r,
    };
    if let Err(r) = helper_only(&s, &name) {
        return r;
    }
    let now = crate::hub::now();
    let _one = s.lock.lock().await;
    // everything is read before a token is made: an unread claim, bundle or
    // anchor gives 503 and leaves the change as it is
    let claims = match s.store.claims_of(STEP_PUSH).await {
        Ok(c) => c,
        Err(e) => return unread(&e),
    };
    let approved = match s.store.try_in_states(&[store::APPROVED]).await {
        Ok(a) => a,
        Err(e) => return unread(&e),
    };
    for it in approved {
        let claimed = claims.iter().find(|(i, _)| *i == it.id).map(|(_, at)| *at);
        if claimed.is_some_and(|at| now - at < store::TOKEN_LIFE_S) {
            continue;
        }
        if now - it.approved_at.unwrap_or(0) > store::APPROVAL_MAX_AGE_S {
            s.store
                .transition(
                    it.id,
                    store::APPROVED,
                    store::RETURNED,
                    Some("the approval is older than 24 hours"),
                )
                .await;
            continue;
        }
        // claimed once and never reported: it waits for its report until the
        // approval ends, and does not hold up the changes behind it
        if claimed.is_some() {
            continue;
        }
        let bundle = match s.store.bundle(it.id).await {
            Ok(Some(b)) => b,
            Ok(None) => continue,
            Err(e) => return unread(&e),
        };
        if store::digest(&bundle) != it.bundle_digest {
            s.store
                .alarm(
                    "workflow change bundle changed after approval",
                    &format!("item {}", it.id),
                    now,
                )
                .await;
            s.store
                .transition(
                    it.id,
                    store::APPROVED,
                    store::RETURNED,
                    Some("the stored bundle changed"),
                )
                .await;
            continue;
        }
        let anchor = match s.store.log_head().await {
            Ok(h) => h,
            Err(e) => return unread(&e),
        };
        let token = match s.mint(&it.repo, it.id, STEP_PUSH, now).await {
            Ok(t) => t,
            Err(e) => return plain(StatusCode::CONFLICT, &e),
        };
        tracing::info!(item = it.id, repo = %it.repo, "workflow change claimed by the push helper");
        return Json(json!({
            "item": it.id,
            "repo": it.repo,
            "branch": super::service::branch_of(it.id),
            "sha": it.head_sha,
            "base_sha": it.base_sha,
            "bundle_digest": it.bundle_digest,
            "token": token,
            "revoke_within_s": store::REVOKE_AFTER_S,
            "log_anchor": anchor,
        }))
        .into_response();
    }
    StatusCode::NO_CONTENT.into_response()
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ItemRef {
    pub item: i64,
}

/// The claimed bundle's bytes, only while its push claim is live.
pub async fn bundle(
    State(state): State<AppState>,
    Path(name): Path<String>,
    body: axum::body::Bytes,
) -> Response {
    let s = match svc(&state) {
        Ok(s) => s,
        Err(r) => return r,
    };
    if let Err(r) = helper_only(s, &name) {
        return r;
    }
    let Ok(r) = serde_json::from_slice::<ItemRef>(&body) else {
        return plain(StatusCode::UNPROCESSABLE_ENTITY, "not an item reference");
    };
    let now = crate::hub::now();
    let live = match s.store.claims_of(STEP_PUSH).await {
        Ok(c) => c
            .into_iter()
            .any(|(i, at)| i == r.item && now - at < store::REVOKE_AFTER_S),
        Err(e) => return unread(&e),
    };
    let approved = match s.store.try_get(r.item).await {
        Ok(i) => i.is_some_and(|i| i.state == store::APPROVED),
        Err(e) => return unread(&e),
    };
    if !live || !approved {
        return plain(StatusCode::CONFLICT, "no live claim for this change");
    }
    match s.store.bundle(r.item).await {
        Ok(Some(b)) => (
            [(axum::http::header::CONTENT_TYPE, "application/octet-stream")],
            b,
        )
            .into_response(),
        Ok(None) => plain(StatusCode::NOT_FOUND, "no such change"),
        Err(e) => unread(&e),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LogEntry {
    pub record: String,
    pub hash: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Report {
    pub item: i64,
    pub ok: bool,
    #[serde(default)]
    pub pushed_sha: Option<String>,
    pub revoked: bool,
    #[serde(default)]
    pub error: Option<String>,
    pub log: Vec<LogEntry>,
}

/// The helper reports a push: its log must extend warte's anchor, warte
/// revokes its own copy of the token, and checks the branch on GitHub. A
/// report that could not be stored gets 503 and may be sent again as it is.
pub async fn report(
    State(state): State<AppState>,
    Path(name): Path<String>,
    body: axum::body::Bytes,
) -> Response {
    let s = match svc(&state) {
        Ok(s) => s.clone(),
        Err(r) => return r,
    };
    if let Err(r) = helper_only(&s, &name) {
        return r;
    }
    let Ok(r) = serde_json::from_slice::<Report>(&body) else {
        return plain(StatusCode::UNPROCESSABLE_ENTITY, "not a push report");
    };
    let now = crate::hub::now();
    let it = match s.store.try_get(r.item).await {
        Ok(Some(it)) => it,
        Ok(None) => return plain(StatusCode::NOT_FOUND, "no such change"),
        Err(e) => return unread(&e),
    };
    let records: Vec<(String, String)> = r
        .log
        .iter()
        .map(|e| (cut(&e.record, 2000), e.hash.clone()))
        .collect();
    let other = r.ok && r.pushed_sha.as_deref() != Some(it.head_sha.as_str());
    let returned = if !r.ok {
        Some(format!(
            "the push helper refused: {}",
            cut(r.error.as_deref().unwrap_or("no reason"), 200)
        ))
    } else if other {
        Some("the helper pushed another commit".to_string())
    } else {
        None
    };
    let stored = s
        .store
        .report(it.id, &records, returned.as_deref(), now)
        .await;
    s.drop_token(
        it.id,
        STEP_PUSH,
        if r.revoked { "helper" } else { "warte" },
        now,
    )
    .await;
    if matches!(stored, Ok(store::Reported::Broken)) {
        s.store
            .alarm(
                "push helper log does not extend warte's anchor",
                &format!("item {}", it.id),
                now,
            )
            .await;
        return plain(
            StatusCode::CONFLICT,
            "the log does not extend warte's anchor",
        );
    }
    if other {
        s.store
            .alarm(
                "push helper reported another commit than approved",
                &format!("item {}", it.id),
                now,
            )
            .await;
    }
    match stored {
        Err(e) => {
            tracing::error!(error = %e, item = it.id, repo = %it.repo, "a push report is not stored");
            return plain(
                StatusCode::SERVICE_UNAVAILABLE,
                if r.ok {
                    "warte did not store this push: the change is not recorded as pushed; send the report again"
                } else {
                    "warte did not store this report: the change is still approved; send the report again"
                },
            );
        }
        Ok(_) if other => return plain(StatusCode::CONFLICT, "not the approved commit"),
        Ok(_) if !r.ok => return StatusCode::NO_CONTENT.into_response(),
        Ok(store::Reported::NotApproved) => {
            return plain(
                StatusCode::CONFLICT,
                "the change is not approved any more: this push is not counted",
            )
        }
        Ok(_) => {}
    }
    tracing::info!(item = it.id, repo = %it.repo, "workflow change pushed");
    StatusCode::NO_CONTENT.into_response()
}

// ---------------------------------------------------------------- owner

fn owner_write(state: &AppState, headers: &HeaderMap) -> Result<String, Response> {
    let login = state
        .login
        .as_ref()
        .ok_or_else(|| plain(StatusCode::UNAUTHORIZED, "approvals need [auth]"))?;
    let (session, who) = login
        .identity_of(headers, crate::hub::now())
        .ok_or_else(|| plain(StatusCode::UNAUTHORIZED, "sign in first"))?;
    let csrf = headers.get("x-warte-csrf").and_then(|v| v.to_str().ok());
    if !crate::server::api::same_origin(headers)
        || csrf != Some(state.tokens.csrf_token(&session).as_str())
    {
        return Err(plain(StatusCode::FORBIDDEN, "not from this page"));
    }
    if who.role != crate::login::Role::Owner {
        return Err(plain(
            StatusCode::FORBIDDEN,
            "only the owner approves workflow changes",
        ));
    }
    Ok(who.name)
}

/// A single-use challenge for approving one change at its SHA and digest.
pub async fn challenge(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Response {
    let s = match svc(&state) {
        Ok(s) => s,
        Err(r) => return r,
    };
    if let Err(r) = owner_write(&state, &headers) {
        return r;
    }
    let Ok(r) = serde_json::from_slice::<ItemRef>(&body) else {
        return plain(StatusCode::UNPROCESSABLE_ENTITY, "not an item reference");
    };
    if let Err(why) = s.cfg.approval_ready() {
        return plain(StatusCode::CONFLICT, why);
    }
    let it = match s.store.try_get(r.item).await {
        Ok(Some(it)) if it.state == store::SUBMITTED => it,
        Ok(_) => return plain(StatusCode::CONFLICT, "nothing to approve"),
        Err(e) => return unread(&e),
    };
    match s.store.challenge(&it, crate::hub::now()).await {
        Ok(c) => Json(json!({
            "challenge": webauthn::b64(&c),
            "rp_id": s.cfg.rp_id,
            "allow": s.cfg.approvers.iter().map(|a| a.id.clone()).collect::<Vec<_>>(),
            "head": it.head_sha,
        }))
        .into_response(),
        Err(e) => plain(StatusCode::INTERNAL_SERVER_ERROR, &e),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Approve {
    pub item: i64,
    /// The short SHA the page showed; must match.
    pub head: String,
    pub credential_id: String,
    pub client_data_json: String,
    pub authenticator_data: String,
    pub signature: String,
}

/// The owner's approval: a WebAuthn assertion over a challenge bound to the
/// change's SHA and bundle digest, from a configured credential.
pub async fn approve(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Response {
    let s = match svc(&state) {
        Ok(s) => s.clone(),
        Err(r) => return r,
    };
    let who = match owner_write(&state, &headers) {
        Ok(w) => w,
        Err(r) => return r,
    };
    let Ok(a) = serde_json::from_slice::<Approve>(&body) else {
        return plain(StatusCode::UNPROCESSABLE_ENTITY, "not an approval");
    };
    match approve_inner(&s, &a, crate::hub::now()).await {
        Ok(label) => {
            tracing::info!(user = %who, item = a.item, with = %label, "workflow change approved");
            StatusCode::NO_CONTENT.into_response()
        }
        Err((code, why)) => plain(code, &why),
    }
}

/// The approval check, without HTTP: used by the route and the tests.
pub async fn approve_inner(
    s: &Service,
    a: &Approve,
    now: i64,
) -> Result<String, (StatusCode, String)> {
    let bad = |m: &str| (StatusCode::FORBIDDEN, m.to_string());
    // unread is no answer: nothing is approved on it (REQ-OWNERACT-032)
    let no_read = |e: sqlx::Error| {
        tracing::error!(error = %e, "an approval could not be checked");
        (
            StatusCode::SERVICE_UNAVAILABLE,
            "warte can't read its database right now. Nothing was approved.".to_string(),
        )
    };
    let no_write = |e: sqlx::Error| {
        tracing::error!(error = %e, "an approval could not be stored");
        (
            StatusCode::SERVICE_UNAVAILABLE,
            "warte did not store the approval. Nothing was approved.".to_string(),
        )
    };
    let dec = |x: &str| {
        webauthn::unb64(x).map_err(|_| {
            (
                StatusCode::UNPROCESSABLE_ENTITY,
                "not base64url".to_string(),
            )
        })
    };
    let (cd, ad, sig) = (
        dec(&a.client_data_json)?,
        dec(&a.authenticator_data)?,
        dec(&a.signature)?,
    );
    let approver = s
        .cfg
        .approver(&a.credential_id)
        .ok_or_else(|| bad("not a configured approval credential"))?;
    let key = webauthn::unb64(&approver.public_key).map_err(|_| bad("bad configured key"))?;
    let client: serde_json::Value =
        serde_json::from_slice(&cd).map_err(|_| bad("client data is not JSON"))?;
    let ch = client["challenge"]
        .as_str()
        .and_then(|c| webauthn::unb64(c).ok())
        .ok_or_else(|| bad("no challenge"))?;
    let (item, head, digest) = s
        .store
        .take_challenge(&ch, now)
        .await
        .map_err(no_read)?
        .ok_or_else(|| bad("the challenge is unknown, used or expired"))?;
    let it = s
        .store
        .try_get(a.item)
        .await
        .map_err(no_read)?
        .ok_or_else(|| bad("no such change"))?;
    if item != it.id
        || head != it.head_sha
        || digest != it.bundle_digest
        || !it.head_sha.starts_with(&a.head)
        || a.head.len() < 12
    {
        return Err(bad("the challenge is for other content than this change"));
    }
    let prev = s.store.counter(&approver.id).await.map_err(no_read)?;
    let count = webauthn::verify(
        &key,
        &s.cfg.rp_id,
        &s.cfg.origin,
        &ch,
        prev,
        &webauthn::Assertion {
            client_data_json: &cd,
            authenticator_data: &ad,
            signature: &sig,
        },
    )
    .map_err(|e| bad(&e))?;
    // the counter first: an approval never stands without it
    s.store
        .set_counter(&approver.id, count)
        .await
        .map_err(no_write)?;
    let approved = s.store.try_approve(it.id, &approver.label, now).await;
    if !approved.map_err(no_write)? {
        return Err((
            StatusCode::CONFLICT,
            "the change is no longer waiting for approval".into(),
        ));
    }
    Ok(approver.label.clone())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Refuse {
    pub item: i64,
    pub reason: String,
}

pub async fn refuse(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Response {
    let s = match svc(&state) {
        Ok(s) => s,
        Err(r) => return r,
    };
    let who = match owner_write(&state, &headers) {
        Ok(w) => w,
        Err(r) => return r,
    };
    let Ok(r) = serde_json::from_slice::<Refuse>(&body) else {
        return plain(StatusCode::UNPROCESSABLE_ENTITY, "not a refusal");
    };
    let why = format!("refused by the owner: {}", cut(&r.reason, 300));
    for from in [store::SUBMITTED, store::APPROVED] {
        match s
            .store
            .try_transition(r.item, from, store::REFUSED, Some(&why))
            .await
        {
            Ok(true) => {
                tracing::info!(user = %who, item = r.item, "workflow change refused");
                return StatusCode::NO_CONTENT.into_response();
            }
            Ok(false) => {}
            Err(e) => {
                tracing::error!(error = %e, item = r.item, "a refusal is not stored");
                let now_in = s.store.get(r.item).await.map(|i| i.state);
                let still = match now_in.as_deref() {
                    Some(store::APPROVED) => "the change is still approved",
                    Some(store::SUBMITTED) => "the change still waits for approval",
                    _ => "the change is as it was",
                };
                return plain(
                    StatusCode::SERVICE_UNAVAILABLE,
                    &format!("The refusal is not stored: {still}."),
                );
            }
        }
    }
    plain(
        StatusCode::CONFLICT,
        "the change can no longer be refused here",
    )
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Enrol {
    pub credential_id: String,
    pub attestation_object: String,
}

/// Shows the configuration lines for a new credential. Stores nothing: the
/// operator adds the lines to the configuration.
pub async fn enrol(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Response {
    if let Err(r) = svc(&state) {
        return r;
    }
    if let Err(r) = owner_write(&state, &headers) {
        return r;
    }
    let Ok(e) = serde_json::from_slice::<Enrol>(&body) else {
        return plain(StatusCode::UNPROCESSABLE_ENTITY, "not an enrolment");
    };
    let Ok(ao) = webauthn::unb64(&e.attestation_object) else {
        return plain(StatusCode::UNPROCESSABLE_ENTITY, "not base64url");
    };
    match webauthn::registration(&ao) {
        Ok((id, key)) if webauthn::b64(&id) == e.credential_id => (
            StatusCode::OK,
            format!(
                "[[workflow_push.approver]]\nid = \"{}\"\npublic_key = \"{}\"\nlabel = \"phone passkey\"\n",
                webauthn::b64(&id),
                webauthn::b64(&key)
            ),
        )
            .into_response(),
        Ok(_) => plain(StatusCode::UNPROCESSABLE_ENTITY, "the credential id does not match"),
        Err(e) => plain(StatusCode::UNPROCESSABLE_ENTITY, &e),
    }
}

#[derive(Deserialize)]
pub struct PageQuery {
    pub id: Option<i64>,
}

/// The owner's page: open changes, or one change with its delta and diff.
pub async fn page(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(q): Query<PageQuery>,
) -> Response {
    let s = match svc(&state) {
        Ok(s) => s,
        Err(r) => return r,
    };
    let Some(login) = state.login.as_ref() else {
        return plain(StatusCode::UNAUTHORIZED, "approvals need [auth]");
    };
    let Some((session, _)) = login.identity_of(&headers, crate::hub::now()) else {
        return plain(StatusCode::UNAUTHORIZED, "sign in first");
    };
    let csrf = state.tokens.csrf_token(&session);
    let body = match q.id {
        Some(id) => match s.store.try_get(id).await {
            Ok(Some(it)) => super::view::item(&it, &csrf),
            Ok(None) => "<p>No such change.</p>".to_string(),
            Err(e) => return unread(&e),
        },
        None => {
            let all = s
                .store
                .try_in_states(&[
                    store::SUBMITTED,
                    store::APPROVED,
                    store::PUSHED,
                    store::RETURNED,
                    store::REFUSED,
                    store::MERGED,
                ])
                .await;
            match all {
                Ok(l) => super::view::list(&l),
                Err(e) => return unread(&e),
            }
        }
    };
    Html(super::view::page(&body)).into_response()
}

pub async fn enrol_page(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let s = match svc(&state) {
        Ok(s) => s,
        Err(r) => return r,
    };
    let Some(login) = state.login.as_ref() else {
        return plain(StatusCode::UNAUTHORIZED, "enrolment needs [auth]");
    };
    let Some((session, who)) = login.identity_of(&headers, crate::hub::now()) else {
        return plain(StatusCode::UNAUTHORIZED, "sign in first");
    };
    Html(super::view::page(&super::view::enrol(
        &s.cfg.rp_id,
        &who.name,
        &state.tokens.csrf_token(&session),
    )))
    .into_response()
}
