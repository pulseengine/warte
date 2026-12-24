//! The routes of the day note and the week answers (REQ-DAYNOTE-001..003).

use super::{Answers, GoalIn, NoteIn, OwnerIn};
use crate::names::Names;
use crate::server::AppState;
use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{Html, IntoResponse, Response};
use axum::Json;
use serde_json::json;

fn no(code: StatusCode, why: &str) -> Response {
    (code, why.to_string()).into_response()
}

fn db(e: sqlx::Error) -> Response {
    tracing::error!("day note: {e}");
    no(StatusCode::INTERNAL_SERVER_ERROR, "database error")
}

fn parse<T: serde::de::DeserializeOwned>(body: &Bytes) -> Result<T, Box<Response>> {
    serde_json::from_slice(body)
        .map_err(|e| Box::new(no(StatusCode::UNPROCESSABLE_ENTITY, &format!("body: {e}"))))
}

fn stored(version: i64, status: &str) -> Response {
    (
        StatusCode::CREATED,
        Json(json!({"version": version, "status": status})),
    )
        .into_response()
}

fn without_ok(state: &AppState) -> bool {
    state.config.day_note.without_ok
}

/// The agents that gave a sign of life in the last 7 days and whose last one
/// was not the end of a session, by name. warte's own alerts cannot answer.
/// Err is the answer when the list cannot be read or nobody is on it: a round
/// that asks nobody would close the one before it.
async fn alive(
    state: &AppState,
    now: i64,
) -> Result<std::collections::BTreeSet<String>, Box<Response>> {
    let bad = |e: String| {
        tracing::error!("day note: {e}");
        Box::new(no(StatusCode::INTERNAL_SERVER_ERROR, "database error"))
    };
    let list = state.agents.list().await.map_err(|e| bad(e.to_string()))?;
    let ended: Vec<String> =
        sqlx::query_scalar("SELECT id FROM agents WHERE heartbeat_status = 'ended'")
            .fetch_all(state.db.pool())
            .await
            .map_err(|e| bad(e.to_string()))?;
    let names: std::collections::BTreeSet<String> = list
        .into_iter()
        .filter(|a| {
            a.last_heartbeat
                .is_some_and(|t| now - t.timestamp() <= super::ALIVE_S)
                && a.name != crate::alerts::AGENT
                && !ended.contains(&a.id)
        })
        .map(|a| a.name)
        .collect();
    if names.is_empty() {
        return Err(Box::new(no(
            StatusCode::CONFLICT,
            "no agent with a running session gave a sign of life in the last 7 days, so nobody was asked",
        )));
    }
    Ok(names)
}

/// An agent holding `day_note:write` writes the daily lines. They wait for
/// the owner unless `[day_note] without_ok` is on.
pub async fn write(
    State(state): State<AppState>,
    Path(name): Path<String>,
    body: Bytes,
) -> Response {
    let (lines, h) = match parse::<NoteIn>(&body) {
        Ok(n) => match n.check() {
            Ok(x) => x,
            Err(e) => return no(StatusCode::UNPROCESSABLE_ENTITY, &e),
        },
        Err(r) => return *r,
    };
    let out = without_ok(&state);
    match super::add_note(
        state.db.pool(),
        Some(&name),
        &lines,
        h,
        out,
        crate::hub::now(),
    )
    .await
    {
        Ok(Some(v)) if out => stored(v, "sent"),
        Ok(Some(v)) => stored(v, "waits for the owner"),
        Ok(None) => too_many("notes"),
        Err(e) => db(e),
    }
}

fn too_many(what: &str) -> Response {
    no(
        StatusCode::TOO_MANY_REQUESTS,
        &format!("at most {} {what} a day", super::WRITES_MAX),
    )
}

/// An agent holding `day_note:write` proposes a goal. Only the owner's
/// sign-in confirms it, whatever the setting says.
pub async fn propose(
    State(state): State<AppState>,
    Path(name): Path<String>,
    body: Bytes,
) -> Response {
    let text = match parse::<GoalIn>(&body) {
        Ok(g) => match super::goal_text(&g.text) {
            Ok(t) => t,
            Err(e) => return no(StatusCode::UNPROCESSABLE_ENTITY, &e),
        },
        Err(r) => return *r,
    };
    match super::add_goal(state.db.pool(), Some(&name), &text, crate::hub::now()).await {
        Ok(Some(v)) => stored(v, "waits for the owner"),
        Ok(None) => too_many("goals"),
        Err(e) => db(e),
    }
}

/// An agent asks the weekly questions, if the setting lets it.
pub async fn ask(State(state): State<AppState>, Path(name): Path<String>) -> Response {
    if !without_ok(&state) {
        return no(
            StatusCode::CONFLICT,
            "nothing goes out without the owner's OK: the owner asks from the Briefing page",
        );
    }
    let now = crate::hub::now();
    let asked = match alive(&state, now).await {
        Ok(a) => a,
        Err(r) => return *r,
    };
    match super::ask(state.db.pool(), Some(&name), &asked, now).await {
        Ok(Some(r)) => stored(r, "asked"),
        Ok(None) => no(StatusCode::CONFLICT, super::ASKED),
        Err(e) => db(e),
    }
}

