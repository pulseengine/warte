//! API authentication — bearer tokens for mutating operations.
//!
//! REQ-API-002: All mutating API operations (POST, PUT, DELETE, PATCH)
//! SHALL require authentication. Read operations MAY be public but SHALL
//! be rate-limited.
//!
//! Token format: `warte1.<base64url(payload)>.<base64url(signature)>`
//! Payload: { agent_id, issued_at, expires_at, rights: [...] }
//! Signature: Ed25519 over the payload, verified with the CA public key.

pub mod withdraw;

use axum::{
    extract::Request,
    http::{header::AUTHORIZATION, StatusCode},
    middleware::Next,
    response::Response,
};
use chrono::{DateTime, Duration, Utc};
use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

/// POST routes that carry their own authentication and pass without a
/// bearer token: enrollment (one-time token, DD-PROBE-002), signed reports
/// (REQ-PROBE-006), renewals (REQ-PROBE-007) and signed feeds such as
/// temper's report (REQ-TEMPER-002). An auth proxy in front must
/// leave exactly these open (docs: deployment, REQ-DOCS-010).
/// The one write made with a login rather than a token (REQ-ATTN-001).
pub const ATTENTION_PATH: &str = "/api/attention";

/// Writes made with a login, not a token: each handler checks the session,
/// the origin and the session's CSRF token itself (REQ-ATTN-001,
/// REQ-DECIDE-001, REQ-OWNERACT-002). (method, path).
pub const LOGIN_WRITES: [(&str, &str); 22] = [
    ("PUT", ATTENTION_PATH),
    ("POST", "/api/decisions/answer"),
    // the owner's own starred projects (REQ-DECIDE-013)
    ("POST", "/api/decisions/star"),
    // the owner writes, confirms or refuses the briefing (REQ-DAYNOTE-001)
    ("POST", "/api/day-note"),
    ("POST", "/api/security/accept"),
    ("POST", "/api/requeue/clear"),
    ("POST", "/api/alerts/owner-verdict"),
    ("POST", "/api/owner-actions/done"),
    // take back a Done within its 10 s (REQ-OWNERACT-027)
    ("POST", "/api/owner-actions/undo"),
    // reopen an item the owner closed by mistake (REQ-OWNERACT-016)
    ("POST", "/api/owner-actions/reopen"),
    // the owner's approval of a workflow change (REQ-WFPUSH-003); approve
    // also needs a WebAuthn assertion from a configured credential
    ("POST", "/api/workflow-changes/challenge"),
    ("POST", "/api/workflow-changes/approve"),
    ("POST", "/api/workflow-changes/refuse"),
    ("POST", "/api/workflow-changes/enrol"),
    // My queue: hide an item until it changes, and scan now (REQ-PRREVIEW-004)
    ("POST", "/api/reviews/done"),
    ("POST", "/api/reviews/refresh"),
    // the owner decides adversarial findings (REQ-LANE-004)
    ("POST", "/api/lanes/findings/accept"),
    ("POST", "/api/lanes/findings/reject"),
    ("POST", "/api/lanes/findings/close"),
    ("POST", "/api/lanes/findings/fixed"),
    // the owner signs a wall display in or withdraws it (REQ-DISPLAY-001)
    ("POST", "/api/display/confirm"),
    ("POST", "/api/display/withdraw"),
];

pub const PROBE_OPEN_PATHS: [&str; 5] = [
    "/api/probe/enroll",
    "/api/probe/report",
    "/api/probe/renew",
    "/api/probe/feed/temper",
    "/api/probe/feed/security",
];

/// Token payload.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TokenPayload {
    pub agent_id: String,
    pub issued_at: DateTime<Utc>,
    pub expires_at: DateTime<Utc>,
    pub rights: Vec<String>,
    /// The person the agent works for (REQ-ATTN-001): the subject of their
    /// warte login. Their attention schedule is the one this token reads.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner: Option<String>,
}

/// Token manager — issues and verifies bearer tokens.
pub struct TokenManager {
    /// Signing key (Ed25519).
    signing_key: Arc<SigningKey>,
    /// Verifying key (for token verification).
    verifying_key: VerifyingKey,
    /// Token validity in hours.
    token_validity_hours: i64,
    /// Per agent, the end date of the token it last used (REQ-PREDICT-004).
    seen: std::sync::Mutex<std::collections::HashMap<String, i64>>,
    /// The withdrawn tokens (REQ-TOKREVOKE-001); None checks no list.
    withdrawn: Option<withdraw::Withdrawn>,
    /// When a refusal was last logged, per agent ("" for the list itself).
    said: std::sync::Mutex<std::collections::HashMap<String, i64>>,
}

impl TokenManager {
    /// Create a new token manager with a fresh signing key.
    pub fn new(token_validity_hours: i64) -> Self {
        // 32 bytes from the OS as the seed: ed25519-dalek 3 takes a rand_core
        // 0.9 RNG for generate(), and the seed is all generate() draws
        let mut seed = [0u8; 32];
        rand::RngCore::fill_bytes(&mut rand::rngs::OsRng, &mut seed);
        let signing_key = SigningKey::from_bytes(&seed);
        let verifying_key = signing_key.verifying_key();
        Self {
            signing_key: Arc::new(signing_key),
            verifying_key,
            token_validity_hours,
            seen: Default::default(),
            withdrawn: None,
            said: Default::default(),
        }
    }

    /// Load a token manager from a signing key (PEM or raw bytes).
    pub fn from_seed(seed: &[u8; 32], token_validity_hours: i64) -> Self {
        let signing_key = SigningKey::from_bytes(seed);
        let verifying_key = signing_key.verifying_key();
        Self {
            signing_key: Arc::new(signing_key),
            verifying_key,
            token_validity_hours,
            seen: Default::default(),
            withdrawn: None,
            said: Default::default(),
        }
    }

    /// Log a refusal at most once a minute per agent.
    fn say_now(&self, agent: &str) -> bool {
        let now = Utc::now().timestamp();
        let Ok(mut said) = self.said.lock() else {
            return true;
        };
        let last = said.entry(agent.into()).or_insert(0);
        let say = now - *last >= 60;
        if say {
            *last = now;
        }
        say
    }

