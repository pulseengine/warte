//! Picked-up marks (REQ-OWNERACT-024): warte records when the posting
//! agent's own token reads an answer to its decision or the resolution of
//! its owner action, and shows it under Answered and Recently closed. Only
//! what warte sees itself: whether the agent acted on it is not known here.

use crate::server::AppState;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

/// The agent_data kind, on the posting agent's row. Written only here:
/// `POST /api/agents/{id}/data` refuses it.
pub const KIND: &str = "picked-up.v1";

/// An answer to a decision (keyed by notice id and revision).
pub const ANSWER: &str = "answer";
/// An owner action's resolution (keyed by item id).
pub const OWNER_ACTION: &str = "owner-action";

/// Without a pickup for this long after the answer, the mark turns amber.
pub const LATE_S: i64 = 24 * 3600;

/// One item read: (kind, id, revision).
pub type Read<'a> = (&'a str, String, Option<u64>);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Pickup {
    pub schema_version: u32,
    pub kind: String,
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revision: Option<u64>,
    pub at: String,
}

/// The lookup key of one item: kind, id and revision.
pub fn key(kind: &str, id: &str, revision: Option<u64>) -> String {
    match revision {
        Some(r) => format!("{kind}\u{1f}{id}\u{1f}{r}"),
        None => format!("{kind}\u{1f}{id}"),
    }
}

/// Every pickup: (agents row, key) → when, in epoch seconds; the first wins.
pub async fn all(state: &AppState) -> Result<BTreeMap<(String, String), i64>, sqlx::Error> {
    let rows: Vec<(String, String)> = sqlx::query_as(
        "SELECT agent_id, content FROM agent_data WHERE data_type = ? ORDER BY captured_at ASC LIMIT 20000",
    )
    .bind(KIND)
    .fetch_all(state.db.pool())
    .await?;
    let mut out = BTreeMap::new();
    for (a, c) in rows {
        let Ok(p) = serde_json::from_str::<Pickup>(&c) else {
            continue;
        };
        let Some(t) = chrono::DateTime::parse_from_rfc3339(&p.at)
            .ok()
            .map(|t| t.timestamp())
        else {
            continue;
        };
        out.entry((a, key(&p.kind, &p.id, p.revision))).or_insert(t);
    }
    Ok(out)
}

/// Record that `agent_row`'s own token read these items, once each.
/// `items` are (kind, id, revision). The caller has checked the token.
pub async fn record(state: &AppState, agent_row: &str, items: &[(&str, String, Option<u64>)]) {
    if items.is_empty() {
        return;
    }
    // unread: they are stored again, and the first of each counts
    let have: BTreeSet<String> = sqlx::query_as::<_, (String,)>(
        "SELECT content FROM agent_data WHERE agent_id = ? AND data_type = ? LIMIT 20000",
    )
    .bind(agent_row)
    .bind(KIND)
    .fetch_all(state.db.pool())
    .await
    .unwrap_or_default()
    .into_iter()
    .filter_map(|(c,)| serde_json::from_str::<Pickup>(&c).ok())
    .map(|p| key(&p.kind, &p.id, p.revision))
    .collect();
    let now = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    let mut done = BTreeSet::new();
    for (kind, id, rev) in items {
        let k = key(kind, id, *rev);
        if have.contains(&k) || !done.insert(k) {
            continue;
        }
        let p = Pickup {
            schema_version: 1,
            kind: (*kind).to_string(),
            id: id.clone(),
            revision: *rev,
            at: now.clone(),
        };
        let v = serde_json::to_value(&p).unwrap_or(Value::Null);
        super::resolve::put(state, agent_row, KIND, &v).await;
    }
}

/// The answers and resolutions in rows an agent read through
/// `GET /api/agents/{id}/data`: (kind, id, revision) for each.
pub fn read_items(rows: &[(String, String)]) -> Vec<(&'static str, String, Option<u64>)> {
    rows.iter()
        .filter_map(|(dt, content)| {
            let v: Value = serde_json::from_str(content).ok()?;
            match dt.as_str() {
                "answer.v1" => Some((
                    ANSWER,
                    v["notice_id"].as_str()?.to_string(),
                    Some(v["revision"].as_u64()?),
                )),
                super::DONE_KIND => Some((OWNER_ACTION, v["id"].as_str()?.to_string(), None)),
                _ => None,
            }
        })
        .collect()
}

/// The mark under Answered and Recently closed: picked up and when, or not
/// yet with the agent's last sign of life, amber once [`LATE_S`] passed
/// since `since` (the answer or resolution).
pub fn mark_html(picked: Option<i64>, since: i64, last_seen: Option<i64>, now: i64) -> String {
    match picked {
        Some(t) => format!(
            r#"<span class="pickup ok">picked up {}</span>"#,
            crate::timefmt::ago_html(t, now)
        ),
        None => {
            let seen = match last_seen {
                Some(t) => format!("agent last seen {}", crate::decisions::rel_ago(t, now)),
                None => "agent not seen".to_string(),
            };
            let late = now - since > LATE_S;
            format!(
                r#"<span class="pickup{}">not picked up yet · {seen}</span>"#,
                if late { " late" } else { "" }
            )
        }
    }
}
