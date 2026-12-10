//! The 4-week kill criteria (REQ-LANE-007, owner 2026-12-09). Once 4 weeks
//! have passed since the first lane ended, warte posts one owner decision
//! when the lanes find too little or too much noise:
//!
//! - accepted findings are fewer than 1 per 10 lanes that ended done or
//!   capped, across the fleet;
//! - rejected findings are more than 70% of the decided ones (accepted +
//!   rejected).
//!
//! The numbers are a rolling 4 weeks (owner 2026-12-10): lanes that ended,
//! and findings accepted or rejected, in the 4 weeks before the check. Each
//! 4-week window since the first lane ended is posted at most once. The decision carries
//! the numbers only, never a finding's text.

use serde_json::{json, Value};

/// The agent the decision is posted under.
pub const AGENT: &str = "warte-lanes";

/// 4 weeks, in seconds.
pub const WINDOW_S: i64 = 28 * 86_400;

/// The fleet's lane numbers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Totals {
    /// Lanes that ended done or capped in the last 4 weeks.
    pub lanes: i64,
    /// Findings accepted in the last 4 weeks (and not rejected since).
    pub accepted: i64,
    /// Findings rejected as noise in the last 4 weeks.
    pub rejected: i64,
    /// When the first lane ended, in any state: the clock's start.
    pub first_end: Option<i64>,
}

/// The 4-week window `now` is in (1 for the first full 4 weeks after the
/// first lane ended, then 2, ...) and what tripped, or None: too early or
/// nothing tripped.
pub fn flag(t: &Totals, now: i64) -> Option<(i64, Vec<String>)> {
    let first = t.first_end?;
    let window = (now - first) / WINDOW_S;
    if window < 1 {
        return None;
    }
    let mut why = vec![];
    // fewer than 1 accepted per 10 lanes: accepted / lanes < 1/10
    if t.lanes > 0 && t.accepted * 10 < t.lanes {
        why.push(format!(
            "{} accepted findings in {} lanes that ended done or capped: fewer than 1 per 10",
            t.accepted, t.lanes
        ));
    }
    let decided = t.accepted + t.rejected;
    // rejected / decided > 70%
    if decided > 0 && t.rejected * 10 > decided * 7 {
        why.push(format!(
            "{} of {} decided findings rejected ({}%): more than 70%",
            t.rejected,
            decided,
            t.rejected * 100 / decided
        ));
    }
    (!why.is_empty()).then_some((window, why))
}

/// The owner decision for a tripped window (notice.v1, needs-decision).
pub fn notice(window: i64, t: &Totals, why: &[String], now: i64) -> Value {
    let at = chrono::DateTime::from_timestamp(now, 0)
        .unwrap_or_default()
        .to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    json!({
        "schema_version": 2,
        "id": format!("warte-lanes-kill-{window}"),
        "kind": "needs-decision",
        "status": "open",
        "revision": 1,
        "created_at": at,
        "agent": AGENT,
        "flow": "adversarial-lanes",
        "title": "Adversarial lanes: the 4-week kill criteria tripped",
        "question": "Keep the adversarial lanes, change them, or stop them?",
        "body": format!(
            "{}. Fleet numbers for the last 4 weeks: {} lanes ended done or capped, {} findings accepted, {} rejected. Window {} (each 4 weeks since the first lane ended).",
            why.join("; "),
            t.lanes, t.accepted, t.rejected, window
        ),
        "options": [
            {"id": "keep", "label": "Keep the lanes as they are",
             "description": "Nothing changes; the next window is checked again.",
             "pros": ["more data before deciding"],
             "cons": ["the spend continues while the numbers stay low"]},
            {"id": "change", "label": "Change the lanes (model, prompt or cadence)",
             "description": "Adjust [lanes] or the runner, then watch the next window.",
             "pros": ["keeps the release hold"],
             "cons": ["needs work before the numbers can move"]},
            {"id": "stop", "label": "Stop the lanes",
             "description": "Remove [lanes] from the config; releases no longer wait on findings.",
             "pros": ["no more lane spend"],
             "cons": ["no adversarial review before a release"]}
        ],
        "tags": ["adversarial-lanes", "kill-criteria"],
    })
}

