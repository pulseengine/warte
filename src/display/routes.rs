//! The display's page and the owner's panel (REQ-DISPLAY-001).

use super::{Claim, No, ASK_COOKIE, CODE_S, COOKIE, DAYS};
use crate::dashboard::fleet::esc;
use crate::server::{api::same_origin, AppState};
use crate::timefmt::{html, Fmt};
use axum::extract::{Request, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{Html, IntoResponse, Response};
use axum::Json;

fn text(code: StatusCode, t: &str) -> Response {
    (code, t.to_string()).into_response()
}

fn no(e: No) -> Response {
    match e {
        No::Code => text(
            StatusCode::NOT_FOUND,
            "No display shows this code now. Look at the display: the code changes every 5 minutes.",
        ),
        No::Many => text(
            StatusCode::TOO_MANY_REQUESTS,
            "Too many tries. Wait 5 minutes, then use the code the display shows then.",
        ),
        No::Store => text(StatusCode::INTERNAL_SERVER_ERROR, "database error"),
    }
}

/// `Path` ends at what the cookie is for, so a browser sends it nowhere else.
fn cookie(state: &AppState, name: &str, value: &str, path: &str, max_age: i64) -> Option<String> {
    let base = state.login.as_ref()?.base_path();
    Some(format!(
        "{name}={value}; Path={}{path}; HttpOnly; Secure; SameSite=Strict; Max-Age={max_age}",
        base.trim_end_matches('/')
    ))
}

fn with_cookies(mut r: Response, cookies: &[Option<String>]) -> Response {
    for c in cookies.iter().flatten() {
        if let Ok(v) = c.parse() {
            r.headers_mut().append(header::SET_COOKIE, v);
        }
    }
    r.headers_mut().insert(
        header::CACHE_CONTROL,
        header::HeaderValue::from_static("no-store"),
    );
    r
}

/// The wall display's page: the airport, or how to sign this display in.
pub async fn page() -> Response {
    Html(include_str!("../../templates/display.html")).into_response()
}

fn shown(code: &str) -> String {
    format!("{}-{}", &code[..4], &code[4..])
}

/// A display asks for a code to show.
pub async fn ask(State(state): State<AppState>, req: Request) -> Response {
    if state.login.is_none() {
        return text(StatusCode::NOT_FOUND, "no [auth] configured");
    }
    if !same_origin(req.headers()) {
        return text(StatusCode::FORBIDDEN, "not from this page");
    }
    let peer = req
        .extensions()
        .get::<axum::extract::ConnectInfo<std::net::SocketAddr>>()
        .map(|c| c.0.ip());
    // the last line is the one the proxy next to warte wrote
    let xff = req
        .headers()
        .get_all("x-forwarded-for")
        .iter()
        .next_back()
        .and_then(|v| v.to_str().ok());
    let client = crate::watch::client_of(peer, xff).to_string();
    let from = match crate::watch::address_of(peer, xff) {
        Some(a) if !a.is_loopback() => a.to_string(),
        _ => "an unknown address (warte's own machine, or its proxy names none)".into(),
    };
    let own = crate::login::named_cookie(req.headers(), ASK_COOKIE);
    match state
        .displays
        .ask(&client, &from, own.as_deref(), crate::hub::now())
    {
        Ok((code, key)) => with_cookies(
            Json(serde_json::json!({
                "code": shown(&code),
                "valid_s": CODE_S,
            }))
            .into_response(),
            &[cookie(
                &state,
                ASK_COOKIE,
                &key,
                "/api/display",
                CODE_S + super::COLLECT_S,
            )],
        ),
        Err(e) => no(e),
    }
}

/// The display asks whether the owner said yes: 202 with its code, not yet;
/// 200 with its cookie; 410 when the code is over; 400 without a key.
pub async fn claim(State(state): State<AppState>, headers: HeaderMap) -> Response {
    if !same_origin(&headers) {
        return text(StatusCode::FORBIDDEN, "not from this page");
    }
    let Some(key) = crate::login::named_cookie(&headers, ASK_COOKIE) else {
        return text(StatusCode::BAD_REQUEST, "this browser sent no key");
    };
    match state.displays.claim(&key, crate::hub::now()).await {
        Claim::Waiting(code) => with_cookies(
            (
                StatusCode::ACCEPTED,
                Json(serde_json::json!({"code": shown(&code)})),
            )
                .into_response(),
            &[],
        ),
        Claim::Gone => text(StatusCode::GONE, "ask for a new code"),
        Claim::Store => no(No::Store),
        Claim::SignedIn(c) => with_cookies(
            text(StatusCode::OK, "signed in"),
            &[
                cookie(&state, COOKIE, &c, "/api/airport", DAYS * 86_400),
                cookie(&state, ASK_COOKIE, "", "/api/display", 0),
            ],
        ),
    }
}

/// The owner's session, from this page, with its CSRF token; or the refusal.
#[allow(clippy::result_large_err)]
fn owner(state: &AppState, headers: &HeaderMap) -> Result<crate::login::Identity, Response> {
    let Some((session, who)) = state
        .login
        .as_ref()
        .and_then(|l| l.identity_of(headers, crate::hub::now()))
    else {
        return Err(text(StatusCode::UNAUTHORIZED, "sign in first"));
    };
    let csrf = headers.get("x-warte-csrf").and_then(|v| v.to_str().ok());
    if !same_origin(headers) || csrf != Some(state.tokens.csrf_token(&session).as_str()) {
        return Err(text(StatusCode::FORBIDDEN, "not from this page"));
    }
    if who.role != crate::login::Role::Owner {
        return Err(text(
            StatusCode::FORBIDDEN,
            "only the owner signs displays in",
        ));
    }
    Ok(who)
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Code {
    code: String,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Yes {
    /// From the look at the code: the yes means that device and no other.
    id: String,
    name: String,
}

#[derive(serde::Deserialize)]
#[serde(untagged)]
enum Answer {
    Look(Code),
    Yes(Yes),
}

/// The owner enters a code: first which device shows it, then the yes.
pub async fn confirm(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Response {
    let who = match owner(&state, &headers) {
        Ok(w) => w,
        Err(r) => return r,
    };
    let Ok(a) = serde_json::from_slice::<Answer>(&body) else {
        return text(StatusCode::UNPROCESSABLE_ENTITY, "not a code");
    };
    let now = crate::hub::now();
    let r = match &a {
        Answer::Look(c) => state.displays.look(&c.code, now),
        Answer::Yes(y) => {
            let n = y.name.trim();
            if n.is_empty() || n.chars().count() > 40 || n.chars().any(char::is_control) {
                return text(
                    StatusCode::UNPROCESSABLE_ENTITY,
                    "Give the display a name of up to 40 characters.",
                );
            }
            let r = state.displays.confirm(&y.id, n, &who.name, now);
            if let Ok(l) = &r {
                tracing::info!(user = %who.name, from = %l.from, "display approved");
            }
            r
        }
    };
    match r {
        Ok(l) => Json(serde_json::json!({"id": l.id, "from": l.from, "asked_s": now - l.asked_at}))
            .into_response(),
        Err(e) => no(e),
    }
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Withdraw {
    id: String,
}

/// The owner ends one display's sign-in.
pub async fn withdraw(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Response {
    let who = match owner(&state, &headers) {
        Ok(w) => w,
        Err(r) => return r,
    };
    let Ok(w) = serde_json::from_slice::<Withdraw>(&body) else {
        return text(StatusCode::UNPROCESSABLE_ENTITY, "not a display");
    };
    match state.displays.withdraw(&w.id, crate::hub::now()).await {
        Ok(true) => {
            tracing::info!(user = %who.name, id = %w.id, "display withdrawn");
            StatusCode::NO_CONTENT.into_response()
        }
        Ok(false) => text(StatusCode::NOT_FOUND, "This display is not signed in."),
        Err(e) => {
            tracing::warn!("display not withdrawn: {e}");
            no(No::Store)
        }
    }
}

/// The owner's panel under the airport: the displays, and a code to enter.
pub(crate) async fn panel(state: &AppState, csrf: &str, now: i64) -> String {
    let rows = match state.displays.list(now).await {
        Err(_) => r#"<p class="empty">The displays can't be read right now.</p>"#.to_string(),
        Ok(l) if l.is_empty() => r#"<p class="empty">No display is signed in.</p>"#.to_string(),
        Ok(l) => {
            let rows: String = l
                .iter()
                .map(|d| {
                    let seen = d.last_seen.map_or("not yet".into(), |t| html(t, Fmt::DateTime));
                    format!(
                        r#"<tr><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{seen}</td><td><button type="button" class="btn-small" data-withdraw="{}">Withdraw</button></td></tr>"#,
                        esc(&d.name),
                        esc(&d.address),
                        html(d.created_at, Fmt::DateTime),
                        html(d.expires_at, Fmt::DateTime),
                        esc(&d.id),
                    )
                })
                .collect();
            format!(
                r#"<table class="data-table"><thead><tr><th>Display</th><th>Address</th><th>Signed in</th><th>Ends</th><th>Last seen</th><th></th></tr></thead><tbody>{rows}</tbody></table>"#
            )
        }
    };
    include_str!("../../templates/displays.html")
        .replace("{{CSRF}}", &esc(csrf))
        .replace("{{ROWS}}", &rows)
}

/// One line for My actions from a week before a display's sign-in ends until
/// a week after.
pub(crate) async fn note(state: &AppState, now: i64) -> String {
    let l = match state.displays.ending(now).await {
        Ok(l) => l,
        Err(e) => {
            tracing::warn!("displays not read: {e}");
            return r#"<p class="empty">Whether a display's sign-in ends soon can't be read right now.</p>"#.into();
        }
    };
    l.iter()
        .map(|(name, at)| {
            let (ends, how) = match *at > now {
                true => ("ends", r##"To renew it, withdraw it under <a href="#airport">Airport</a>, then enter the code it shows."##),
                false => ("ended", r##"It shows a code; enter it under <a href="#airport">Airport</a>."##),
            };
            format!(
                r#"<p class="empty">The sign-in of the display <b>{}</b> {ends} {}. {how}</p>"#,
                esc(name),
                html(*at, Fmt::DateTime)
            )
        })
        .collect()
}