    /// Refuse the tokens withdrawn in the list at `path` (REQ-TOKREVOKE-001).
    pub fn with_withdrawals(mut self, path: std::path::PathBuf) -> Self {
        self.withdrawn = Some(withdraw::Withdrawn::new(path));
        self
    }

    /// Get the verifying key (for mTLS cert verification).
    pub fn verifying_key(&self) -> &VerifyingKey {
        &self.verifying_key
    }

    /// Issue a bearer token for an agent.
    pub fn issue_token(&self, agent_id: &str, rights: Vec<String>) -> anyhow::Result<String> {
        self.issue_token_owned(agent_id, rights, None)
    }

    /// Issue a bearer token that names the person its agent works for.
    pub fn issue_token_owned(
        &self,
        agent_id: &str,
        rights: Vec<String>,
        owner: Option<&str>,
    ) -> anyhow::Result<String> {
        let now = Utc::now();
        let expires = now + Duration::hours(self.token_validity_hours);

        let payload = TokenPayload {
            agent_id: agent_id.to_string(),
            issued_at: now,
            expires_at: expires,
            rights,
            owner: owner.map(String::from),
        };

        let payload_json = serde_json::to_vec(&payload)?;
        let payload_b64 = base64url_encode(&payload_json);
        let signature = self.signing_key.sign(payload_b64.as_bytes());
        let sig_b64 = base64url_encode(&signature.to_bytes());

        Ok(format!("warte1.{}.{}", payload_b64, sig_b64))
    }

    /// The CSRF token for one login session (REQ-ATTN-001): a hash of the
    /// signing key's signature over the session id, so only this server can
    /// make it and it changes with every session.
    pub fn csrf_token(&self, session_id: &str) -> String {
        use sha2::{Digest, Sha256};
        let sig = self
            .signing_key
            .sign(format!("warte-csrf:{session_id}").as_bytes());
        hex::encode(Sha256::digest(sig.to_bytes()))
    }

    /// Verify a bearer token. Returns the payload if valid.
    pub fn verify_token(&self, token: &str) -> anyhow::Result<TokenPayload> {
        let parts: Vec<&str> = token.split('.').collect();
        if parts.len() != 3 || parts[0] != "warte1" {
            anyhow::bail!("invalid token format");
        }

        let payload_b64 = parts[1];
        let sig_b64 = parts[2];

        // Verify signature
        let sig_bytes = base64url_decode(sig_b64)?;
        let signature = Signature::from_slice(&sig_bytes)?;
        self.verifying_key
            .verify(payload_b64.as_bytes(), &signature)
            .map_err(|_| anyhow::anyhow!("invalid signature"))?;

        // Decode payload
        let payload_json = base64url_decode(payload_b64)?;
        let payload: TokenPayload = serde_json::from_slice(&payload_json)?;

        // Check expiry
        if payload.expires_at < Utc::now() {
            anyhow::bail!("token expired");
        }

        if let Some(list) = &self.withdrawn {
            match list.covers(&payload.agent_id, payload.issued_at.timestamp()) {
                Ok(false) => {}
                Ok(true) => {
                    if self.say_now(&payload.agent_id) {
                        tracing::warn!(agent = %payload.agent_id, "a withdrawn token was used");
                    }
                    if let Ok(mut seen) = self.seen.lock() {
                        seen.remove(&payload.agent_id);
                    }
                    anyhow::bail!("token withdrawn")
                }
                Err(e) => {
                    if self.say_now("") {
                        tracing::error!("no agent token is accepted: {e:#}");
                    }
                    anyhow::bail!("the withdrawal list cannot be read");
                }
            }
        }

        if let Ok(mut seen) = self.seen.lock() {
            seen.insert(payload.agent_id.clone(), payload.expires_at.timestamp());
        }
        Ok(payload)
    }

    /// Each agent's last-used token and when it ends (REQ-PREDICT-004).
    /// A token that ended more than seven days ago is forgotten: its job
    /// was retired or has a new one.
    pub fn seen(&self, now: i64) -> Vec<(String, i64)> {
        let Ok(mut seen) = self.seen.lock() else {
            return Vec::new();
        };
        seen.retain(|_, at| *at > now - 7 * 86_400);
        let mut v: Vec<(String, i64)> = seen.iter().map(|(k, v)| (k.clone(), *v)).collect();
        v.sort();
        v
    }
}

/// Rights an agent token carries by default: the three write routes an agent
/// uses, for its own agent id only (REQ-API-004).
pub const AGENT_RIGHTS: [&str; 3] = ["agents:register", "agents:data", "agents:heartbeat"];

/// The right that lifts the agent binding: a token holding it may write as
/// any agent id, not only its own. The right to the route is still required.
pub const RIGHT_ANY_AGENT: &str = "agents:any";

/// The read right for an agent's own records (REQ-API-005): with `[auth]`,
/// a token holding it may list the agents and read its own agent's row and
/// data. Never a default right; `agents:any` widens it to every agent.
pub const RIGHT_AGENTS_READ: &str = "agents:read";

/// Read the architecture view's data without a login (REQ-ARCHVIEW-001):
/// it shows where every credential lives. Never a default right.
pub const RIGHT_ARCH_READ: &str = "architecture:read";

/// The triage runner (REQ-ALERT-006): read the alerts awaiting a verdict and
/// post one verdict per alert. Never a default right.
pub const RIGHT_ALERT_TRIAGE: &str = "alerts:triage";

/// The adversarial lane runner (REQ-LANE-003): poll for a lane, start it and
/// report it. Never a default right.
pub const RIGHT_LANES_RUN: &str = "lanes:run";

/// A repository's session (REQ-LANE-004): list, accept and mark fixed the
/// findings of the repositories assigned to its agent. Never a default right.
pub const RIGHT_LANES_FINDINGS: &str = "lanes:findings";

