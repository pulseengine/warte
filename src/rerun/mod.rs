//! Re-runs through warte (REQ-GHTOKEN-009, owner 2026-12-03). An agent with
//! actions:write on a repository asks warte to re-run a failed or cancelled
//! run there with `warte agent rerun --repo R --run N`; warte checks, re-runs
//! the failed and cancelled jobs with a token it never hands out, and stores a
//! `rerun.v1` row on the agent that the owner sees in My actions. Agents may
//! re-run one run at most [`crate::ghtoken::MAX_RERUNS_PER_RUN`] times, each
//! with a one-line reason (REQ-GHTOKEN-011).

use crate::cli::AgentConn;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// The `agent_data` kind of a re-run row.
pub const KIND: &str = "rerun.v1";

/// What the agent asks for.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Request {
    pub repo: String,
    pub run: u64,
    /// One line, why the run should go again (REQ-GHTOKEN-011).
    pub reason: String,
}

/// The longest reason warte takes.
pub const MAX_REASON: usize = 200;

/// A reason is one line of 1 to [`MAX_REASON`] characters with no control
/// characters; the refusal says what is wrong.
pub fn valid_reason(reason: &str) -> Result<(), &'static str> {
    let r = reason.trim();
    if r.is_empty() {
        return Err("a re-run needs a reason: one line, why the run should go again");
    }
    if r.chars().any(char::is_control) {
        return Err("the reason is one line, without control characters");
    }
    if r.chars().count() > MAX_REASON {
        return Err("the reason is at most 200 characters");
    }
    Ok(())
}

/// One re-run warte made, stored on the asking agent.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Row {
    pub schema_version: u32,
    pub repo: String,
    pub run: u64,
    pub at: String,
    /// The run's conclusion before the re-run.
    pub conclusion: String,
    /// The event that started the run.
    pub event: String,
    /// Why the agent asked (REQ-GHTOKEN-011); empty in rows before v1.6.77.
    #[serde(default)]
    pub reason: String,
    /// The failed, cancelled or timed-out jobs restarted; empty in rows
    /// before v1.6.77.
    #[serde(default)]
    pub jobs: Vec<String>,
}

/// The re-runs agents made of `run` in `repo`, whichever agent asked.
pub fn count(rows: &[(String, Value)], repo: &str, run: u64) -> usize {
    rows.iter()
        .filter_map(|(_, v)| serde_json::from_value::<Row>(v.clone()).ok())
        .filter(|r| r.run == run && r.repo.eq_ignore_ascii_case(repo))
        .count()
}

/// Every stored re-run row, newest first, (agents row id, content).
pub async fn load(state: &crate::server::AppState) -> Result<Vec<(String, Value)>, sqlx::Error> {
    let rows = sqlx::query_as::<_, (String, String)>(
        "SELECT agent_id, content FROM agent_data WHERE data_type = ? ORDER BY captured_at DESC LIMIT 5000",
    )
    .bind(KIND)
    .fetch_all(state.db.pool())
    .await?;
    Ok(rows
        .into_iter()
        .filter_map(|(a, c)| serde_json::from_str(&c).ok().map(|v| (a, v)))
        .collect())
}

/// `warte agent rerun`: exit 0 when warte re-ran the run, 1 when it refused
/// (the reason on stderr), 2 when warte cannot be reached.
pub async fn client(conn: AgentConn, repo: String, run: u64, reason: String) -> i32 {
    if !crate::ghtoken::valid_repo(&repo) {
        eprintln!("warte agent rerun: --repo is owner/name");
        return 1;
    }
    if let Err(why) = valid_reason(&reason) {
        eprintln!("warte agent rerun: {why}");
        return 1;
    }
    let body = serde_json::to_value(Request { repo, run, reason }).unwrap_or(Value::Null);
    match crate::routing::client::post(conn, "rerun", body).await {
        Ok(v) => {
            println!(
                "re-ran the failed and cancelled jobs of run {} in {} ({} of {} agent re-runs)",
                v["run"],
                v["repo"].as_str().unwrap_or(""),
                v["reruns"],
                v["max"]
            );
            0
        }
        Err((code, why)) => {
            eprintln!("warte agent rerun: {why}");
            code
        }
    }
}

/// The re-runs agents made in the last 7 days, for My actions: newest first,
/// at most 50, each with the agent, repository, run link and why it ran.
/// Empty when there were none.
pub fn view(
    rows: &[(String, Value)],
    agent_names: &std::collections::BTreeMap<String, String>,
    now: i64,
) -> String {
    let esc = crate::dashboard::fleet::esc;
    let recent: Vec<(String, Row)> = rows
        .iter()
        .filter_map(|(a, v)| Some((a.clone(), serde_json::from_value::<Row>(v.clone()).ok()?)))
        .filter(|(_, r)| {
            chrono::DateTime::parse_from_rfc3339(&r.at)
                .is_ok_and(|t| now - t.timestamp() <= 7 * 86_400)
        })
        .take(50)
        .collect();
    if recent.is_empty() {
        return String::new();
    }
    let items: String = recent
        .iter()
        .map(|(a, r)| {
            let agent = agent_names.get(a).map(String::as_str).unwrap_or(a);
            let jobs = if r.jobs.is_empty() {
                String::new()
            } else {
                format!("; jobs: {}", esc(&r.jobs.join(", ")))
            };
            let reason = if r.reason.is_empty() {
                String::new()
            } else {
                format!(r#"<br><span class="dim">why: {}</span>"#, esc(&r.reason))
            };
            format!(
                r#"<li>{} · {} re-ran <a href="https://github.com/{}/actions/runs/{}" rel="noopener noreferrer" target="_blank">run {}</a> in {} ({} by {}{jobs}){reason}</li>"#,
                esc(&r.at),
                esc(agent),
                esc(&r.repo),
                r.run,
                r.run,
                esc(&r.repo),
                esc(&r.conclusion),
                esc(&r.event),
            )
        })
        .collect();
    format!(
        r#"<div class="overview" id="agent-reruns"><h3>Re-runs by agents, last 7 days</h3><p class="dim">Agents asked warte to start these failed or cancelled runs again; warte does that at most once per run. Each line says which agent asked, why, and which jobs ran again. Nothing here needs you.</p><ul>{items}</ul></div>"#
    )
}
