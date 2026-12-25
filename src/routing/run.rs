//! The routing pass (REQ-ROUTE-001..004): every five minutes, the red
//! workflows from the ledger, the owners' acks from agent data, one
//! [`super::step`], and for each notice or escalation the run's failing jobs
//! and error lines read from GitHub.
//!
//! Read-only on repositories: every request to GitHub here is a GET with an
//! installation token limited to `actions`, `checks` and `pull_requests`
//! read ([`crate::ghtoken::routing_permissions`]). The token is minted only
//! for a pass that has something to read, and dropped with it.

use super::{place, After, Detail, Entry, Out, State};
use serde_json::Value;
use std::path::PathBuf;

/// Seconds between passes.
pub const INTERVAL_S: u64 = 300;
/// Days of the ledger a pass reads: a workflow stays red until a later run
/// passes, so the window is long.
pub const WINDOW_DAYS: i64 = 14;
/// The fix-PR search runs at most this often per red workflow.
pub const SEARCH_EVERY_S: i64 = 3600;
/// The flake counts are taken this often.
pub const FLAKE_EVERY_S: i64 = 3600;
/// Acks older than this are not read.
const ACK_DAYS: i64 = 30;

fn state_path(state: &crate::server::AppState) -> Option<PathBuf> {
    let s = &state.config;
    s.hub
        .as_ref()
        .map(|h| h.data_dir.clone())
        .or_else(|| s.github.as_ref().map(|g| g.data_dir.clone()))
        .map(|d| PathBuf::from(d).join("routing.json"))
}

/// Start the pass. Without `[routing]`, `[github_app]` and a ground station
/// it does not run.
pub fn spawn(state: crate::server::AppState, shared: super::Shared) {
    let (Some(cfg), Some(app), Some(path)) = (
        state.config.routing.clone(),
        state.config.github_app.clone(),
        state_path(&state),
    ) else {
        return;
    };
    if let Ok(mut s) = shared.lock() {
        *s = State::load(&path);
        if s.check.watched_since == 0 {
            s.check.watched_since = crate::hub::now();
        }
    }
    tokio::spawn(async move {
        let http = crate::tls::http()
            .user_agent("warte")
            .timeout(std::time::Duration::from_secs(30))
            .build()
            .unwrap_or_default();
        loop {
            pass(&state, &cfg, &app, &http, &shared, &path).await;
            tokio::time::sleep(std::time::Duration::from_secs(INTERVAL_S)).await;
        }
    });
}

pub(crate) fn org_of(state: &crate::server::AppState) -> String {
    state
        .briefing
        .as_ref()
        .and_then(|b| b.latest())
        .map(|b| b.facts.org)
        .filter(|o| !o.is_empty())
        .or_else(|| state.config.hub.as_ref().map(|h| h.org.clone()))
        .or_else(|| state.config.github.as_ref().map(|g| g.org.clone()))
        .unwrap_or_default()
}

async fn acks(
    state: &crate::server::AppState,
    kind: &str,
    now: i64,
) -> Result<Vec<(String, Value, i64)>, sqlx::Error> {
    let since = chrono::DateTime::from_timestamp(now - ACK_DAYS * 86_400, 0)
        .map(|t| t.to_rfc3339())
        .unwrap_or_default();
    let rows = sqlx::query_as::<_, (String, String, String)>(
        "SELECT agent_id, content, captured_at FROM agent_data WHERE data_type = ? AND captured_at >= ? ORDER BY captured_at",
    )
    .bind(kind)
    .bind(since)
    .fetch_all(state.db.pool())
    .await?;
    Ok(rows
        .into_iter()
        .filter_map(|(a, c, t)| {
            let v = serde_json::from_str(&c).ok()?;
            let at = chrono::DateTime::parse_from_rfc3339(&t).ok()?.timestamp();
            Some((a, v, at))
        })
        .collect())
}

async fn put_row(
    state: &crate::server::AppState,
    agent: &str,
    kind: &str,
    content: &Value,
) -> Option<String> {
    let id = uuid::Uuid::now_v7().to_string();
    let r = sqlx::query(
        "INSERT INTO agent_data (id, agent_id, data_type, content, captured_at, instance_id) VALUES (?, ?, ?, ?, ?, ?)",
    )
    .bind(&id)
    .bind(agent)
    .bind(kind)
    .bind(content.to_string())
    .bind(chrono::Utc::now().to_rfc3339())
    .bind(state.config.instance_id())
    .execute(state.db.pool())
    .await;
    if let Err(e) = r {
        tracing::error!(error = %e, "ci-red row");
        return None;
    }
    Some(id)
}