/// A session posts and lists its own owner actions (REQ-OWNERACT-009).
/// `agents:data` stays accepted on both routes ([`ALSO_ACCEPTED`]).
pub const RIGHT_OWNER_ACTIONS: &str = "owner_actions:write";

/// Record a decision the owner answered in chat (REQ-DECIDE-005). Never a
/// default right: the operator grants it to the coordinator's token.
pub const RIGHT_DECISIONS_RECORD: &str = "decisions:record";

/// Write the daily lines, propose a goal and ask the weekly questions
/// (REQ-DAYNOTE-001). Never a default right: the operator grants it to the
/// coordinator's token.
pub const RIGHT_DAY_NOTE: &str = "day_note:write";

/// Read every agent's week answers (REQ-DAYNOTE-003). Never a default right:
/// the operator grants it when minting a token on the host.
pub const RIGHT_WEEK_ANSWERS: &str = "week_answers:read";

/// Routes that also accept an older right besides their own: (pattern,
/// right). The owner-action routes needed `agents:data` before
/// `owner_actions:write` existed, and tokens minted then keep working.
pub const ALSO_ACCEPTED: [(&str, &str); 3] = [
    ("/api/agents/{id}/owner-actions", "agents:data"),
    ("/api/agents/{id}/owner-actions/list", "agents:data"),
    ("/api/agents/{id}/owner-actions/withdraw", "agents:data"),
];

/// Every right that opens `rule`: its own and any [`ALSO_ACCEPTED`].
pub fn rights_for(rule: &RouteRule) -> Vec<&'static str> {
    let mut v = vec![rule.right];
    v.extend(
        ALSO_ACCEPTED
            .iter()
            .filter(|(p, _)| *p == rule.pattern)
            .map(|(_, r)| *r),
    );
    v
}

/// The read routes `agents:read` opens, and whose id each names.
pub const AGENT_READ_ROUTES: [(&str, Binding); 3] = [
    ("/api/agents", Binding::None),
    ("/api/agents/{id}", Binding::PathId),
    ("/api/agents/{id}/data", Binding::PathId),
];

/// REQ-API-007 (#46): read routes that need a warte agent token with
/// `agents:read` even without `[auth]`, because they carry an agent's
/// captured data or who holds which rights.
/// With `[auth]` the login gate covers them (they are in `login::SIGNED_IN`).
/// The `{id}` binding is the same as for `AGENT_READ_ROUTES`; `agents:any`
/// lifts it.
pub const TOKEN_READ_ROUTES: [(&str, Binding, &str); 6] = [
    ("/api/agents/{id}/data", Binding::PathId, RIGHT_AGENTS_READ),
    // repository and branch names, never for anonymous reads (REQ-QUEUE-006)
    ("/api/admission/trace", Binding::None, RIGHT_AGENTS_READ),
    (
        "/api/access/list/{id}",
        Binding::TokenAgent,
        RIGHT_AGENTS_READ,
    ),
    ("/api/architecture", Binding::None, RIGHT_ARCH_READ),
    (
        "/api/alerts/triage/pending",
        Binding::None,
        RIGHT_ALERT_TRIAGE,
    ),
    ("/api/lanes/pending", Binding::None, RIGHT_LANES_RUN),
];

/// May this GET pass without `[auth]` (REQ-API-007)? `Ok` for any route not
/// in [`TOKEN_READ_ROUTES`]; otherwise 401 without a valid warte agent token
/// and 403 without `agents:read` or for another agent's `{id}`.
async fn token_read_check(
    state: &crate::server::AppState,
    path: &str,
    token: Option<String>,
) -> Result<(), StatusCode> {
    let Some((binding, id, right)) = TOKEN_READ_ROUTES
        .iter()
        .find_map(|(p, b, r)| match_path(p, path).map(|id| (*b, id, *r)))
    else {
        return Ok(());
    };
    let token = token.ok_or(StatusCode::UNAUTHORIZED)?;
    let p = state
        .tokens
        .verify_token(&token)
        .map_err(|_| StatusCode::UNAUTHORIZED)?;
    let has = |r: &str| p.rights.iter().any(|x| x == r);
    if !has(right) {
        return Err(StatusCode::FORBIDDEN);
    }
    if binding == Binding::None || has(RIGHT_ANY_AGENT) {
        return Ok(());
    }
    let Some(id) = id else {
        return Err(StatusCode::FORBIDDEN);
    };
    let ok = match binding {
        Binding::PathId => {
            matches!(state.agents.get(&id).await, Ok(Some(a)) if a.name == p.agent_id)
        }
        Binding::TokenAgent => id == p.agent_id,
        _ => false,
    };
    if ok {
        Ok(())
    } else {
        Err(StatusCode::FORBIDDEN)
    }
}

/// The agent whose valid warte token came with these headers.
pub fn agent_of(tokens: &TokenManager, headers: &axum::http::HeaderMap) -> Option<TokenPayload> {
    let t = headers.get(AUTHORIZATION)?.to_str().ok()?;
    let t = t.strip_prefix("Bearer ")?;
    // not a login provider's token
    if !t.starts_with("warte1.") {
        return None;
    }
    tokens.verify_token(t).ok()
}

/// The routes an agent asks with its token, where a token that is not valid
/// is no error: the answer says as whom warte saw the caller (REQ-NAMES-003).
pub const CALLER_ROUTES: [&str; 7] = [
    "/api/queue",
    "/api/admission",
    "/api/eta",
    "/api/watch",
    "/api/status.md",
    "/api/requeue",
    "/api/runner-usage",
];

/// The header with the same word, for answers that are not JSON.
pub const CALLER_HEADER: &str = "x-warte-caller";
pub const ANONYMOUS: &str = "anonymous";
pub const SIGNED_IN: &str = "signed-in";

