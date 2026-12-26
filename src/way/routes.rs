//! The way page and its files, for the owner role only (REQ-WAY-001).

use super::{report, view};
use crate::login::{Identity, Role};
use crate::server::AppState;
use axum::extract::{Extension, Path, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{Html, IntoResponse, Response};

/// Whom the gate let in (`login::gate`, every route not opened by name is the owner's).
/// Without `[auth]` it names nobody, and the page stays shut.
type Who = Option<Extension<Identity>>;

fn owner(who: &Who) -> bool {
    who.as_ref().is_some_and(|w| w.role == Role::Owner)
}

fn say(text: &str) -> Response {
    Html(format!(
        r#"<div class="overview way"><h2>The way</h2><p class="empty">{text}</p></div>"#
    ))
    .into_response()
}

/// The page `make` draws from the last reports: they, the projects that cannot
/// be read, and the settings.
async fn drawn(
    state: AppState,
    who: Who,
    open: fn(&report::WayConfig) -> bool,
    make: fn(&[report::Report], &[String], &report::WayConfig) -> String,
) -> Response {
    if !owner(&who) {
        return say("Only the owner sees this.");
    }
    let Some(cfg) = state.config.way.clone() else {
        return say("No [way] is configured on this warte.");
    };
    if !open(&cfg) {
        return say("This page is not open yet.");
    }
    let page = tokio::task::spawn_blocking(move || {
        let (mut reports, mut bad) = report::read(&cfg.dir);
        if !cfg.projects.is_empty() {
            let ours = |p: &String| cfg.projects.contains(p);
            reports.retain(|r| ours(&r.project));
            bad.retain(ours);
            for p in &cfg.projects {
                if !bad.contains(p) && !reports.iter().any(|r| &r.project == p) {
                    bad.push(p.clone());
                }
            }
        }
        make(&reports, &bad, &cfg)
    });
    match page.await {
        Ok(html) => Html(html).into_response(),
        Err(_) => say("The page could not be made; the log says why."),
    }
}

/// HTMX partial: the way to the goal.
pub async fn partial(State(state): State<AppState>, who: Who) -> Response {
    let open = |cfg: &report::WayConfig| cfg.open;
    drawn(state, who, open, |reports, bad, cfg| {
        view::page(reports, bad, &cfg.note, chrono::Utc::now(), &|sha| {
            report::file(&cfg.dir, sha).is_some()
        })
    })
    .await
}

/// HTMX partial: what each project plans next (REQ-RELEASES-001).
pub async fn releases(State(state): State<AppState>, who: Who) -> Response {
    let open = |cfg: &report::WayConfig| cfg.releases_open;
    drawn(state, who, open, |reports, bad, cfg| {
        super::releases::page(reports, bad, &cfg.note, chrono::Utc::now())
    })
    .await
}

/// `bytes=a-b`, `bytes=a-` or `bytes=-n` within `len`, both ends included.
fn range(h: &str, len: usize) -> Option<(usize, usize)> {
    let (a, b) = h.strip_prefix("bytes=")?.split_once('-')?;
    let last = len.checked_sub(1)?;
    let (from, to) = match (a, b) {
        ("", n) => (len.saturating_sub(n.parse().ok().filter(|n| *n > 0)?), last),
        (a, "") => (a.parse().ok()?, last),
        (a, b) => (a.parse().ok()?, b.parse::<usize>().ok()?.min(last)),
    };
    (from <= to && from < len).then_some((from, to))
}

/// A recorded file by its checksum. Safari plays a video only in parts.
pub async fn file(
    State(state): State<AppState>,
    Path(sha256): Path<String>,
    who: Who,
    headers: HeaderMap,
) -> Response {
    if !owner(&who) {
        return (StatusCode::FORBIDDEN, "Only the owner sees this.").into_response();
    }
    let Some(cfg) = state.config.way.clone().filter(|w| w.open) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let read = tokio::task::spawn_blocking(move || report::file(&cfg.dir, &sha256));
    let Ok(Some((bytes, kind))) = read.await else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let common = [
        (header::CONTENT_TYPE, kind),
        (header::CACHE_CONTROL, "private, max-age=3600"),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        (header::ACCEPT_RANGES, "bytes"),
    ];
    let Some(asked) = headers.get(header::RANGE).and_then(|v| v.to_str().ok()) else {
        return (common, bytes).into_response();
    };
    match range(asked, bytes.len()) {
        Some((a, b)) => (
            StatusCode::PARTIAL_CONTENT,
            common,
            [(
                header::CONTENT_RANGE,
                format!("bytes {a}-{b}/{}", bytes.len()),
            )],
            bytes[a..=b].to_vec(),
        )
            .into_response(),
        None => (
            StatusCode::RANGE_NOT_SATISFIABLE,
            [(header::CONTENT_RANGE, format!("bytes */{}", bytes.len()))],
        )
            .into_response(),
    }
}

#[cfg(test)]
mod tests {
    use super::range;

    // rivet: verifies REQ-WAY-003
    #[test]
    fn a_part_of_a_file_stays_inside_it() {
        for (h, want) in [
            ("bytes=0-1", Some((0, 1))),
            ("bytes=2-", Some((2, 9))),
            ("bytes=-3", Some((7, 9))),
            ("bytes=-99", Some((0, 9))),
            ("bytes=5-99", Some((5, 9))),
            ("bytes=10-", None),
            ("bytes=5-4", None),
            ("bytes=-0", None),
            ("bytes=0-1,3-4", None),
            ("0-1", None),
        ] {
            assert_eq!(range(h, 10), want, "{h}");
        }
        assert_eq!(range("bytes=0-", 0), None);
    }
}
