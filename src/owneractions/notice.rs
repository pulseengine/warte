//! "N owner actions ready" (REQ-OWNERACT-008): at most one ntfy message per
//! decision window of the owner's attention schedule, when items became
//! ready since the last notice. Outside a window nothing is sent, unless an
//! item of an always-open kind became ready. The message carries the number
//! only: no command, repository or title. Each sent window is recorded, so it
//! is never sent twice. Without `[notify]` or a schedule nothing is sent.

use super::{DoneWhen, Item, READY};
use crate::server::AppState;
use std::collections::BTreeSet;

/// The text of the notice: the number only.
pub fn text(n: usize) -> String {
    if n == 1 {
        "1 owner action ready".into()
    } else {
        format!("{n} owner actions ready")
    }
}

/// The key to record and send under, or None to send nothing. `window` is
/// the start of the window now is in; `sent` says whether a key was already
/// recorded; `fresh` counts items that became ready since the last notice,
/// `urgent` whether one of them is of an always-open kind. Outside a window
/// the key is `now`, so the next notice still counts from it.
pub fn decide(
    window: Option<i64>,
    sent: impl Fn(i64) -> bool,
    fresh: usize,
    urgent: bool,
    now: i64,
) -> Option<i64> {
    if fresh == 0 {
        return None;
    }
    match window {
        Some(w) => (!sent(w)).then_some(w),
        None => (urgent && !sent(now)).then_some(now),
    }
}

/// The kinds of an item, for the always-open rule as the decisions and the
/// glance apply it: its action, and `red-main` when its done_when names a
/// red default-branch run.
pub fn kinds(i: &Item, red_runs: &BTreeSet<(String, u64)>) -> Vec<String> {
    let mut k = vec![i.action.action.as_str().to_string()];
    if let DoneWhen::RunSuccess { repo, run } = &i.done_when {
        let name = repo.rsplit('/').next().unwrap_or(repo).to_ascii_lowercase();
        if red_runs.contains(&(name, *run)) {
            k.push("red-main".into());
        }
    }
    k
}

/// The owner's attention schedule: `[owner_actions] owner`'s, else the only
/// stored one.
async fn schedule(state: &AppState) -> anyhow::Result<Option<serde_json::Value>> {
    let owner = state
        .config
        .owner_actions
        .as_ref()
        .and_then(|o| o.owner.clone());
    if let Some(o) = owner {
        return state.attention.get(&o).await.map_err(anyhow::Error::msg);
    }
    let rows: Vec<(String,)> = sqlx::query_as("SELECT doc FROM attention_schedules LIMIT 2")
        .fetch_all(state.db.pool())
        .await?;
    Ok(match rows.as_slice() {
        [(doc,)] => serde_json::from_str(doc).ok(),
        _ => None,
    })
}

/// Send the notice when it is due (after a pass). When something cannot be
/// read nothing is sent or recorded, and the next pass tries again: neither a
/// second notice nor a lost one (REQ-OWNERACT-032).
pub async fn send(state: &AppState, now: i64) {
    if let Err(e) = try_send(state, now).await {
        tracing::error!(error = %e, "owner actions notice: tried again at the next pass");
    }
}

async fn try_send(state: &AppState, now: i64) -> anyhow::Result<()> {
    let Some(cfg) = state.config.notify.clone() else {
        return Ok(());
    };
    let Some(doc) = schedule(state).await? else {
        return Ok(());
    };
    let pool = state.db.pool();
    let (last,): (Option<i64>,) = sqlx::query_as("SELECT MAX(sent_at) FROM owner_action_notices")
        .fetch_one(pool)
        .await?;
    let ids: BTreeSet<String> = sqlx::query_as::<_, (String,)>(
        "SELECT id FROM owner_action_state WHERE state = ? AND since > ?",
    )
    .bind(READY)
    .bind(last.unwrap_or(0))
    .fetch_all(pool)
    .await?
    .into_iter()
    .map(|(i,)| i)
    .collect();
    if ids.is_empty() {
        return Ok(());
    }
    let f = super::resolve::try_folded(state).await?;
    let fresh: Vec<&Item> = f
        .open
        .iter()
        .filter(|i| i.state == READY && ids.contains(&i.id))
        .collect();
    // unread: no item counts as red main in this pass. In a window that
    // changes nothing; outside one nothing is sent or recorded for it, and
    // the next pass decides again.
    let red: BTreeSet<(String, u64)> = crate::dashboard::red_runs_within(state, now, 14)
        .await
        .unwrap_or_else(|e| {
            tracing::error!(error = %e, "owner actions: which mains are red cannot be read");
            vec![]
        })
        .iter()
        .map(|r| (r.repo.to_ascii_lowercase(), r.run))
        .collect();
    let always = state
        .config
        .glance
        .as_ref()
        .map(|g| g.always_open.clone())
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| crate::glance::ALWAYS_OPEN.map(String::from).to_vec());
    let urgent = fresh
        .iter()
        .any(|i| kinds(i, &red).iter().any(|k| always.contains(k)));
    let window = crate::attention::window::window_start(&doc, now);
    let recorded: BTreeSet<i64> =
        sqlx::query_as::<_, (i64,)>("SELECT window_start FROM owner_action_notices")
            .fetch_all(pool)
            .await?
            .into_iter()
            .map(|(w,)| w)
            .collect();
    let Some(key) = decide(window, |w| recorded.contains(&w), fresh.len(), urgent, now) else {
        return Ok(());
    };
    // record first: a window is never sent twice, even if the push fails
    let claimed = sqlx::query(
        "INSERT OR IGNORE INTO owner_action_notices (window_start, ready_count, sent_at) VALUES (?, ?, ?)",
    )
    .bind(key)
    .bind(fresh.len() as i64)
    .bind(now)
    .execute(pool)
    .await?
    .rows_affected()
        == 1;
    if !claimed {
        return Ok(());
    }
    let http = crate::tls::http()
        .user_agent("warte")
        .build()
        .unwrap_or_default();
    crate::alerts::ntfy::send_text(&http, &cfg, "warte: owner actions", &text(fresh.len())).await;
    Ok(())
}