/// Adds `caller` to the answers of [`CALLER_ROUTES`]: the agent's name from
/// its valid token, `signed-in` for a login, else `anonymous`, never why.
pub async fn say_caller(
    axum::extract::State(state): axum::extract::State<crate::server::AppState>,
    req: Request,
    next: Next,
) -> Response {
    if !CALLER_ROUTES.contains(&req.uri().path()) {
        return next.run(req).await;
    }
    let caller = match agent_of(&state.tokens, req.headers()) {
        Some(p) => p.agent_id,
        None if req.extensions().get::<crate::login::Identity>().is_some() => SIGNED_IN.into(),
        None => ANONYMOUS.into(),
    };
    let (mut head, body) = next.run(req).await.into_parts();
    if let Ok(v) = axum::http::HeaderValue::from_str(&caller) {
        head.headers.insert(CALLER_HEADER, v);
    }
    let json = head
        .headers
        .get(axum::http::header::CONTENT_TYPE)
        .is_some_and(|v| v.as_bytes().starts_with(b"application/json"));
    if !json {
        return Response::from_parts(head, body);
    }
    // warte's own answer, already in memory
    let Ok(bytes) = axum::body::to_bytes(body, usize::MAX).await else {
        return axum::response::IntoResponse::into_response(StatusCode::INTERNAL_SERVER_ERROR);
    };
    let Some(rest) = bytes.strip_prefix(b"{") else {
        return Response::from_parts(head, bytes.into());
    };
    let comma = if rest.starts_with(b"}") { "" } else { "," };
    let mut out = format!("{{\"caller\":{}{comma}", serde_json::json!(caller)).into_bytes();
    out.extend_from_slice(rest);
    head.headers.remove(axum::http::header::CONTENT_LENGTH);
    Response::from_parts(head, out.into())
}

/// What the client says when it sent a token and `answer` shows that warte
/// did not take it. An older warte says nothing about the caller.
pub fn not_accepted(sent: bool, answer: &serde_json::Value) -> Option<&'static str> {
    (sent && answer["caller"] == ANONYMOUS).then_some(
        "your token wasn't accepted: this is the answer anyone gets. It may have run out; \
         ask the operator for a new one",
    )
}

/// Whose id a route's request names, which must be the token's agent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Binding {
    /// The request names no agent (the right alone decides).
    None,
    /// The `{id}` segment of the path is an agents row id; the name of that
    /// row must be the token's agent (an unknown id is refused).
    PathId,
    /// The `name` in the JSON body: register mints its own agent ids, so the
    /// identity a caller asks for is the name it registers.
    BodyName,
    /// The `{id}` segment is the token's own agent name, compared exactly.
    /// `agents:any` never lifts it: no token mints a credential for another
    /// agent (REQ-GHTOKEN-001).
    TokenAgent,
}

/// One mutating route and what a token needs to call it.
#[derive(Debug, Clone, Copy)]
pub struct RouteRule {
    pub method: &'static str,
    /// The full path, with `{id}` for the agent segment.
    pub pattern: &'static str,
    pub right: &'static str,
    pub binding: Binding,
}