/// The App token of one pass, minted at the first read and dropped with it.
struct Reader<'a> {
    http: &'a reqwest::Client,
    app: &'a crate::ghtoken::GithubAppConfig,
    account: &'a str,
    base: String,
    now: i64,
    token: Option<Result<String, String>>,
}

impl Reader<'_> {
    async fn token(&mut self) -> Result<String, String> {
        if self.token.is_none() {
            let t = crate::ghtoken::installation_token_with(
                self.http,
                self.app,
                self.account,
                crate::ghtoken::routing_permissions(),
                self.now,
            )
            .await
            .map_err(|e| e.to_string());
            self.token = Some(t);
        }
        self.token.clone().unwrap_or_else(|| Err("no token".into()))
    }

    /// The branch a run was on: empty when GitHub no longer has the run,
    /// `None` when it could not be read.
    async fn branch(&mut self, org: &str, repo: &str, run: u64) -> Option<String> {
        let token = self.token().await.ok()?;
        let r = self
            .http
            .get(format!(
                "{}/repos/{org}/{repo}/actions/runs/{run}",
                self.base
            ))
            .bearer_auth(token)
            .header("Accept", "application/vnd.github+json")
            .header("X-GitHub-Api-Version", "2022-11-28")
            .send()
            .await
            .ok()?;
        if r.status().as_u16() == 404 {
            return Some(String::new());
        }
        if !r.status().is_success() {
            return None;
        }
        let v: Value = r.json().await.ok()?;
        Some(v["head_branch"].as_str().unwrap_or("").to_string())
    }
}

/// Look up the branches the verdicts need (REQ-ROUTE-008), newest run first,
/// at most [`place::MAX_READS`] a pass; the answers are kept in the state.
/// Returns what stays undecided, of how many workflows with a failed run.
async fn place_runs(
    r: &mut Reader<'_>,
    org: &str,
    w: &mut crate::dashboard::RedInputs,
    known: &mut place::Branches,
    unanswered: &mut std::collections::BTreeMap<u64, i64>,
) -> (Vec<place::Ask>, usize) {
    let mut reads = 0;
    let mut tried = std::collections::BTreeSet::new();
    // first all that decides a red main, then the tags of failed releases;
    // refusals of the one take nothing from the other
    for tags in [false, true] {
        let mut refused = 0;
        loop {
            place::fill(&mut w.recs, known);
            let asks = match tags {
                false => place::undecided(&w.recs, &w.public, &w.defaults).0,
                true => place::releases(&w.recs, &w.public, r.now - 7 * super::DAY_S),
            };
            let before = known.len();
            for a in &place::queue(&asks, unanswered) {
                if tried.contains(&a.run) {
                    continue;
                }
                // GitHub down or out of budget: the next pass goes on from here
                if reads >= place::MAX_READS || refused >= place::MAX_REFUSED {
                    break;
                }
                reads += 1;
                tried.insert(a.run);
                match r.branch(org, &a.repo, a.run).await {
                    Some(b) => {
                        known.insert(a.run, b);
                        unanswered.remove(&a.run);
                    }
                    None => {
                        refused += 1;
                        unanswered.insert(a.run, r.now);
                    }
                }
            }
            if known.len() == before {
                break;
            }
        }
    }
    place::undecided(&w.recs, &w.public, &w.defaults)
}