#[derive(Default, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct ReadIn {
    #[serde(default)]
    goal_seen: Option<i64>,
}

/// What the token's agent reads at session start. With `goal_seen` it says
/// that it printed that goal; only then does the goal count as read.
pub async fn read(
    State(state): State<AppState>,
    names: Names,
    Path(name): Path<String>,
    body: Bytes,
) -> Response {
    let req = match (body.is_empty(), parse::<ReadIn>(&body)) {
        (true, _) => ReadIn::default(),
        (_, Ok(r)) => r,
        (_, Err(r)) => return *r,
    };
    let (pool, now) = (state.db.pool(), crate::hub::now());
    if let Some(v) = req.goal_seen {
        return match super::current_goal(pool).await {
            Ok(Some(g)) if g.version == v => {
                match super::collect::seen(pool, &name, v, now).await {
                    Ok(()) => stored(v, "read"),
                    Err(e) => db(e),
                }
            }
            Ok(_) => no(StatusCode::CONFLICT, "this goal is not in force"),
            Err(e) => db(e),
        };
    }
    match super::today(pool, &name, &names, now).await {
        Ok(t) => ([(header::CACHE_CONTROL, "no-store")], Json(t)).into_response(),
        Err(e) => db(e),
    }
}

/// An agent reports its next release, as rivet counts it.
pub async fn next_release(
    State(state): State<AppState>,
    Path(name): Path<String>,
    body: Bytes,
) -> Response {
    let r = match parse::<super::collect::ReleaseIn>(&body).map(|r| r.check()) {
        Ok(Ok(r)) => r,
        Ok(Err(e)) => return no(StatusCode::UNPROCESSABLE_ENTITY, &e),
        Err(r) => return *r,
    };
    match super::collect::report(state.db.pool(), &name, &r, crate::hub::now()).await {
        Ok(true) => (StatusCode::CREATED, Json(json!({"status": "recorded"}))).into_response(),
        Ok(false) => no(
            StatusCode::TOO_MANY_REQUESTS,
            &format!("at most {} changes a day", super::collect::REPORTS_MAX),
        ),
        Err(e) => db(e),
    }
}

/// An agent that was asked answers; answering again adds a version.
pub async fn answer(
    State(state): State<AppState>,
    Path(name): Path<String>,
    body: Bytes,
) -> Response {
    let a = match parse::<Answers>(&body) {
        Ok(a) => a,
        Err(r) => return *r,
    };
    if let Err(e) = a.check() {
        return no(StatusCode::UNPROCESSABLE_ENTITY, &e);
    }
    let now = crate::hub::now();
    let round = match super::open_round(state.db.pool(), now).await {
        Ok(Some(r)) => r,
        Ok(None) => return no(StatusCode::CONFLICT, "no weekly questions are open"),
        Err(e) => return db(e),
    };
    if !round.asked.contains(&name) {
        return no(StatusCode::CONFLICT, "this agent was not asked this week");
    }
    match super::add_answers(state.db.pool(), round.round, &name, &a, now).await {
        Ok(Some(v)) => stored(v, "answered"),
        Ok(None) => no(
            StatusCode::CONFLICT,
            &format!("at most {} versions a week", super::ANSWERS_MAX),
        ),
        Err(e) => db(e),
    }
}

/// Every agent's goal, next release and answer state, and the newest round
/// with each agent's newest answers, for the one agent the operator gave
/// `week_answers:read`.
pub async fn read_answers(State(state): State<AppState>, Path(name): Path<String>) -> Response {
    let pool = state.db.pool();
    let round = match super::rounds(pool, i64::MAX, 1).await {
        Ok(v) => v.into_iter().next(),
        Err(e) => return db(e),
    };
    let agents = match super::collect::rows(pool, crate::hub::now()).await {
        Ok(v) => v,
        Err(e) => return db(e),
    };
    let given = match &round {
        Some(r) => match super::answers(pool, r.round).await {
            Ok(a) => a,
            Err(e) => return db(e),
        },
        None => vec![],
    };
    let mut seen = std::collections::BTreeSet::new();
    let answers: Vec<serde_json::Value> = given
        .into_iter()
        .filter(|(agent, ..)| seen.insert(agent.clone()))
        .map(|(agent, a, at)| {
            json!({"agent": agent, "at": at, "closer": a.closer, "next": a.next,
                "stop": a.stop, "wrong": a.wrong})
        })
        .collect();
    tracing::info!(agent = %name, round = round.as_ref().map(|r| r.round), "week answers read");
    (
        [(header::CACHE_CONTROL, "no-store")],
        Json(json!({"schema_version": 1, "agents": agents,
            "round": round.as_ref().map(|r| r.round),
            "asked_at": round.as_ref().map(|r| r.at),
            "asked": round.map(|r| r.asked).unwrap_or_default(), "answers": answers})),
    )
        .into_response()
}