/// REQ-API-004: every mutating route and the right it needs, in one place.
/// A mutating request that matches no row here is refused (403) even with a
/// valid token, so a route added without a row is closed, not open; the
/// test `every_mutating_route_in_the_router_has_a_right` also fails.
/// The probe routes (`PROBE_OPEN_PATHS`) authenticate themselves and are not here.
pub const MUTATING_ROUTES: [RouteRule; 38] = [
    RouteRule {
        method: "POST",
        pattern: "/api/agents/register",
        right: "agents:register",
        binding: Binding::BodyName,
    },
    RouteRule {
        method: "POST",
        pattern: "/api/agents/{id}/heartbeat",
        right: "agents:heartbeat",
        binding: Binding::PathId,
    },
    RouteRule {
        method: "POST",
        pattern: "/api/agents/{id}/data",
        right: "agents:data",
        binding: Binding::PathId,
    },
    RouteRule {
        method: "POST",
        pattern: "/api/access/grant",
        right: "access:grant",
        binding: Binding::None,
    },
    RouteRule {
        method: "POST",
        pattern: "/api/access/revoke",
        right: "access:revoke",
        binding: Binding::None,
    },
    RouteRule {
        method: "POST",
        pattern: "/api/costs",
        right: "costs:write",
        binding: Binding::None,
    },
    RouteRule {
        method: "POST",
        pattern: "/api/triage/done",
        right: "triage:write",
        binding: Binding::None,
    },
    RouteRule {
        method: "POST",
        pattern: "/api/news/state",
        right: "news:write",
        binding: Binding::None,
    },
    RouteRule {
        method: "POST",
        pattern: "/api/briefing",
        right: "briefing:write",
        binding: Binding::None,
    },
    RouteRule {
        method: "POST",
        pattern: "/api/skill-usage",
        right: "skills:write",
        binding: Binding::None,
    },
    RouteRule {
        method: "POST",
        pattern: "/api/agents/{id}/github-token",
        right: RIGHT_GITHUB_TOKEN,
        binding: Binding::TokenAgent,
    },
    // an agent waits for answers to its own decisions (REQ-DECIDE-011)
    RouteRule {
        method: "POST",
        pattern: "/api/agents/{id}/answers/wait",
        right: "agents:data",
        binding: Binding::TokenAgent,
    },
    // an agent reads and answers its own red runs (REQ-ROUTE-005)
    RouteRule {
        method: "POST",
        pattern: "/api/agents/{id}/inbox",
        right: "agents:data",
        binding: Binding::TokenAgent,
    },
    RouteRule {
        method: "POST",
        pattern: "/api/agents/{id}/inbox/ack",
        right: "agents:data",
        binding: Binding::TokenAgent,
    },
    // a session queues an action for the owner and reads its own
    // (REQ-OWNERACT-001, -009); agents:data is also accepted (ALSO_ACCEPTED)
    RouteRule {
        method: "POST",
        pattern: "/api/agents/{id}/owner-actions",
        right: RIGHT_OWNER_ACTIONS,
        binding: Binding::TokenAgent,
    },
    RouteRule {
        method: "POST",
        pattern: "/api/agents/{id}/owner-actions/list",
        right: RIGHT_OWNER_ACTIONS,
        binding: Binding::TokenAgent,
    },
    // the poster takes its own item back (REQ-OWNERACT-019)
    RouteRule {
        method: "POST",
        pattern: "/api/agents/{id}/owner-actions/withdraw",
        right: RIGHT_OWNER_ACTIONS,
        binding: Binding::TokenAgent,
    },
    // the coordinator records an answer the owner gave in chat (REQ-DECIDE-005)
    RouteRule {
        method: "POST",
        pattern: "/api/agents/{id}/decisions/recorded",
        right: RIGHT_DECISIONS_RECORD,
        binding: Binding::TokenAgent,
    },
    // the briefing: write, propose, ask; every agent reads and answers
    RouteRule {
        method: "POST",
        pattern: "/api/agents/{id}/day-note",
        right: RIGHT_DAY_NOTE,
        binding: Binding::TokenAgent,
    },
    RouteRule {
        method: "POST",
        pattern: "/api/agents/{id}/day-note/goal",
        right: RIGHT_DAY_NOTE,
        binding: Binding::TokenAgent,
    },
    RouteRule {
        method: "POST",
        pattern: "/api/agents/{id}/day-note/ask",
        right: RIGHT_DAY_NOTE,
        binding: Binding::TokenAgent,
    },
    RouteRule {
        method: "POST",
        pattern: "/api/agents/{id}/day-note/read",
        right: "agents:data",
        binding: Binding::TokenAgent,
    },
    RouteRule {
        method: "POST",
        pattern: "/api/agents/{id}/next-release",
        right: "agents:data",
        binding: Binding::TokenAgent,
    },
    RouteRule {
        method: "POST",
        pattern: "/api/agents/{id}/week-answer",
        right: "agents:data",
        binding: Binding::TokenAgent,
    },
    RouteRule {
        method: "POST",
        pattern: "/api/agents/{id}/week-answers/read",
        right: RIGHT_WEEK_ANSWERS,
        binding: Binding::TokenAgent,
    },
    // a session asks warte to re-run its own failed run (REQ-GHTOKEN-009)
    RouteRule {
        method: "POST",
        pattern: "/api/agents/{id}/rerun",
        right: RIGHT_GITHUB_TOKEN,
        binding: Binding::TokenAgent,
    },
    // a session submits a workflow change and reads its own (REQ-WFPUSH-001)
    RouteRule {
        method: "POST",
        pattern: "/api/agents/{id}/workflow-changes",
        right: RIGHT_GITHUB_TOKEN,
        binding: Binding::TokenAgent,
    },
    RouteRule {
        method: "POST",
        pattern: "/api/agents/{id}/workflow-changes/list",
        right: RIGHT_GITHUB_TOKEN,
        binding: Binding::TokenAgent,
    },
    // the push helper claims an approved change, fetches it and reports
    // (REQ-WFPUSH-001); the handler also requires the configured helper agent
    RouteRule {
        method: "POST",
        pattern: "/api/agents/{id}/workflow-push/claim",
        right: RIGHT_PUSH_CLAIM,
        binding: Binding::TokenAgent,
    },
    RouteRule {
        method: "POST",
        pattern: "/api/agents/{id}/workflow-push/bundle",
        right: RIGHT_PUSH_CLAIM,
        binding: Binding::TokenAgent,
    },
    RouteRule {
        method: "POST",
        pattern: "/api/agents/{id}/workflow-push/report",
        right: RIGHT_PUSH_CLAIM,
        binding: Binding::TokenAgent,
    },
    // a producer posting its report (REQ-REPORTS-001, seam pulseengine-warte/reports)
    RouteRule {
        method: "POST",
        pattern: "/api/reports/seam-check",
        right: "reports:write:seam-check",
        binding: Binding::None,
    },
    // the triage agent's verdict on an alert (REQ-ALERT-006)
    RouteRule {
        method: "POST",
        pattern: "/api/alerts/triage/verdict",
        right: RIGHT_ALERT_TRIAGE,
        binding: Binding::None,
    },
    // the adversarial lane runner starts and reports a lane (REQ-LANE-003)
    RouteRule {
        method: "POST",
        pattern: "/api/lanes/{id}/start",
        right: RIGHT_LANES_RUN,
        binding: Binding::None,
    },
    RouteRule {
        method: "POST",
        pattern: "/api/lanes/{id}/report",
        right: RIGHT_LANES_RUN,
        binding: Binding::None,
    },
    // a repository's session lists, accepts and fixes its findings (REQ-LANE-004)
    RouteRule {
        method: "POST",
        pattern: "/api/agents/{id}/findings",
        right: RIGHT_LANES_FINDINGS,
        binding: Binding::TokenAgent,
    },
    RouteRule {
        method: "POST",
        pattern: "/api/agents/{id}/findings/accept",
        right: RIGHT_LANES_FINDINGS,
        binding: Binding::TokenAgent,
    },
    RouteRule {
        method: "POST",
        pattern: "/api/agents/{id}/findings/fixed",
        right: RIGHT_LANES_FINDINGS,
        binding: Binding::TokenAgent,
    },
];

/// The right to exchange an agent token for a GitHub App installation token
/// scoped to the agent's operator-assigned repositories (REQ-GHTOKEN-001).
/// Never a default right.
pub const RIGHT_GITHUB_TOKEN: &str = "github:token";

/// The push helper's right to claim approved workflow changes
/// (REQ-WFPUSH-001). Never a default right; only `[workflow_push]
/// helper_agent` may use it.
pub const RIGHT_PUSH_CLAIM: &str = "push:claim";

/// Is `right` one a token can carry: a route's right or `agents:any`?
pub fn is_known_right(right: &str) -> bool {
    right == RIGHT_ANY_AGENT
        || right == RIGHT_AGENTS_READ
        || right == RIGHT_ARCH_READ
        || MUTATING_ROUTES.iter().any(|r| r.right == right)
}

/// Every right a token can carry, for messages and docs.
pub fn known_rights() -> Vec<&'static str> {
    let mut v: Vec<&str> = MUTATING_ROUTES.iter().map(|r| r.right).collect();
    v.push(RIGHT_AGENTS_READ);
    v.push(RIGHT_ARCH_READ);
    v.push(RIGHT_ANY_AGENT);
    v
}