/// The daily planted red run (REQ-ROUTE-011): a real push as the collector
/// delivered it, failed and renamed to the test repository, goes through the
/// lookup, the rule, the step, the stored notice and the inbox. Nothing of it
/// enters the real state, except the branches GitHub named, so the next try
/// asks about other runs. It always reads one run from GitHub, so a pass also
/// proves that warte's token works. Err says where it got lost; Ok(false) is
/// no run to test with, so nothing was checked.
async fn self_test(
    state: &crate::server::AppState,
    r: &mut Reader<'_>,
    org: &str,
    w: &crate::dashboard::RedInputs,
    known: &mut place::Branches,
    coordinator: Option<&str>,
    now: i64,
) -> Result<bool, String> {
    let to = coordinator.ok_or("no coordinator agent is registered")?;
    let found = place::templates(
        &w.recs,
        &w.public,
        &w.defaults,
        known,
        now - 7 * super::DAY_S,
    );
    let test = place::TEST_REPO.to_string();
    let owners = [(test.clone(), to.to_string())].into();
    let (mut refused, mut gone, mut named) = (0, 0, 0);
    for (repo, run, recs) in found {
        let Some(default) = w.defaults.get(&repo) else {
            continue;
        };
        let public = [test.clone()].into();
        let defaults = [(test.clone(), default.clone())].into();
        let mut recs = place::plant(&recs);
        // one refused read is no fault yet: the next run may answer
        let Some(b) = r.branch(org, &repo, run).await else {
            refused += 1;
            if refused == 3 {
                break;
            }
            continue;
        };
        if b.is_empty() {
            gone += 1; // GitHub no longer has it, which proves nothing
            continue;
        }
        named += 1;
        known.insert(run, b.clone());
        // only a record that came without its branch needs the answer
        if !place::undecided(&recs, &public, &defaults).0.is_empty() {
            for x in recs.iter_mut() {
                x.br = Some(b.clone());
            }
        }
        if recs[0].br.as_ref() != Some(default) {
            continue;
        }
        let (red, _) = crate::briefing::red_runs(&recs, &public, &defaults);
        let mut st = State::default();
        let outs = super::step(&mut st, &red, &owners, &[], super::DAY_S, now);
        let Some(Out::Notify { key, .. }) = outs.first() else {
            return Err("the rule did not call it red".into());
        };
        let e = st.entries.get(key).cloned().unwrap_or_default();
        let mut row = super::notice(&e, org, &Detail::default(), None);
        row["test"] = Value::from(true);
        row["url"] = Value::from("");
        let id = put_row(state, to, "ci-red.v1", &row)
            .await
            .ok_or("the notice was not stored")?;
        let back: Option<(String,)> =
            sqlx::query_as("SELECT content FROM agent_data WHERE id = ? AND agent_id = ?")
                .bind(&id)
                .bind(to)
                .fetch_optional(state.db.pool())
                .await
                .ok()
                .flatten();
        let back: Vec<Value> = back
            .iter()
            .filter_map(|(c,)| serde_json::from_str(c).ok())
            .collect();
        let seen = super::inbox(&st, &owners, &[to.to_string()].into(), &back, now);
        return if back.len() == 1 && seen.len() == 1 {
            Ok(true)
        } else {
            Err("the notice is not in the inbox".into())
        };
    }
    if refused > 0 {
        return Err("GitHub did not answer for a run's branch".into());
    }
    if gone > 0 && named == 0 {
        return Err("GitHub knows none of the runs it was asked about".into());
    }
    Ok(false)
}

/// A GET to GitHub's API; the only verb this module sends to it.
async fn get(http: &reqwest::Client, base: &str, token: &str, path: &str) -> Option<Value> {
    let r = http
        .get(format!("{base}{path}"))
        .bearer_auth(token)
        .header("Accept", "application/vnd.github+json")
        .header("X-GitHub-Api-Version", "2022-11-28")
        .send()
        .await
        .ok()?;
    if !r.status().is_success() {
        tracing::warn!(status = r.status().as_u16(), "routing: GitHub read refused");
        return None;
    }
    r.json().await.ok()
}

/// The end of a job's log, as text. reqwest drops the token on the redirect
/// to the log's download host.
async fn log_tail(http: &reqwest::Client, base: &str, token: &str, path: &str) -> Option<String> {
    let r = http
        .get(format!("{base}{path}"))
        .bearer_auth(token)
        .header("X-GitHub-Api-Version", "2022-11-28")
        .send()
        .await
        .ok()?;
    if !r.status().is_success() {
        return None;
    }
    let b = r.bytes().await.ok()?;
    let cap = crate::incidents::LOG_TAIL;
    let b = if b.len() > cap {
        &b[b.len() - cap..]
    } else {
        &b[..]
    };
    Some(String::from_utf8_lossy(b).into_owned())
}