/// Post the decision once for the current window when it trips.
pub async fn check(state: &crate::server::AppState, store: &super::store::Store, now: i64) {
    let Some(t) = store.totals(now - WINDOW_S).await else {
        return;
    };
    let Some((window, why)) = flag(&t, now) else {
        return;
    };
    if !store.claim_kill_window(window, now).await {
        return;
    }
    let n = notice(window, &t, &why, now);
    match post(state, &n).await {
        Ok(()) => tracing::info!(window, "lanes: kill criteria tripped; decision posted"),
        Err(e) => tracing::warn!(error = %e, window, "lanes: kill decision not posted"),
    }
}

async fn post(state: &crate::server::AppState, n: &Value) -> anyhow::Result<()> {
    let agent = match state
        .agents
        .list()
        .await?
        .into_iter()
        .find(|a| a.name == AGENT)
    {
        Some(a) => a.id,
        None => {
            state
                .agents
                .register(crate::agent::RegisterRequest {
                    name: AGENT.into(),
                    repo: None,
                    identity_type: "notice".into(),
                    public_key: String::new(),
                })
                .await?
                .agent_id
        }
    };
    sqlx::query(
        "INSERT INTO agent_data (id, agent_id, data_type, content, captured_at, instance_id) VALUES (?, ?, ?, ?, ?, ?)",
    )
    .bind(uuid::Uuid::now_v7().to_string())
    .bind(agent)
    .bind("notice.v1")
    .bind(serde_json::to_string(n)?)
    .bind(chrono::Utc::now().to_rfc3339())
    .bind(state.config.instance_id())
    .execute(state.db.pool())
    .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const DAY: i64 = 86_400;

    // rivet: verifies REQ-LANE-007
    #[test]
    fn nothing_before_four_weeks_and_each_criterion_at_its_edge() {
        let t = Totals {
            lanes: 20,
            accepted: 1,
            rejected: 0,
            first_end: Some(0),
        };
        // 27 days: too early, whatever the numbers
        assert_eq!(flag(&t, 27 * DAY), None);
        // 28 days: window 1; 1 accepted in 20 lanes trips
        let (w, why) = flag(&t, 28 * DAY).unwrap();
        assert_eq!((w, why.len()), (1, 1));
        assert!(
            why[0].contains("1 accepted findings in 20 lanes"),
            "{why:?}"
        );
        // exactly 1 per 10 does not trip
        let even = Totals { accepted: 2, ..t };
        assert_eq!(flag(&even, 30 * DAY), None);
        // 7 of 10 rejected is not more than 70%; 8 of 11 is
        let seven = Totals {
            lanes: 10,
            accepted: 3,
            rejected: 7,
            first_end: Some(0),
        };
        assert_eq!(flag(&seven, 30 * DAY), None);
        let eight = Totals {
            rejected: 8,
            ..seven
        };
        let (_, why) = flag(&eight, 30 * DAY).unwrap();
        assert!(
            why[0].contains("8 of 11 decided findings rejected (72%)"),
            "{why:?}"
        );
        // both, and the window counts on
        let both = Totals {
            lanes: 40,
            accepted: 1,
            rejected: 9,
            first_end: Some(0),
        };
        let (w, why) = flag(&both, 57 * DAY).unwrap();
        assert_eq!((w, why.len()), (2, 2));
        // no lane ended yet
        assert_eq!(flag(&Totals::default(), 400 * DAY), None);
    }

    // rivet: verifies REQ-LANE-007
    #[test]
    fn the_decision_names_the_numbers_and_its_window() {
        let t = Totals {
            lanes: 20,
            accepted: 1,
            rejected: 0,
            first_end: Some(0),
        };
        let (w, why) = flag(&t, 28 * DAY).unwrap();
        let n = notice(w, &t, &why, 28 * DAY);
        assert_eq!(n["id"], "warte-lanes-kill-1");
        assert_eq!(n["kind"], "needs-decision");
        assert_eq!(n["options"].as_array().unwrap().len(), 3);
        let body = n["body"].as_str().unwrap();
        assert!(
            body.contains("20 lanes ended done or capped, 1 findings accepted, 0 rejected"),
            "{body}"
        );
    }
}