/// The `{id}` of `path` if it matches `pattern` (percent-decoded), `Some(None)`
/// for a match without one, `None` for no match.
fn match_path(pattern: &str, path: &str) -> Option<Option<String>> {
    let want: Vec<&str> = pattern.split('/').collect();
    let got: Vec<&str> = path.split('/').collect();
    if want.len() != got.len() {
        return None;
    }
    let mut id = None;
    for (w, g) in want.iter().zip(&got) {
        if *w == "{id}" {
            id = Some(pct_decode(g).filter(|d| !d.is_empty())?);
        } else if w != g {
            return None;
        }
    }
    Some(id)
}

/// May this GET, with `[auth]` on, pass on a warte agent token's
/// `agents:read` (REQ-API-005)? Only the token's own agent's row and data,
/// unless it also holds `agents:any`; an unknown id is refused.
fn agent_read_ok<'a>(
    state: &'a crate::server::AppState,
    req: &Request,
) -> impl std::future::Future<Output = bool> + Send + 'a {
    // owned before the await: a request body is not Sync
    let token = req
        .headers()
        .get(AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .filter(|t| t.starts_with("warte1."))
        .map(String::from);
    let path = req.uri().path().to_string();
    async move {
        match token {
            Some(t) => agent_read_allowed(state, &t, &path).await,
            None => false,
        }
    }
}

async fn agent_read_allowed(state: &crate::server::AppState, token: &str, path: &str) -> bool {
    let Some((binding, id)) = AGENT_READ_ROUTES
        .iter()
        .find_map(|(p, b)| match_path(p, path).map(|id| (*b, id)))
    else {
        return false;
    };
    let Ok(p) = state.tokens.verify_token(token) else {
        return false;
    };
    let has = |r: &str| p.rights.iter().any(|x| x == r);
    if !has(RIGHT_AGENTS_READ) {
        return false;
    }
    if binding == Binding::None || has(RIGHT_ANY_AGENT) {
        return true;
    }
    let Some(id) = id else { return false };
    matches!(state.agents.get(&id).await, Ok(Some(a)) if a.name == p.agent_id)
}

/// The rule for a request, and the `{id}` segment (percent-decoded) if the
/// pattern has one. `None` when no row matches.
fn find_rule(method: &str, path: &str) -> Option<(&'static RouteRule, Option<String>)> {
    'rules: for rule in MUTATING_ROUTES.iter().filter(|r| r.method == method) {
        let want: Vec<&str> = rule.pattern.split('/').collect();
        let got: Vec<&str> = path.split('/').collect();
        if want.len() != got.len() {
            continue;
        }
        let mut id = None;
        for (w, g) in want.iter().zip(&got) {
            if *w == "{id}" {
                // An id the router would decode differently than we do is no
                // match: the request is refused, never compared wrongly.
                match pct_decode(g).filter(|d| !d.is_empty()) {
                    Some(d) => id = Some(d),
                    None => continue 'rules,
                }
            } else if w != g {
                continue 'rules;
            }
        }
        return Some((rule, id));
    }
    None
}

/// Percent-decode as the router does before a handler sees a path segment.
fn pct_decode(s: &str) -> Option<String> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' {
            let hex = s.get(i + 1..i + 3)?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// Largest register body the binding check reads (a name and a key).
const REGISTER_BODY_LIMIT: usize = 64 * 1024;

/// May this token call `rule`? `row_name` is the name of the agents row the path
/// names, `body_name` the name register was asked for.
fn authorize(
    info: &AuthInfo,
    rule: &RouteRule,
    row_name: Option<&str>,
    body_name: Option<&str>,
) -> bool {
    let has = |r: &str| info.rights.iter().any(|x| x == r);
    if !rights_for(rule).into_iter().any(has) {
        return false;
    }
    let named = match rule.binding {
        Binding::None => return true,
        Binding::PathId => row_name,
        Binding::BodyName => body_name,
        Binding::TokenAgent => return row_name == Some(info.agent_id.as_str()),
    };
    has(RIGHT_ANY_AGENT) || named == Some(info.agent_id.as_str())
}

/// Longest validity `warte token mint` accepts: one year.
pub const MAX_TOKEN_HOURS: i64 = 24 * 365;

/// Load the 32-byte signing seed from `path`; create it (random, mode 0600,
/// never overwriting) if there is none. A seed that is not 64 hex digits, or
/// that other users can read, is an error that never quotes its contents.
/// Without a stored seed every restart would invalidate every issued token.
pub fn load_or_create_seed(path: &std::path::Path) -> anyhow::Result<[u8; 32]> {
    use anyhow::Context;
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("creating {}", parent.display()))?;
    }
    if !path.exists() {
        let mut seed = [0u8; 32];
        rand::RngCore::fill_bytes(&mut rand::rngs::OsRng, &mut seed);
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut opts, 0o600);
        match opts.open(path) {
            Ok(mut f) => {
                use std::io::Write;
                writeln!(f, "{}", hex::encode(seed))
                    .with_context(|| format!("writing {}", path.display()))?;
            }
            // Another process created it between exists() and open(): read theirs.
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e).with_context(|| format!("creating {}", path.display())),
        }
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(path)?.permissions().mode();
        anyhow::ensure!(
            mode & 0o077 == 0,
            "{} is readable by other users (mode {:o}); chmod 600 it",
            path.display(),
            mode & 0o777
        );
    }
    let text =
        std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    let bytes = hex::decode(text.trim())
        .map_err(|_| anyhow::anyhow!("{} is not 64 hex digits", path.display()))?;
    <[u8; 32]>::try_from(bytes.as_slice())
        .map_err(|_| anyhow::anyhow!("{} is not 64 hex digits", path.display()))
}

/// Mint an agent token from the seed file of `config`, valid `hours`, with
/// the default `AGENT_RIGHTS`.
pub fn mint_agent_token(
    config: &crate::Config,
    agent_id: &str,
    hours: i64,
) -> anyhow::Result<String> {
    mint_agent_token_with(config, agent_id, hours, &[])
}