/// The run's head SHA, failing jobs and steps, and real error lines.
async fn detail(http: &reqwest::Client, base: &str, token: &str, org: &str, e: &Entry) -> Detail {
    let mut d = Detail::default();
    let Some(jobs) = get(
        http,
        base,
        token,
        &format!(
            "/repos/{org}/{}/actions/runs/{}/jobs?filter=latest&per_page=100",
            e.repo, e.run
        ),
    )
    .await
    else {
        return d;
    };
    d.sha = jobs["jobs"][0]["head_sha"]
        .as_str()
        .filter(|s| s.len() == 40 && s.bytes().all(|b| b.is_ascii_hexdigit()))
        .unwrap_or("")
        .to_string();
    for (job, step, id) in super::failing_jobs(&jobs["jobs"]) {
        d.jobs.push((job, step));
        if d.errors.len() >= super::MAX_ERRORS {
            continue;
        }
        let ann = get(
            http,
            base,
            token,
            &format!(
                "/repos/{org}/{}/check-runs/{id}/annotations?per_page=50",
                e.repo
            ),
        )
        .await
        .unwrap_or(Value::Null);
        let mut errs = super::errors_from_annotations(&ann);
        if errs.is_empty() {
            if let Some(log) = log_tail(
                http,
                base,
                token,
                &format!("/repos/{org}/{}/actions/jobs/{id}/logs", e.repo),
            )
            .await
            {
                errs = super::errors_from_log(&log);
            }
        }
        d.errors.extend(errs);
        d.errors.truncate(super::MAX_ERRORS);
    }
    d
}