/// The owner writes, confirms, refuses or asks, from the signed-in page.
pub async fn owner(State(state): State<AppState>, headers: HeaderMap, body: Bytes) -> Response {
    let who = match crate::server::api::owner_session(&state, &headers) {
        Ok(w) => w,
        Err(r) => return *r,
    };
    let req = match parse::<OwnerIn>(&body) {
        Ok(r) => r,
        Err(r) => return *r,
    };
    let (pool, now) = (state.db.pool(), crate::hub::now());
    let done = match req {
        OwnerIn::Note { lines, valid_h } => match (NoteIn { lines, valid_h }).check() {
            // no limit for the owner, so there always is a version
            Ok((lines, h)) => super::add_note(pool, None, &lines, h, false, now)
                .await
                .map(Option::unwrap_or_default),
            Err(e) => return no(StatusCode::UNPROCESSABLE_ENTITY, &e),
        },
        OwnerIn::Goal { text } => match super::goal_text(&text) {
            Ok(t) => super::add_goal(pool, None, &t, now)
                .await
                .map(Option::unwrap_or_default),
            Err(e) => return no(StatusCode::UNPROCESSABLE_ENTITY, &e),
        },
        OwnerIn::Verdict {
            subject,
            version,
            ok,
        } => match super::decide(pool, &subject, version, ok, now).await {
            Ok(true) => Ok(version),
            Ok(false) => {
                return no(
                    StatusCode::CONFLICT,
                    "this version no longer waits: reload the page",
                )
            }
            Err(e) => Err(e),
        },
        OwnerIn::Ask {} => match alive(&state, now).await {
            Ok(a) => match super::ask(pool, None, &a, now).await {
                Ok(Some(r)) => Ok(r),
                Ok(None) => return no(StatusCode::CONFLICT, super::ASKED),
                Err(e) => Err(e),
            },
            Err(r) => return *r,
        },
    };
    match done {
        Ok(v) => {
            tracing::info!(user = %who, version = v, "briefing changed by the owner");
            StatusCode::NO_CONTENT.into_response()
        }
        Err(e) => db(e),
    }
}

/// The names of agents and of their repositories that are not on the public
/// list, in lower case. Without a list no name is on it; None when the agents
/// could not be read.
async fn off_list(state: &AppState, now: i64) -> Option<std::collections::BTreeSet<String>> {
    let list = match &state.names {
        Some(p) => p.names(now),
        None => Names::none_of(state.config.hub.as_ref().map_or("", |h| &h.org)),
    };
    let agents = match state.agents.list().await {
        Ok(a) => a,
        Err(e) => {
            tracing::warn!(%e, "agents not read: the names in a briefing are not checked");
            return None;
        }
    };
    let off = agents
        .iter()
        .filter(|a| a.name != crate::alerts::AGENT)
        .flat_map(|a| {
            let repo = a.repo.as_deref().and_then(|r| r.rsplit('/').next());
            [Some(a.name.as_str()), repo]
        })
        .flatten()
        .filter(|n| !list.shows(n))
        .map(str::to_ascii_lowercase)
        .collect();
    Some(off)
}

/// The Briefing page: the goal, the note, what waits, the answers and the
/// buttons. The login gate lets the owner role alone through; what waits
/// checks that role again.
pub async fn partial(
    State(state): State<AppState>,
    names: Names,
    headers: HeaderMap,
    axum::extract::Query(q): axum::extract::Query<std::collections::HashMap<String, String>>,
) -> Response {
    let now = crate::hub::now();
    let Some((session, who)) = state
        .login
        .as_ref()
        .and_then(|l| l.identity_of(&headers, now))
    else {
        return Html(r#"<div class="overview"><h2>Briefing</h2><p class="empty">The briefing needs a login: configure <code>[auth]</code> and sign in.</p></div>"#).into_response();
    };
    let csrf = (who.role == crate::login::Role::Owner).then(|| state.tokens.csrf_token(&session));
    let back = |k: &str| q.get(k).and_then(|v| v.parse().ok()).unwrap_or(i64::MAX);
    let before = (back("notes"), back("goals"), back("weeks"));
    let owner = csrf.is_some();
    match super::page::load(state.db.pool(), csrf, before, without_ok(&state), now).await {
        Ok(mut p) => {
            p.authors = match super::Authors::load(state.db.pool(), names).await {
                Ok(a) => a,
                Err(e) => return db(e),
            };
            if owner {
                p.off_list = off_list(&state, now).await;
            }
            (
                [(header::CACHE_CONTROL, "no-store")],
                Html(super::page::html(&p)),
            )
                .into_response()
        }
        Err(e) => db(e),
    }
}