/// Like `mint_agent_token`, plus `extra` rights (`agents:any`, `costs:write`,
/// ...). A right no route knows is an error: a typo would otherwise mint a
/// token that silently grants nothing.
pub fn mint_agent_token_with(
    config: &crate::Config,
    agent_id: &str,
    hours: i64,
    extra: &[String],
) -> anyhow::Result<String> {
    mint_agent_token_owned(config, agent_id, hours, extra, None)
}

/// [`mint_agent_token_with`], naming the person the agent works for by their
/// login subject (REQ-ATTN-001).
pub fn mint_agent_token_owned(
    config: &crate::Config,
    agent_id: &str,
    hours: i64,
    extra: &[String],
    owner: Option<&str>,
) -> anyhow::Result<String> {
    mint(config, agent_id, hours, extra, owner, true)
}

/// A token carrying exactly `rights`, without the default `AGENT_RIGHTS`
/// (`warte token mint --only`): the push helper's token holds `push:claim`
/// and nothing else (REQ-WFPUSH-001).
pub fn mint_agent_token_only(
    config: &crate::Config,
    agent_id: &str,
    hours: i64,
    rights: &[String],
    owner: Option<&str>,
) -> anyhow::Result<String> {
    anyhow::ensure!(!rights.is_empty(), "--only needs at least one --right");
    mint(config, agent_id, hours, rights, owner, false)
}

fn mint(
    config: &crate::Config,
    agent_id: &str,
    hours: i64,
    extra: &[String],
    owner: Option<&str>,
    defaults: bool,
) -> anyhow::Result<String> {
    anyhow::ensure!(!agent_id.trim().is_empty(), "agent id is empty");
    // the word an answer gives for its caller must mean this agent
    anyhow::ensure!(
        ![ANONYMOUS, SIGNED_IN].contains(&agent_id.to_ascii_lowercase().as_str()),
        "{agent_id:?} is what warte calls a caller without a token; choose another id"
    );
    anyhow::ensure!(
        agent_id.bytes().all(|b| (b' '..=b'~').contains(&b)),
        "an agent id is plain ASCII"
    );
    if let Some(o) = owner {
        anyhow::ensure!(
            !o.is_empty()
                && o.len() <= 200
                && !o.chars().any(|c| c.is_whitespace() || c.is_control()),
            "--owner must be a login subject"
        );
    }
    anyhow::ensure!(
        (1..=MAX_TOKEN_HOURS).contains(&hours),
        "--valid-hours must be between 1 and {MAX_TOKEN_HOURS}"
    );
    for r in extra {
        anyhow::ensure!(
            is_known_right(r),
            "unknown right {r:?}; known rights: {}",
            known_rights().join(", ")
        );
    }
    let mut rights: Vec<String> = if defaults {
        AGENT_RIGHTS.iter().map(|r| r.to_string()).collect()
    } else {
        Vec::new()
    };
    for r in extra {
        if !rights.contains(r) {
            rights.push(r.clone());
        }
    }
    withdraw::wait_past(&withdraw::file(config), agent_id)?;
    let seed = load_or_create_seed(&config.token_seed_file())?;
    TokenManager::from_seed(&seed, hours).issue_token_owned(agent_id, rights, owner)
}

/// Extracted auth info from a request.
#[derive(Debug, Clone)]
pub struct AuthInfo {
    pub agent_id: String,
    pub rights: Vec<String>,
}