async fn pass(
    state: &crate::server::AppState,
    cfg: &super::RoutingConfig,
    app: &crate::ghtoken::GithubAppConfig,
    http: &reqwest::Client,
    shared: &super::Shared,
    path: &std::path::Path,
) {
    let now = crate::hub::now();
    // no briefing yet: the public repositories and default branches are
    // unknown, so nothing is red rather than everything forgotten
    if state.briefing.as_ref().and_then(|b| b.latest()).is_none() {
        return;
    }
    let Some(mut w) = crate::dashboard::red_inputs(state, now, WINDOW_DAYS).await else {
        return;
    };
    let org = org_of(state);
    let mut reader = Reader {
        http,
        app,
        account: &cfg.account,
        base: app.api_base.trim_end_matches('/').to_string(),
        now,
        token: None,
    };
    let mut branches = shared
        .lock()
        .map(|s| s.branches.clone())
        .unwrap_or_default();
    let mut unanswered = shared
        .lock()
        .map(|s| s.gap.unanswered.clone())
        .unwrap_or_default();
    let (asks, of) = place_runs(&mut reader, &org, &mut w, &mut branches, &mut unanswered).await;
    let in_window: std::collections::BTreeSet<u64> = w.recs.iter().map(|r| r.run).collect();
    branches.retain(|run, _| in_window.contains(run));
    // kept even when nothing can be sent below: the views read them
    if let Ok(mut s) = shared.lock() {
        s.branches = branches.clone();
    }
    let red = crate::briefing::red_runs(&w.recs, &w.public, &w.defaults).0;
    // without the agents or their answers every red main would look unowned
    // or unanswered: nothing is sent, and the next pass reads again
    let agents = match state.agents.list().await {
        Ok(a) => a,
        Err(e) => {
            tracing::error!(error = %e, "routing: pass skipped, the agents cannot be read");
            return;
        }
    };
    let owners = super::owners(&agents, &org);
    let coordinator = agents
        .iter()
        .find(|a| a.name == cfg.coordinator)
        .map(|a| a.id.clone());
    let red_acks = match acks(state, "ci-red-ack.v1", now).await {
        Ok(a) => a,
        Err(e) => {
            tracing::error!(error = %e, "routing: pass skipped, the answers cannot be read");
            return;
        }
    };
    let mut st = shared.lock().map(|s| s.clone()).unwrap_or_default();
    let outs = super::step(
        &mut st,
        &red,
        &owners,
        &red_acks,
        After {
            main: cfg.escalate_main_after_h as i64 * 3600,
            schedule: cfg.escalate_after_h as i64 * 3600,
        },
        now,
    );
    st.gap.unanswered = unanswered;
    if st.gap.update(&asks, of, now) {
        tracing::warn!(open = ?st.gap.open, names = ?st.gap.names, "routing: failed runs whose branch cannot be read");
    }
    st.gap
        .defaults(place::no_default(&w.recs, &w.public, &w.defaults), now);
    // kept even when the pass ends early below
    if let Ok(mut s) = shared.lock() {
        s.gap = st.gap.clone();
    }
    if st.check.due(now) {
        let r = self_test(
            state,
            &mut reader,
            &org,
            &w,
            &mut branches,
            coordinator.as_deref(),
            now,
        )
        .await;
        st.check.tried_at = Some(now);
        if r == Ok(true) {
            st.check.ok_at = Some(now);
        }
        st.check.idle = r == Ok(false);
        st.check.why = r.err();
        if let Some(why) = &st.check.why {
            tracing::error!(why = %why, "routing: the planted red main did not arrive");
        }
        st.branches = branches.clone();
        // kept even when the pass ends early below
        if let Ok(mut s) = shared.lock() {
            s.branches = branches.clone();
            s.check = st.check.clone();
        }
    }
    drop(w);
    let due: Vec<String> = st
        .entries
        .iter()
        .filter(|(_, e)| {
            e.notified
                && e.answered.is_none()
                && e.searched_at.is_none_or(|t| now - t >= SEARCH_EVERY_S)
        })
        .map(|(k, _)| k.clone())
        .collect();
    if !outs.is_empty() || !due.is_empty() {
        let base = reader.base.clone();
        match reader.token().await {
            Ok(token) => {
                // the agents first: their notices also give each entry its cause
                for o in &outs {
                    let Out::Notify { agent, key } = o else {
                        continue;
                    };
                    let Some(e) = st.entries.get(key).cloned() else {
                        continue;
                    };
                    let d = detail(http, &base, &token, &org, &e).await;
                    if let Some(x) = st.entries.get_mut(key) {
                        x.cause = place::cause(&d.errors);
                    }
                    put_row(
                        state,
                        agent,
                        "ci-red.v1",
                        &super::notice(&e, &org, &d, None),
                    )
                    .await;
                }
                let mut covered = std::collections::BTreeSet::new();
                for o in &outs {
                    let Out::Escalate { key, why } = o else {
                        continue;
                    };
                    if covered.contains(key) {
                        continue;
                    }
                    let Some(mut e) = st.entries.get(key).cloned() else {
                        continue;
                    };
                    let d = detail(http, &base, &token, &org, &e).await;
                    e.cause = place::cause(&d.errors).or(e.cause);
                    // REQ-ROUTE-010: one cause in several repositories within
                    // minutes is one notice; a latecomer joins the one sent
                    let with = place::same_cause(&st, &e);
                    let sent = with
                        .iter()
                        .filter(|k| {
                            !outs
                                .iter()
                                .any(|o| matches!(o, Out::Escalate { key, .. } if key == *k))
                        })
                        .find_map(|k| st.entries[k].escalated_at.and(st.entries[k].group));
                    let group = sent.or(Some(e.run));
                    for k in with.iter().chain([key]) {
                        covered.insert(k.clone());
                        if let Some(x) = st.entries.get_mut(k) {
                            x.group = group;
                            x.escalated_at = Some(now);
                        }
                    }
                    if let Some(x) = st.entries.get_mut(key) {
                        x.cause = e.cause.clone();
                    }
                    if sent.is_some() {
                        continue;
                    }
                    let mut row = super::notice(&e, &org, &d, Some(*why));
                    if !with.is_empty() {
                        row["also"] = with
                            .iter()
                            .map(|k| place::also(&st.entries[k], &org))
                            .collect();
                    }
                    match &coordinator {
                        Some(c) => {
                            put_row(state, c, "ci-red.v1", &row).await;
                        }
                        None => tracing::warn!(
                            repo = %e.repo,
                            "routing: no coordinator agent registered; the escalation shows on the attention strip only"
                        ),
                    }
                }
                for k in due {
                    let Some(e) = st.entries.get_mut(&k) else {
                        continue;
                    };
                    e.searched_at = Some(now);
                    let q = format!(
                        "/search/issues?q=repo:{org}/{}+is:pr+is:open+{}+in:body&per_page=10",
                        e.repo, e.run
                    );
                    if let Some(v) = get(http, &base, &token, &q).await {
                        if let Some(n) = v["items"].as_array().and_then(|items| {
                            items
                                .iter()
                                .find(|pr| {
                                    super::trusted_author(pr)
                                        && super::names_run(pr, e.run, e.since)
                                })
                                .and_then(|pr| pr["number"].as_u64())
                        }) {
                            e.answered = Some("fix-pr".into());
                            e.fix_pr = Some(n);
                        }
                    }
                }
            }
            Err(err) => {
                tracing::warn!(error = %err, "routing: no App token this pass");
                // nothing was sent: keep the old state so the next pass sends it
                if !outs.is_empty() {
                    return;
                }
            }
        }
    }
    // flake rate (REQ-FLAKE-001..003): from the ledger alone, once an hour
    if st.flake.counted_at.is_none_or(|t| now - t >= FLAKE_EVERY_S) {
        if let Some(hub) = state.hub.clone() {
            let day = crate::hub::report::day_of;
            let (from, until) = (day(now - super::flaky::WINDOW_DAYS * 86_400), day(now));
            let read = async {
                let recs = hub.read_ledger(from, until).await?;
                let facks = acks(state, "flake-report-ack.v1", now).await?;
                Ok::<_, anyhow::Error>((recs, facks))
            };
            match read.await {
                Ok((recs, facks)) => {
                    let counts = super::flaky::count(&recs, now);
                    let org = org_of(state);
                    let outs = super::flaky::step(&mut st.flake, counts, &owners, &facks, now);
                    st.flake.counted_at = Some(now);
                    for o in outs {
                        let (to, row) = match &o {
                            super::flaky::FlakeOut::Report { agent, repo } => (
                                Some(agent.clone()),
                                super::flaky::report(repo, &st.flake.counts, &org, None),
                            ),
                            super::flaky::FlakeOut::Escalate { repo, why } => (
                                coordinator.clone(),
                                super::flaky::report(repo, &st.flake.counts, &org, Some(why)),
                            ),
                            super::flaky::FlakeOut::Infra => (
                                coordinator.clone(),
                                super::flaky::infra_report(&st.flake.counts),
                            ),
                        };
                        match to {
                            Some(a) => {
                                put_row(state, &a, "flake-report.v1", &row).await;
                            }
                            None => {
                                tracing::warn!("routing: no coordinator agent for a flake report")
                            }
                        }
                    }
                }
                // counted at the next pass; the counts before stay
                Err(e) => tracing::error!(error = %e, "routing: flaky jobs not counted"),
            }
        }
    }
    if let Ok(b) = serde_json::to_vec_pretty(&st) {
        let tmp = path.with_extension("json.tmp");
        if std::fs::write(&tmp, b).is_ok() {
            let _ = std::fs::rename(&tmp, path);
        }
    }
    if let Ok(mut s) = shared.lock() {
        *s = st;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hub::model::JobRecord;

    fn rec(repo: &str, wf: &str, run: u64) -> JobRecord {
        serde_json::from_value(serde_json::json!({
            "d": "2026-12-18", "id": run * 10, "run": run, "att": 1, "repo": repo,
            "wf": wf, "job": "test", "pool": "p", "runner": "r", "ev": "push",
            "c": 1000 + run, "s": 1000 + run, "e": 1010 + run, "r": "failure"
        }))
        .unwrap()
    }

    // rivet: verifies REQ-ROUTE-012
    #[tokio::test]
    async fn what_decides_a_red_main_is_asked_before_any_release_run() {
        // GitHub answers for CI only, and the newer CI run was on a tag, so a
        // second question follows; four newer release runs get no answer
        let app =
            axum::Router::new().route(
                "/repos/{org}/{repo}/actions/runs/{run}",
                axum::routing::get(
                    |axum::extract::Path((_, _, run)): axum::extract::Path<(
                        String,
                        String,
                        u64,
                    )>| async move {
                        match run {
                            1 => Ok(axum::Json(serde_json::json!({"head_branch": "main"}))),
                            2 => Ok(axum::Json(serde_json::json!({"head_branch": "v1"}))),
                            _ => Err(axum::http::StatusCode::BAD_GATEWAY),
                        }
                    },
                ),
            );
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", l.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(l, app).await });
        let http = crate::tls::client();
        let cfg = serde_json::from_value(serde_json::json!({"app_id": 1, "key_path": "/none"}));
        let cfg = cfg.unwrap();
        let mut r = Reader {
            http: &http,
            app: &cfg,
            account: "example-org",
            base,
            now: 2000,
            token: Some(Ok("t".into())),
        };
        let mut w = crate::dashboard::RedInputs {
            recs: [1, 2]
                .map(|n| rec("jig", "CI", n))
                .into_iter()
                .chain([11, 12, 13, 14].map(|n| rec("jig", "Release", n)))
                .collect(),
            public: ["jig".to_string()].into(),
            defaults: [("jig".to_string(), "main".to_string())].into(),
        };
        let (mut known, mut unanswered) = (place::Branches::new(), Default::default());
        place_runs(&mut r, "example-org", &mut w, &mut known, &mut unanswered).await;
        assert_eq!(known.get(&1).map(String::as_str), Some("main"), "{known:?}");
        // three without an answer end the release part, not the whole pass
        assert!(unanswered.len() >= place::MAX_REFUSED, "{unanswered:?}");
    }
}