/// Authentication middleware for mutating endpoints.
///
/// Extracts the bearer token from the Authorization header and verifies it.
/// On success, inserts AuthInfo into the request extensions.
pub async fn auth_middleware(
    axum::extract::State(state): axum::extract::State<crate::server::AppState>,
    mut req: Request,
    next: Next,
) -> Result<Response, StatusCode> {
    // Only check mutating methods
    let method = req.method().clone();
    if method == axum::http::Method::GET
        || method == axum::http::Method::HEAD
        || method == axum::http::Method::OPTIONS
    {
        // with [auth], reads of personal data need a login (REQ-AUTH-001)
        if let Some(l) = state.login.as_deref() {
            // a wall display's own sign-in opens its page's data and nothing
            // else (REQ-DISPLAY-001); owned before the await
            let display = crate::display::READS
                .contains(&req.uri().path())
                .then(|| crate::login::named_cookie(req.headers(), crate::display::COOKIE))
                .flatten();
            if let Some(c) = display {
                match state.displays.signed_in(&c, crate::hub::now()).await {
                    Ok(true) => {
                        req.extensions_mut().insert(crate::display::Shown);
                        return Ok(next.run(req).await);
                    }
                    Ok(false) => {}
                    // not "signed out": the display would ask for a new code
                    Err(e) => {
                        tracing::warn!("displays not read: {e}");
                        return Err(StatusCode::SERVICE_UNAVAILABLE);
                    }
                }
            }
            if agent_read_ok(&state, &req).await {
                return Ok(next.run(req).await);
            }
            if let Some(r) = crate::login::gate(l, &state.tokens, &mut req).await {
                return Ok(r);
            }
        } else {
            // without [auth], the sensitive reads still need a token (REQ-API-007);
            // owned before the await: a request body is not Sync
            let path = req.uri().path().to_string();
            let token = req
                .headers()
                .get(AUTHORIZATION)
                .and_then(|v| v.to_str().ok())
                .and_then(|v| v.strip_prefix("Bearer "))
                .map(String::from);
            token_read_check(&state, &path, token).await?;
            let by_right = agent_of(&state.tokens, req.headers()).is_some_and(|t| {
                crate::login::SIGNED_IN_OR_RIGHT
                    .iter()
                    .any(|(p, r)| *p == path && t.rights.iter().any(|x| x == r))
            });
            if crate::login::NAMES_ALL.contains(&path.as_str())
                && !by_right
                && !crate::server::api::reviews_allowed(&state)
            {
                return Ok(crate::login::needs_login(&path));
            }
        }
        return Ok(next.run(req).await);
    }

    // The exemptions: probe enrollment authenticates with its one-time
    // token, checked by the handler (DD-PROBE-002). Exact path and method.
    // Signed probe reports authenticate with the enrolled key, checked by the
    // handler (REQ-PROBE-006), and so do renewals (REQ-PROBE-007) and feeds
    // (REQ-TEMPER-002). One list: PROBE_OPEN_PATHS, which the docs test reads.
    if method == axum::http::Method::POST && PROBE_OPEN_PATHS.contains(&req.uri().path()) {
        return Ok(next.run(req).await);
    }
    // A wall display asks to be signed in and collects its cookie with its own
    // key, checked by the handlers (REQ-DISPLAY-001).
    if method == axum::http::Method::POST && crate::display::OPEN_WRITES.contains(&req.uri().path())
    {
        return Ok(next.run(req).await);
    }
    // The attention schedule is written with a login, not a token: the
    // handler checks the session, the origin and the CSRF token (REQ-ATTN-001).
    if LOGIN_WRITES
        .iter()
        .any(|(m, p)| method.as_str() == *m && req.uri().path() == *p)
    {
        return Ok(next.run(req).await);
    }

    // Extract Authorization header
    let auth_header = req
        .headers()
        .get(AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .ok_or(StatusCode::UNAUTHORIZED)?;

    let token = auth_header
        .strip_prefix("Bearer ")
        .ok_or(StatusCode::UNAUTHORIZED)?;

    // Verify token
    let payload = state
        .tokens
        .verify_token(token)
        .map_err(|_| StatusCode::UNAUTHORIZED)?;

    let info = AuthInfo {
        agent_id: payload.agent_id,
        rights: payload.rights,
    };

    // REQ-API-004: the route's right, then the agent binding. A missing
    // right is 403; the 401s above are for a missing or invalid token.
    let path = req.uri().path().to_string();
    let Some((rule, path_id)) = find_rule(method.as_str(), &path) else {
        return Err(StatusCode::FORBIDDEN);
    };
    let mut body_name = None;
    if rule.binding == Binding::BodyName {
        let (parts, body) = req.into_parts();
        let bytes = axum::body::to_bytes(body, REGISTER_BODY_LIMIT)
            .await
            .map_err(|_| StatusCode::PAYLOAD_TOO_LARGE)?;
        #[derive(Deserialize)]
        struct Named {
            name: String,
        }
        // A body with no name cannot register (the handler refuses it), so
        // it is compared as "no name" and, without agents:any, refused here.
        body_name = serde_json::from_slice::<Named>(&bytes).ok().map(|n| n.name);
        req = Request::from_parts(parts, axum::body::Body::from(bytes));
    }
    // The path names the agents row (register assigned the id); the token
    // names the agent by the name it registered under. Resolve one to the
    // other, and skip the lookup for a token the binding does not apply to.
    let mut row_name = None;
    if rule.binding == Binding::TokenAgent {
        row_name = path_id.clone();
    }
    if rule.binding == Binding::PathId && !info.rights.iter().any(|r| r == RIGHT_ANY_AGENT) {
        if let Some(id) = path_id.as_deref() {
            row_name = state
                .agents
                .get(id)
                .await
                .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
                .map(|a| a.name);
        }
    }
    if !authorize(&info, rule, row_name.as_deref(), body_name.as_deref()) {
        return Err(StatusCode::FORBIDDEN);
    }

    // Insert auth info into request extensions
    req.extensions_mut().insert(info);

    Ok(next.run(req).await)
}

/// Base64url encode (no padding).
fn base64url_encode(input: &[u8]) -> String {
    const TABLE: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut output = String::new();
    let mut buffer = 0u32;
    let mut bits = 0;

    for &byte in input {
        buffer = (buffer << 8) | byte as u32;
        bits += 8;
        while bits >= 6 {
            bits -= 6;
            output.push(TABLE[(buffer >> bits) as usize & 0x3F] as char);
        }
    }
    if bits > 0 {
        output.push(TABLE[(buffer << (6 - bits)) as usize & 0x3F] as char);
    }
    output
}

/// Base64url decode (no padding).
fn base64url_decode(input: &str) -> anyhow::Result<Vec<u8>> {
    const TABLE: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut output = Vec::new();
    let mut buffer = 0u32;
    let mut bits = 0;

    for &byte in input.as_bytes() {
        let val = TABLE
            .iter()
            .position(|&t| t == byte)
            .ok_or_else(|| anyhow::anyhow!("invalid base64url"))? as u32;
        buffer = (buffer << 6) | val;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            output.push((buffer >> bits) as u8);
        }
    }
    Ok(output)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_token_issue_and_verify() {
        let tm = TokenManager::new(24);
        let token = tm
            .issue_token("agent-123", vec!["artifacts:download".to_string()])
            .unwrap();
        let payload = tm.verify_token(&token).unwrap();
        assert_eq!(payload.agent_id, "agent-123");
        assert_eq!(payload.rights, vec!["artifacts:download".to_string()]);
    }

    #[test]
    fn test_token_expired() {
        let tm = TokenManager::new(-1); // Already expired
        let token = tm.issue_token("agent-123", vec![]).unwrap();
        assert!(tm.verify_token(&token).is_err());
    }

    #[test]
    fn test_token_invalid_format() {
        let tm = TokenManager::new(24);
        assert!(tm.verify_token("invalid").is_err());
        assert!(tm.verify_token("warte1.invalid.invalid").is_err());
    }

    #[test]
    fn test_token_tampered() {
        let tm = TokenManager::new(24);
        let token = tm.issue_token("agent-123", vec![]).unwrap();
        // Tamper with the payload
        let parts: Vec<&str> = token.split('.').collect();
        let tampered = format!("warte1.{}.{}", base64url_encode(b"tampered"), parts[2]);
        assert!(tm.verify_token(&tampered).is_err());
    }

    #[test]
    fn test_base64url_roundtrip() {
        let input = b"hello warte";
        let encoded = base64url_encode(input);
        let decoded = base64url_decode(&encoded).unwrap();
        assert_eq!(decoded, input);
    }
}
