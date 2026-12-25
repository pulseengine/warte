//! A warte that holds one marked word in every private field it stores or
//! keeps in memory. All names are invented.

use super::super::{cfg, now, Server};
use super::{repo, w};
use serde_json::{json, Value};
use sqlx::SqlitePool;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::{Arc, Mutex};

pub const VICTIM: &str = "victim-id";
pub const ALERTS: &str = "alerts-id";
/// The key of the wall display that is signed in.
pub const DISPLAY_KEY: &str = "example-display-key";
const SHA: &str = "0123456789abcdef0123456789abcdef01234567";

fn iso(t: i64) -> String {
    let t = chrono::DateTime::from_timestamp(t, 0).unwrap();
    t.to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

fn day(t: i64) -> String {
    iso(t)[..10].to_string()
}

/// The agent all marked data belongs to.
pub fn victim() -> String {
    w("agents-name")
}

fn pem(kind: &str, der: &[u8]) -> String {
    use base64::Engine as _;
    let text = base64::engine::general_purpose::STANDARD.encode(der);
    let lines: Vec<&str> = text
        .as_bytes()
        .chunks(64)
        .map(|c| std::str::from_utf8(c).unwrap())
        .collect();
    let lines = lines.join("\n");
    format!("-----BEGIN {kind}-----\n{lines}\n-----END {kind}-----\n")
}

fn write(path: &Path, v: &Value) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, v.to_string()).unwrap();
}

/// One row; a list or an object is stored as its JSON text.
async fn put(pool: &SqlitePool, table: &str, row: Value) {
    let o = row.as_object().unwrap();
    let cols: Vec<&str> = o.keys().map(String::as_str).collect();
    let marks = vec!["?"; cols.len()].join(", ");
    let sql = format!("INSERT INTO {table} ({}) VALUES ({marks})", cols.join(", "));
    let mut q = sqlx::query(sqlx::AssertSqlSafe(sql));
    for v in o.values() {
        q = match v {
            Value::Null => q.bind(None::<String>),
            Value::String(s) => q.bind(s.clone()),
            Value::Number(n) => q.bind(n.as_i64().unwrap()),
            other => q.bind(other.to_string()),
        };
    }
    if let Err(e) = q.execute(pool).await {
        panic!("{table}: {e}");
    }
}

/// What agents stored under each kind.
fn rows() -> Vec<(&'static str, &'static str, Value)> {
    let t = now();
    let v = victim();
    let notice = |id: &str, kind: &str, status: &str, n: &str| {
        let f = |x: &str| w(&format!("notice-{n}-{x}"));
        json!({"schema_version": 2, "id": id, "kind": kind, "revision": 1,
            "created_at": iso(t - 7200), "agent": v, "flow": f("flow"), "title": f("title"),
            "question": f("question"), "body": f("body"), "tags": ["security", f("tag")],
            "repo": repo(&format!("notice-{n}-repo")), "status": status,
            "recommended": "a", "recommended_why": f("why"),
            "links": [format!("https://github.com/{}/pull/3", repo(&format!("notice-{n}-link")))],
            "options": [
                {"id": "a", "label": f("label"), "description": f("description"),
                 "pros": [f("pro")], "cons": [f("con")]},
                {"id": "b", "label": "No", "description": "Leave it", "pros": [], "cons": []}]})
    };
    let action = |id: &str, n: &str, after: Value| {
        let f = |x: &str| w(&format!("action-{n}-{x}"));
        json!({"id": id, "received_at": iso(t - 3600), "item": {
            "schema_version": 3, "action": "merge", "repo": repo(&format!("action-{n}-repo")),
            "machine": f("host"), "command": format!("gh pr merge 3 --subject {}", f("command")),
            "url": format!("https://github.com/{}/pull/3", repo(&format!("action-{n}-url"))),
            "why": f("why"), "done_when": format!("pr-merged:{}#3", repo(&format!("action-{n}-done"))),
            "posted_by": f("by"), "unblocks": f("unblocks"), "reversible": false,
            "waits_on": [], "after": after}})
    };
    vec![
        (
            VICTIM,
            "notice.v1",
            notice("n-open", "needs-decision", "open", "open"),
        ),
        (
            VICTIM,
            "notice.v1",
            notice("n-done", "needs-decision", "open", "done"),
        ),
        (
            VICTIM,
            "notice.v1",
            notice("n-gone", "needs-decision", "withdrawn", "gone"),
        ),
        (
            VICTIM,
            "notice-attachment.v1",
            json!({"schema_version": 1, "notice_id": "n-open", "revision": 1,
                "steps": [{"label": w("attached-step"), "note": w("attached-note")},
                          {"label": "Then", "note": ""}],
                "page": {"title": w("attached-title"), "markdown": w("attached-page")}}),
        ),
        (
            ALERTS,
            "notice.v1",
            notice("n-alert", "blocked", "open", "alert"),
        ),
        (
            VICTIM,
            "answer.v1",
            json!({"schema_version": 1, "notice_id": "n-done", "revision": 1,
            "option_id": "a", "note": w("answer-note"), "answered_at": iso(t - 600), "via": "warte"}),
        ),
        (
            VICTIM,
            "decision-recorded.v1",
            json!({"schema_version": 1, "id": "rec-1",
            "question": w("recorded-question"), "options": [w("recorded-option")],
            "answer": w("recorded-answer"), "decided_at": iso(t - 600),
            "via": warte::decisions::recorded::VIA_CHAT, "readback_session": w("recorded-session")}),
        ),
        (
            VICTIM,
            "picked-up.v1",
            json!({"schema_version": 1, "kind": "answer", "id": w("pickup-id"),
            "revision": 1, "at": iso(t - 60)}),
        ),
        (
            VICTIM,
            "owner-action.v1",
            action("action-open", "open", json!([])),
        ),
        (
            VICTIM,
            "owner-action.v1",
            action(
                "action-later",
                "later",
                json!([format!("tag:{}:v1", repo("action-later-after"))]),
            ),
        ),
        (
            VICTIM,
            "owner-action.v1",
            action("action-done", "done", json!([])),
        ),
        (
            VICTIM,
            "owner-action-done.v1",
            json!({"schema_version": 1, "id": "action-done",
            "resolved_by": "owner", "at": iso(t - 60), "outcome": "failed", "note": w("action-result-note")}),
        ),
        (
            VICTIM,
            "owner-action.v1",
            action("action-back", "back", json!([])),
        ),
        (
            VICTIM,
            "owner-action-done.v1",
            json!({"schema_version": 1, "id": "action-back",
            "resolved_by": "withdrawn", "at": iso(t - 60), "reason": w("action-back-reason")}),
        ),
        (
            VICTIM,
            "rerun.v1",
            json!({"schema_version": 1, "repo": repo("rerun-repo"), "run": 7,
            "at": iso(t - 60), "conclusion": "failure", "event": "push", "reason": w("rerun-reason"),
            "jobs": [w("rerun-job")]}),
        ),
        (
            VICTIM,
            "ci-red.v1",
            json!({"repo": repo("cired-repo"), "workflow": w("cired-workflow"),
            "kind": "main", "run_id": 7, "jobs": [w("cired-job")], "errors": [w("cired-error")]}),
        ),
        (
            VICTIM,
            "ci-red-ack.v1",
            json!({"run": 7, "action": "not-ours", "arg": w("cired-ack")}),
        ),
        (
            VICTIM,
            "flake-report.v1",
            json!({"repo": repo("flake-repo"), "jobs": [w("flake-job")]}),
        ),
        (
            VICTIM,
            "flake-report-ack.v1",
            json!({"repo": repo("flake-ack-repo"), "issue": 3}),
        ),
        (
            VICTIM,
            "queue-stuck.v1",
            json!({"repo": repo("stuck-repo"), "workflow": w("stuck-workflow")}),
        ),
        (VICTIM, "schedule", json!(w("schedule-text"))),
        (VICTIM, "friction", json!(w("friction-text"))),
        (VICTIM, "hardware-catalog", json!(w("hardware-board"))),
        (VICTIM, "hardware-claim", json!(w("hardware-claim"))),
        (VICTIM, "note", json!(w("note-text"))),
    ]
}

/// One row or more in each table that holds text.
async fn database(pool: &SqlitePool) {
    let t = now();
    let v = victim();
    let agent = |id: &str, name: String, extra: Value| {
        let mut a = json!({"id": id, "name": name, "identity_type": "notice", "public_key": "",
            "last_heartbeat": iso(t), "health_status": "healthy", "instance_id": "i"});
        for (k, x) in extra.as_object().unwrap() {
            a[k] = x.clone();
        }
        a
    };
    let more = json!({"repo": repo("agents-repo"), "access_rights": [w("agents-right")],
        "heartbeat_status": "working"});
    put(pool, "agents", agent(VICTIM, v.clone(), more)).await;
    put(
        pool,
        "agents",
        agent(ALERTS, "warte-alerts".into(), json!({})),
    )
    .await;
    for (n, (who, kind, content)) in rows().into_iter().enumerate() {
        let content = match content {
            Value::String(s) => s,
            other => other.to_string(),
        };
        put(
            pool,
            "agent_data",
            json!({"id": format!("row-{n}"), "agent_id": who, "data_type": kind,
            "content": content, "captured_at": iso(t - 300), "instance_id": "i"}),
        )
        .await;
    }
    put(
        pool,
        "access_policies",
        json!({"id": "policy", "agent_id": VICTIM,
        "resource": w("policy-resource"), "action": w("policy-action"),
        "granted_by": w("policy-by"), "granted_at": iso(t), "version_vector": "{}"}),
    )
    .await;
    put(
        pool,
        "access_policies",
        json!({"id": "policy-in-force", "agent_id": VICTIM,
        "resource": w("policy-live-resource"), "action": w("policy-live-action"),
        "granted_by": w("policy-live-by"), "granted_at": iso(t), "version_vector": "{}"}),
    )
    .await;
    put(
        pool,
        "access_policy_tombstones",
        json!({"id": "gone", "policy_id": "policy",
        "agent_id": VICTIM, "resource": w("tombstone-resource"), "action": w("tombstone-action"),
        "revoked_at": iso(t), "revoked_by": w("tombstone-by"), "instance_id": "i",
        "version_vector": "{}"}),
    )
    .await;
    put(
        pool,
        "agent_github",
        json!({"name": v, "repos": [repo("github-repo")],
        "actions_write": 1, "updated_at": iso(t), "workflows_write": 0, "read_only": 0,
        "all_account": w("github-account"), "actions_repos": [repo("github-actions")]}),
    )
    .await;
    // one alert that waits for a verdict, one that has both
    put(
        pool,
        "alert_triage",
        json!({"id": "alert-new", "key": w("alert-new-key"), "sev": 2,
        "text": w("alert-new-text"), "opened_at": t - 60,
        "context": {"open": [], "runs": [w("alert-new-context")], "history": []}}),
    )
    .await;
    put(pool, "alert_triage", json!({"id": "alert-old", "key": w("alert-old-key"), "sev": 2,
        "text": w("alert-old-text"), "opened_at": t - 3600, "context": {"note": w("alert-old-context")},
        "verdict": "noise", "reason": w("alert-old-reason"), "model": w("alert-old-model"),
        "verdict_at": t - 3000, "owner": "real", "owner_by": w("alert-old-by"), "owner_at": t - 2000})).await;
    // the owner's own hours and somebody else's
    for (who, n) in [("u1".to_string(), "own"), (w("attention-subject"), "other")] {
        put(
            pool,
            "attention_schedules",
            json!({"subject": who, "updated_at": iso(t),
            "doc": {"schema_version": 1, "timezone": "UTC", "windows": [],
                    "note": w(&format!("attention-{n}-doc"))}}),
        )
        .await;
    }
    // a project the owner starred and one that somebody else did
    for (who, n) in [("u1".to_string(), "own"), (w("star-login"), "other")] {
        put(
            pool,
            "decision_stars",
            json!({"login": who, "project": w(&format!("star-{n}-project")), "starred_at": t}),
        )
        .await;
    }
    // the briefing: version 1 is in force, version 2 waits for the owner
    for (n, name) in [(1, "now"), (2, "waiting")] {
        let f = |x: &str| w(&format!("{x}-{name}"));
        put(
            pool,
            "day_goals",
            json!({"version": n, "text": f("goal-text"), "by_agent": f("goal-by"),
            "at": t - 600}),
        )
        .await;
        put(
            pool,
            "day_notes",
            json!({"version": n, "lines": [f("note-line")], "valid_h": 24,
            "by_agent": f("note-by"), "at": t - 600, "without_ok": 0}),
        )
        .await;
    }
    for subject in ["note", "goal"] {
        put(
            pool,
            "day_verdicts",
            json!({"subject": subject, "version": 1, "ok": 1, "at": t - 500}),
        )
        .await;
    }
    put(
        pool,
        "day_reads",
        json!({"agent": v, "goal": 1, "at": t - 400}),
    )
    .await;
    put(
        pool,
        "day_releases",
        json!({"agent": v, "release": w("release-name"), "ready": 1,
        "total": 2, "goal": w("release-goal"), "goal_reached": 0, "at": t - 400}),
    )
    .await;
    put(
        pool,
        "week_rounds",
        json!({"round": 1, "asked": [v, w("week-asked")],
        "by_agent": w("week-by"), "at": t - 900}),
    )
    .await;
    put(
        pool,
        "week_answers",
        json!({"round": 1, "agent": v, "at": t - 800, "answers": {
        "closer": w("week-closer"), "next": w("week-next"), "stop": w("week-stop"),
        "wrong": w("week-wrong")}}),
    )
    .await;
    use sha2::Digest;
    let hash: String = sha2::Sha256::digest(DISPLAY_KEY.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    for (id, hash, n) in [
        ("display-1", hash.as_str(), "one"),
        ("display-2", "00", "two"),
    ] {
        let f = |x: &str| w(&format!("display-{n}-{x}"));
        put(
            pool,
            "displays",
            json!({"id": id, "key_hash": hash, "name": f("name"),
            "address": f("address"), "signed_in_by": f("by"), "created_at": t - 60,
            "expires_at": t + 9000, "last_seen": t - 30}),
        )
        .await;
    }
    // lanes: one queued, one done; findings in each state a view treats apart
    let lane = |id: i64, status: &str, n: &str| {
        let f = |x: &str| w(&format!("lane-{n}-{x}"));
        json!({"id": id, "repo": repo("lane-repo"), "pr": id, "head_sha": SHA,
            "head_ref": f("head"), "base_ref": f("base"), "status": status,
            "created_at": t - 900, "started_at": t - 800, "ended_at": t - 700,
            "model": f("model"), "tokens": 5, "minutes": 1,
            "executions": [{"kind": "probe", "target": f("target"), "exit_code": 1, "result": f("result")}]})
    };
    put(pool, "lanes", lane(1, "done", "done")).await;
    put(pool, "lanes", lane(2, "queued", "queued")).await;
    for (id, status, secret) in [
        (1, "open", 0),
        (2, "open", 1),
        (3, "accepted", 0),
        (4, "accepted", 1),
        (5, "fixed", 0),
        (6, "fixed", 1),
    ] {
        let n = format!("finding-{status}{}", ["", "-confidential"][secret as usize]);
        let f = |x: &str| w(&format!("{n}-{x}"));
        put(
            pool,
            "lane_findings",
            json!({"id": id, "lane_id": 1, "repo": repo("finding-repo"),
            "severity": "high", "class": f("class"), "summary": f("summary"), "repro": f("repro"),
            "confidential": secret, "status": status, "created_at": t - 600, "accepted_at": t - 500,
            "fix_commit": SHA, "fix_test": f("test"), "red_run": 7, "green_run": 8,
            "fixed_at": t - 400, "reopened": 0}),
        )
        .await;
    }
    // what the last lane of the queued repository found and was fixed since
    put(
        pool,
        "lane_findings",
        json!({"id": 7, "lane_id": 1, "repo": repo("lane-repo"),
        "severity": "low", "class": w("recheck-class"), "summary": w("recheck-summary"),
        "repro": w("recheck-repro"), "confidential": 0, "status": "fixed", "created_at": t - 600,
        "fixed_at": t - 10, "fix_test": w("recheck-test"), "reopened": 0}),
    )
    .await;
    put(
        pool,
        "lane_finding_events",
        json!({"finding_id": 1, "at": t, "from_status": "open",
        "to_status": "accepted", "by": w("finding-event-by")}),
    )
    .await;
    put(
        pool,
        "lane_heads",
        json!({"repo": repo("lane-head-repo"), "head_sha": SHA, "pr": 3,
        "bump": 1, "checked_at": t}),
    )
    .await;
    put(
        pool,
        "news_items",
        json!({"source": w("news-source"), "key": w("news-key"),
        "published": iso(t - 600), "title": w("news-title"),
        "link": format!("https://news.example/{}", w("news-link")), "excerpt": w("news-excerpt"),
        "hash": "00", "first_seen": iso(t), "state": "found", "note": w("news-note"),
        "state_at": iso(t)}),
    )
    .await;
    put(
        pool,
        "owner_action_conditions",
        json!({"checked_at": t, "holds": 0,
        "cond": format!("tag:{}:v1", repo("action-later-after"))}),
    )
    .await;
    put(
        pool,
        "owner_action_state",
        json!({"id": "action-later", "state": "blocked", "since": t - 60,
        "waiting_on": format!("tag:{}:v1", repo("action-later-after")), "checked_at": t}),
    )
    .await;
    put(
        pool,
        "probe_revocations",
        json!({"host": w("revoked-host"), "revoked_at": t}),
    )
    .await;
    put(
        pool,
        "probe_tokens",
        json!({"token_sha256": "00", "host": w("enrol-host"),
        "expires_at": t + 600, "used": 0}),
    )
    .await;
    put(
        pool,
        "queue_done",
        json!({"url": format!("https://github.com/{}/pull/9", repo("queue-done")),
        "updated_at": iso(t), "marked_at": t, "marked_by": w("queue-done-by")}),
    )
    .await;
    put(pool, "reports", json!({"kind": "seam-check", "received_at": iso(t), "body": {
        "schema": "seam-check.v1", "now": iso(t), "source": "github", "exit": 1,
        "seams": [{"id": w("seam-id"), "source": {"repo": repo("seam-source"), "issue": 1,
              "url": format!("https://github.com/{}/issues/1", repo("seam-url")), "in": "body"},
            "status": "decided", "provider": {"repo": repo("seam-provider")},
            "consumers": [{"repo": repo("seam-consumer")}],
            "violations": [{"rule": "interface", "message": w("seam-violation")}],
            "warnings": [{"rule": "interface", "message": w("seam-warning")}],
            "open_questions": [{"q": w("seam-question"), "owner": repo("seam-owner")}]}],
        "issues_without_block": [{"repo": repo("seam-bare"), "issue": 2, "title": w("seam-bare-title"),
            "url": format!("https://github.com/{}/issues/2", repo("seam-bare"))}],
        "errors": [w("seam-error")], "summary": {"seams": 1, "failing": 1}}})).await;
    put(
        pool,
        "security_reports",
        json!({"host": "ci-test", "at": t, "received_at": t}),
    )
    .await;
    // a host whose detector went silent is named to the owner
    let long_ago = t - warte::findings::SILENT_S - 60;
    put(
        pool,
        "security_reports",
        json!({"host": w("security-silent-host"), "at": long_ago, "received_at": long_ago}),
    )
    .await;
    for (n, sev) in [
        ("critical", "critical"),
        ("high", "high"),
        ("accepted", "high"),
    ] {
        let f = |x: &str| w(&format!("security-{n}-{x}"));
        put(
            pool,
            "security_findings",
            json!({"host": f("host"), "source": f("source"),
            "rule": f("rule"), "subject": f("subject"), "severity": sev, "first_seen": iso(t - 600),
            "last_seen": iso(t), "count": 2}),
        )
        .await;
        if n == "accepted" {
            put(
                pool,
                "security_baseline",
                json!({"host": f("host"), "source": f("source"),
                "rule": f("rule"), "subject": f("subject"), "accepted_by": f("by"),
                "accepted_at": iso(t)}),
            )
            .await;
        }
    }
    put(
        pool,
        "telemetry_sa",
        json!({"host": w("telemetry-host"), "spi": 1, "k_id": "00",
        "last_epoch": 0, "created_at": iso(t)}),
    )
    .await;
    put(
        pool,
        "token_withdrawals",
        json!({"agent": w("withdrawn-agent"), "at": t,
        "by_whom": w("withdrawn-by")}),
    )
    .await;
    // workflow changes: one waits, one is approved, one came back
    for (id, state, n) in [
        (1, "submitted", "new"),
        (2, "approved", "yes"),
        (3, "refused", "no"),
    ] {
        let f = |x: &str| w(&format!("change-{n}-{x}"));
        put(
            pool,
            "wf_items",
            json!({"id": id, "agent": v, "repo": repo(&format!("change-{n}-repo")),
            "base_branch": f("base"), "base_sha": SHA, "head_sha": SHA, "bundle": f("bundle"),
            "bundle_digest": "00", "paths": [format!(".github/workflows/{}.yml", f("path"))],
            "delta": [{"level": "red", "file": f("file"), "what": f("what")}], "diff": f("diff"),
            "state": state, "reason": f("reason"), "created_at": t - 600, "approved_at": t - 60,
            "approved_with": f("with"), "pr": 4}),
        )
        .await;
    }
    put(
        pool,
        "wf_claims",
        json!({"id": 1, "item": 2, "step": "push", "minted_at": t,
        "revoked_at": t, "revoked_by": w("change-claim-by"), "alarmed": 0}),
    )
    .await;
    put(
        pool,
        "wf_log",
        json!({"item": 1, "prev_hash": "00", "hash": "01", "at": t,
        "record": {"note": w("change-log")}}),
    )
    .await;
}

/// The ground station's last snapshot, its machines and its jobs.
fn hub_files(hub: &Path) {
    let t = now();
    let f = |x: &str| w(&format!("hub-{x}"));
    let mut s = serde_json::to_value(warte::hub::model::Snapshot::default()).unwrap();
    s["host"] = "ci-test".into();
    s["taken_at"] = t.into();
    s["errors"] = json!([f("error")]);
    s["automation"]["dispatcher"] = json!([f("dispatcher")]);
    let mut r = serde_json::to_value(warte::hub::model::Runner::default()).unwrap();
    r["id"] = 1.into();
    r["local_busy"] = true.into();
    r["job"] = f("runner-job").into();
    r["job_started"] = (t - 60).into();
    r["ctx"] = json!({"repo": repo("hub-runner-repo"), "workflow": f("runner-workflow"), "run_id": 7,
        "run_number": 1, "run_attempt": 1, "event": "push", "branch": f("runner-branch"),
        "base": f("runner-base"), "sha": SHA, "actor": f("runner-actor"), "pr": 3,
        "pr_title": f("runner-title")});
    let mut idle = serde_json::to_value(warte::hub::model::Runner::default()).unwrap();
    idle["id"] = 2.into();
    idle["last_result"] = f("runner-result").into();
    s["runners"] = json!([r, idle]);
    s["queue"] = json!({"scanned_at": t, "repos_scanned": 2, "runs_queued": 2, "jobs_queued": 3,
        "pools": {"p": {"jobs_queued": 3, "oldest_s": 90, "median_s": 60}},
        "top_runs": [{"repo": f("top-repo"), "workflow": f("top-workflow"), "event": "push",
            "jobs_queued": 2, "oldest_s": 90}],
        "truncated": false,
        "hosted": [{"repo": f("hosted-repo"), "workflow": f("hosted-workflow"), "job": f("hosted-job"),
            "status": "in_progress", "runner": f("hosted-runner"), "labels": "ubuntu-latest",
            "since": t - 90, "run_id": 7, "event": "push", "branch": f("hosted-branch"), "pr": null}],
        "hosted_total": 1, "hosted_running": 1,
        "hosted_groups": [{"repo": f("group-repo"), "labels": "ubuntu-latest", "running": 1,
            "queued": 0, "since": t - 90}],
        "queued": [{"repo": f("queued-repo"), "run_id": 7, "workflow": f("queued-workflow"),
            "event": "pull_request", "branch": f("queued-branch"), "pr": 3, "pool": "p", "jobs": 2,
            "since": t - 90}],
        "queued_complete": true});
    write(
        &hub.join("hub-state.json"),
        &json!({"latest": s, "received_at": t, "history": []}),
    );

    let f = |x: &str| w(&format!("machine-{x}"));
    let top = |n: &str| json!([{"name": f(n), "cpu_pct": 90.0, "mem_mb": 900.0, "count": 1}]);
    let report = json!({"probe_version": "1.6.87", "host": "ci-test", "taken_at": t, "uptime_s": 9,
        "os": {"name": "Linux (Debian GNU/Linux 13)", "kernel": "6.12", "arch": "x86_64"},
        "cpu": {"ncpu": 8, "load": [0.0, 0.0, 0.0]},
        "memory": {"total_mb": 9, "avail_mb": 8, "swap_total_mb": 0, "swap_used_mb": 0},
        "disks": [], "tools": [],
        "sessions": [{"agent": "claude", "pid": 1, "started_at": t - 600, "dir": f("session")}],
        "health": {"top_cpu": top("top-cpu"), "top_mem": top("top-mem"),
            "failed_units": [format!("{}.service", f("unit"))],
            "restarting": [{"unit": format!("{}@.service", f("restarting")), "restarts": 9, "delta": 5,
                "state": "auto-restart", "instances": [f("instance")]}]},
        "inventory": {"plugins": [{"name": f("plugin"), "marketplace": f("marketplace"), "version": "1"}],
            "shadowing": {"at": t, "shims_on_path": true,
                "tools": [{"tool": f("tool"), "path": "~/x", "version": f("tool-version")}]},
            "scheduled": [{"name": f("job"), "via": "launchd", "last_exit": 1, "failed": true}]}});
    write(
        &hub.join("machines.json"),
        &json!({"ci-test": {"report": report, "received_at": t, "via": "probe"}}),
    );

    // two weeks of jobs; this week half of them failed, some passed again
    let mut days: BTreeMap<String, String> = BTreeMap::new();
    let mut id = 0;
    let mut job = |c: i64, run: i64, att: i64, bad: bool| {
        id += 1;
        let mut r = json!({"d": day(c), "id": id, "run": run, "att": att, "repo": w("ledger-repo"),
            "wf": w("ledger-workflow"), "job": w("ledger-job"), "pool": "p", "runner": "ci-test-1",
            "ev": "push", "c": c, "s": c + 30, "e": c + 90, "br": w("ledger-branch"),
            "r": if bad { "failure" } else { "success" }});
        // the runs that passed again are flaky, not the runner's fault
        if bad && run < 300 {
            r["sig"] = "resolver:mirror.example".into();
        }
        *days.entry(day(c)).or_default() += &format!("{r}\n");
    };
    for i in 0..30 {
        job(t - 3600 - i, 100 + i, 1, i < 15);
        job(t - 9 * 86_400 - i, 200 + i, 1, i < 1);
    }
    for run in 300..304 {
        job(t - 7200, run, 1, true);
        job(t - 7000, run, 2, false);
    }
    std::fs::create_dir_all(hub.join("ledger")).unwrap();
    for (day, text) in days {
        std::fs::write(hub.join(format!("ledger/{day}.jsonl")), text).unwrap();
    }
}

/// The reports jobs send: costs and skills.
fn reports(hub: &Path) {
    let t = now();
    let f = |x: &str| w(&format!("costs-{x}"));
    let tokens = json!({"input": 10, "cache_write_5m": 1, "cache_write_1h": 2, "cache_read": 1000,
        "output": 50, "requests": 3});
    let signals = json!({"advisor_calls": 1, "compactions": 0, "cross_session_in": 0, "sendmessage_calls": 0});
    let window = json!({"usd": 12.5, "usd_main": 10.0, "usd_subagents": 2.0, "usd_advisor": 0.5,
        "sessions": 1, "by_repo": [{"repo": f("repo"), "usd": 12.5}],
        "by_model": [{"model": f("model"), "usd": 12.0, "tokens": tokens}],
        "by_category": [{"category": f("category"), "usd": 2.0, "subagents": 1}],
        "cheaper_tier": {"calls_down": 1, "calls_same": 1, "calls_up": 0, "calls_unknown": 0,
            "call_share": 0.5, "usd_subagents_down": 0.5, "usd_subagents": 2.0, "usd_share": 0.25},
        "unpriced_requests": 1});
    let mut windows = json!({"all": window.clone(), "last_30d": window.clone()});
    windows[&day(t)[..7]] = window;
    write(
        &hub.join("costs.json"),
        &json!({"received_at": t, "report": {
            "schema": 2, "kind": "claude-code-costs", "notional": true,
            "label": "notional list price, not billed", "generated_at": iso(t),
            "prices": {"version": "2026-10-29", "source": "https://example.invalid/pricing.md",
                "per_mtok": {f("price-model"): [4, 5, 8, 0.2, 20]}, "long_prompt": 100000,
                "per_mtok_long": {}, "per_mtok_fast": {}},
            "classifier": {"version": 2, "categories": [f("category")]},
            "counts": {"sessions": 1}, "unpriced_models": {f("unpriced"): 1}, "windows": windows,
            "daily": [{"day": day(t), "usd": 12.5, "usd_main": 10.0, "usd_subagents": 2.0,
                "usd_advisor": 0.5, "usd_subagents_down": 0.5}],
            "sessions": [{"id": "s0123456789ab", "date": day(t), "machine": f("host"),
                "repo": f("session-repo"), "model": f("session-model"), "tokens": tokens, "usd": 12.5,
                "usd_main": 10.0, "usd_subagents": 2.0, "usd_advisor": 0.5, "n_subagents": 1}],
            "subagents": [{"id": "a0123456789ab", "session": "s0123456789ab", "date": day(t),
                "agent_type": f("agent-type"), "model": f("sub-model"), "parent_model": f("parent-model"),
                "route": "down", "category": f("category"), "linked": true, "tokens": tokens, "usd": 2.0}],
            "weeks": [{"week": "2026-W51", "sessions": 1, "main": signals, "sidechain": signals,
                "effort": [{"repo": f("effort-repo"), "skill": f("effort-skill"), "sessions": 1,
                    "tool_uses": {}, "tool_errors": {}, "permission_denials": 0, "repeated_failures": 0}]}]
        }}),
    );
    let f = |x: &str| w(&format!("skills-{x}"));
    let one = json!({"received_at": t, "report": {"schema": "skill-usage.v1", "source": f("source"),
        "generated_at": iso(t), "window": {"from": day(t - 86_400), "to": day(t)},
        "sessions_total": 9, "sessions_with_skill": 2, "installed": [f("installed")],
        "skills": [{"name": f("name"), "plugin": f("plugin"),
            "invocations": {"model": 7, "user_slash": 3, "subagent": 1}, "sessions": 5,
            "skill_md_reads": 2, "repos": [{"repo": f("repo"), "invocations": 9}]}]}});
    write(&hub.join("skill-usage.json"), &json!({f("source"): one}));
}

fn briefing(dir: &str) -> warte::briefing::Store {
    use warte::briefing::{Briefing, Facts, Item, Marker, OpenPr, RedRun, RepoFacts};
    use warte::briefing::{Store, Text, TokenCheck, Totals};
    let t = now();
    let f = |x: &str| w(&format!("briefing-{x}"));
    let facts = Facts {
        org: "example-org".into(),
        from: day(t - 2 * 86_400),
        until: day(t),
        built_at: t,
        known_repos: vec![f("known")],
        repos: vec![RepoFacts {
            repo: f("repo"),
            merged: vec![Item {
                number: 1,
                title: f("merged"),
            }],
            closed_issues: vec![Item {
                number: 2,
                title: f("closed"),
            }],
            releases: vec![f("release")],
            ci_runs: 1,
            ci_failed_jobs: 1,
        }],
        open_prs: vec![OpenPr {
            repo: f("open-repo"),
            number: 3,
            title: f("open"),
            days_open: 2,
        }],
        open_prs_total: 1,
        totals: Totals::default(),
        tokens: Some(TokenCheck {
            week_usd: 1.0,
            prev_week_usd: 2.0,
            label: f("label"),
        }),
        markers: vec![Marker {
            date: day(t),
            text: f("marker"),
        }],
        gaps: vec![f("missing")],
        default_branches: BTreeMap::from([(f("branch-repo"), f("branch"))]),
        red: vec![RedRun {
            repo: f("red-repo"),
            workflow: f("red-workflow"),
            kind: "main".into(),
            run: 7,
            at: t,
        }],
    };
    let store = Store::open(dir).unwrap();
    store
        .put(&Briefing {
            facts,
            text: Text {
                line: f("line"),
                bullets: vec![f("bullet")],
            },
            source: "model".into(),
            model: Some(f("model")),
            rejected: Some(f("rejected")),
            written_at: t,
            replaces: vec![day(t - 4 * 86_400)],
        })
        .unwrap();
    store
}

fn triage(dir: &str) -> warte::triage::Triage {
    let t = now();
    let item = |n: &str, done: Value| {
        let f = |x: &str| w(&format!("triage-{n}-{x}"));
        json!({"repo": f("repo"), "number": 3, "title": f("title"), "author": f("author"),
            "url": format!("https://github.com/example-org/{}/issues/3", f("url")),
            "action": "opened", "queued_at": t - 60, "done_at": done,
            "outcome": if done.is_null() { Value::Null } else { f("outcome").into() }})
    };
    write(
        &Path::new(dir).join("triage.json"),
        &json!({"etag": null, "seen": [],
        "queue": [item("new", Value::Null)], "done": [item("done", (t - 30).into())],
        "polled_at": t, "poll_error": w("triage-error")}),
    );
    let cfg = json!({"org": "example-org", "api_url": "http://127.0.0.1:9", "data_dir": dir});
    warte::triage::Triage::open(dir, serde_json::from_value(cfg).unwrap()).unwrap()
}

/// The owner's review queue and the outside contributions.
fn accounts() -> (warte::reviews::Queue, warte::outside::Outside) {
    let t = now();
    let pr = |n: &str, why: &str| {
        let f = |x: &str| w(&format!("review-{n}-{x}"));
        let repo = repo(&format!("review-{n}-repo"));
        warte::reviews::Pr {
            account: f("account"),
            repo: repo.clone(),
            number: 5,
            title: f("title"),
            url: format!("https://github.com/{repo}/pull/5"),
            author: f("author"),
            why: why.into(),
            created_at: iso(t - 900),
            updated_at: iso(t - 600),
            requested_at: Some(iso(t - 600)),
            additions: 1,
            deletions: 1,
            changed_files: 1,
            size: "S".into(),
            build: "green".into(),
            failed_check: Some(f("check")),
            decision: "REVIEW_REQUIRED".into(),
            my_review: None,
            re_review: false,
            done: false,
            highlighted: true,
            labels: vec![f("label")],
        }
    };
    let f = |x: &str| w(&format!("mention-{x}"));
    let item = warte::reviews::Item {
        account: f("account"),
        kind: "issue".into(),
        repo: repo("mention-repo"),
        number: 6,
        title: f("title"),
        url: format!("https://github.com/{}/issues/6", repo("mention-repo")),
        author: f("author"),
        why: "mentioned".into(),
        created_at: iso(t - 900),
        waiting_since: iso(t - 800),
        updated_at: iso(t - 600),
    };
    let queue = warte::reviews::Snapshot {
        account: w("reviews-account"),
        reviewer: w("reviews-login"),
        scanned_at: t,
        prs: vec![pr("mine", "me"), pr("merge", "watched")],
        items: vec![item],
        error: Some(w("reviews-error")),
        failed_at: t - 60,
    };
    let f = |x: &str| w(&format!("outside-{x}"));
    let seen = warte::outside::Snapshot {
        account: f("account"),
        scanned_at: t,
        items: vec![warte::outside::Contribution {
            account: f("account"),
            kind: "issue".into(),
            repo: repo("outside-repo"),
            number: 7,
            title: f("title"),
            url: format!("https://github.com/{}/issues/7", repo("outside-repo")),
            author: f("author"),
            association: "NONE".into(),
            created_at: iso(t - 900),
            updated_at: iso(t - 600),
            answered: false,
        }],
        error: Some(f("error")),
    };
    (
        warte::reviews::Queue {
            accounts: vec![queue],
        },
        warte::outside::Outside {
            accounts: vec![seen],
        },
    )
}

/// Red runs on their way to an agent, and the flaky jobs counted.
fn routing() -> warte::routing::State {
    use warte::routing::flaky::{Counts, JobCount, Reported};
    let t = now();
    let mut s = warte::routing::State::default();
    for (n, not_ours) in [
        ("red", None),
        ("foreign", Some(w("routing-foreign-reason"))),
    ] {
        let f = |x: &str| w(&format!("routing-{n}-{x}"));
        let e = warte::routing::Entry {
            repo: f("repo"),
            workflow: f("workflow"),
            kind: "main".into(),
            run: 7,
            since: t - 90_000,
            notified: true,
            answered: None,
            fix_pr: Some(4),
            not_ours,
            escalated_at: Some(t - 60),
            searched_at: None,
            notified_at: Some(t - 600),
            cause: Some(f("cause")),
            group: None,
        };
        s.entries.insert(e.key(), e);
    }
    let f = |x: &str| w(&format!("flaky-{x}"));
    s.flake.reported.insert(
        format!("{}/{}", f("reported-repo"), f("reported-job")),
        Reported {
            at: t,
            flips: 3,
            issue: Some(9),
            acked_at: None,
            escalated_at: None,
        },
    );
    s.flake.counted_at = Some(t);
    s.flake.counts = Counts {
        jobs: vec![JobCount {
            repo: f("repo"),
            workflow: f("workflow"),
            job: f("job"),
            flips: 4,
            runs: 9,
            flip_runs: vec![7],
            last: t,
        }],
        infra: BTreeMap::from([(f("infra"), 2)]),
    };
    s
}

fn compliance() -> Value {
    let t = now();
    let f = |x: &str| w(&format!("temper-{x}"));
    json!({"schema": "temper-report.v1", "generated_at": iso(t - 60),
        "temper": {"version": "2.4.0", "commit": "a".repeat(40), "config_sha256": "b".repeat(64)},
        "org": "example-org",
        "source": {"trigger": "webhook", "last_sweep_at": iso(t - 90),
            "api": {"calls_last_hour": 1, "remaining": 9, "limit": 10, "reset_at": iso(t + 600)}},
        "summary": {"repos": 1, "compliant": 0, "noncompliant": 1, "unknown": 0},
        "repos": [{"name": f("repo"), "checked_at": iso(t - 90), "default_branch": f("branch"),
            "checks": [{"id": "protection.signed_commits", "ok": false, "severity": "high", "code": "missing"}]}],
        "org_checks": [],
        "reviews": {"window_days": 7, "posted": 0, "suppressed_no_findings": 0, "findings": 0,
            "dropped_unquoted": 0, "rivet_oracle_runs": 0, "errors": 0},
        "tasks": {"pending": 0, "in_progress": 0, "failed": 0, "oldest_pending_age_s": 0, "stale_in_progress": 0}})
}

fn architecture() -> Value {
    let mut a: Value =
        serde_json::from_str(include_str!("../fixtures/architecture.example.json")).unwrap();
    let f = |x: &str| w(&format!("architecture-{x}"));
    a["source"]["model"] = format!("architecture/{}.aadl", f("model")).into();
    a["zones"][0]["name"] = f("zone").into();
    a["components"][1]["name"] = f("component").into();
    a["components"][1]["credentials"][0]["purpose"] = f("purpose").into();
    a
}

/// A recorded picture and its checksum.
pub fn way_file() -> (String, Vec<u8>) {
    use sha2::Digest;
    let bytes = [b"\x89PNG ".as_slice(), w("way-file").as_bytes()].concat();
    let hash = sha2::Sha256::digest(&bytes);
    (hash.iter().map(|b| format!("{b:02x}")).collect(), bytes)
}

/// What warte read of one project, for The way and for Releases.
fn way(dir: &Path) -> warte::way::report::WayConfig {
    let f = |x: &str| w(&format!("way-{x}"));
    let at = iso(now() - 600);
    let report = json!({"schema_version": 1, "project": "app", "sent_at": at,
        "way": {"goal": f("goal"), "to": f("to"),
            "steps": [{"id": "REQ-1", "no": "1", "title": f("step")}],
            "hold": {"step": "REQ-1", "why": f("why"), "said_by": f("by"), "said_at": at}},
        "results": [{"step": "REQ-1", "title": f("result"), "artifact": "TEST-1",
            "run": "r1", "at": at, "status": "pass"}],
        "plan": {"newest": "v0.1.0", "behind": 0, "unplanned": 0, "ahead": [
            {"version": "v0.2.0", "goal": f("release"), "goals": 1, "ready": 0, "total": 1,
             "open": [{"id": "A-1", "title": f("entry"), "status": "draft"}]}]}});
    write(&dir.join("reports/app.json"), &report);
    let (sha, bytes) = way_file();
    std::fs::create_dir_all(dir.join("files")).unwrap();
    std::fs::write(dir.join("files").join(sha), bytes).unwrap();
    warte::way::report::WayConfig {
        dir: dir.to_path_buf(),
        note: f("note"),
        open: true,
        releases_open: true,
        ..Default::default()
    }
}

/// The server, its state filled, and the tokens of the readers.
pub async fn serve(
    iss: &str,
    owner_only: bool,
    readers: &[(String, Vec<String>)],
    helper: &str,
) -> (Server, Vec<String>, SqlitePool) {
    let dir = tempfile::tempdir().unwrap();
    let at = |p: &str| dir.path().join(p);
    let hub = at("hub");
    hub_files(&hub);
    reports(&hub);
    let list = json!({"org": "example-org", "repos": ["open-app"], "at": now()});
    write(&at("public-repos.json"), &list);
    write(&at("architecture.json"), &architecture());
    write(
        &at(&format!("jobs/ci-test/{}.json", w("job-file"))),
        &json!({}),
    );
    let mut auth = cfg(iss);
    auth.owner_only = owner_only;
    let config = warte::config::Config {
        way: Some(way(&at("way"))),
        names: Some(warte::names::NamesConfig {
            org: "example-org".into(),
            api_url: "http://127.0.0.1:9".into(),
        }),
        hub: Some(
            serde_json::from_value(json!({"udp": "127.0.0.1:0", "allow": ["127.0.0.1"],
                "data_dir": hub.to_str().unwrap(), "org": "example-org", "probe_self": false}))
            .unwrap(),
        ),
        temper: Some(toml::from_str("host = \"example-vps\"").unwrap()),
        jobs: Some(warte::config::JobsConfig {
            dir: at("jobs"),
            expected: None,
            hosts: Default::default(),
        }),
        // a chain down to the repository whose jobs wait, so the view draws it
        repo_dependencies: serde_json::from_value(json!([
            {"repo": w("dependency-repo"), "depends_on": [w("dependency-on")]},
            {"repo": w("dependency-on"), "depends_on": [w("hub-queued-repo")]}
        ]))
        .unwrap(),
        architecture: Some(warte::config::ArchitectureConfig {
            file: at("architecture.json").to_str().unwrap().into(),
        }),
        db_path: at("state.db"),
        ca_cert_path: at("ca.pem"),
        ca_key_path: at("ca-key.pem"),
        auth: Some(auth),
        ..Default::default()
    };
    let db = warte::db::Database::connect(&config.db_path).await.unwrap();
    let pool = db.pool().clone();
    let mut state = warte::server::build_state(config, db).unwrap();

    // set here, after the start, so that nothing polls an account
    let key = at("app.pem");
    std::fs::write(
        &key,
        pem(
            "PRIVATE KEY",
            include_bytes!("../fixtures/oidc-test-rsa.pk8"),
        ),
    )
    .unwrap();
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&key, std::fs::Permissions::from_mode(0o600)).unwrap();
    }
    let app: warte::ghtoken::GithubAppConfig = toml::from_str(&format!(
        "app_id = 1\ninstallation_id = 2\naccount = \"example-org\"\nkey_path = {:?}\napi_base = \"http://127.0.0.1:9\"\n",
        key.display().to_string()
    ))
    .unwrap();
    let store = warte::ghtoken::Store::new(pool.clone());
    state.github_tokens = Some(Arc::new(
        warte::ghtoken::Broker::new(app.clone(), store, dir.path()).unwrap(),
    ));
    state.config.github_app = Some(app);
    let push: warte::wfchange::config::WorkflowPushConfig = toml::from_str(&format!(
        "app_id = 99\napp_slug = \"example-push\"\nkey_path = {:?}\napi_base = \"http://127.0.0.1:9\"\ngit_base = \"http://127.0.0.1:9\"\nowner_login = \"{}\"\nhelper_agent = \"{helper}\"\nrp_id = \"tower.example\"\norigin = \"https://tower.example\"\nallowed_signers = \"/nonexistent/signers\"\n[[installation]]\naccount = \"example-org\"\ninstallation_id = 5\n[[approver]]\nid = \"cGhvbmU\"\npublic_key = \"\"\nlabel = \"{}\"\n",
        key.display().to_string(),
        w("push-owner"),
        w("push-label"),
    ))
    .unwrap();
    state.config.workflow_push = Some(push.clone());
    state.workflow_push = Some(Arc::new(warte::wfchange::service::Service::new(
        push,
        warte::wfchange::store::Store::new(pool.clone()),
        at("scratch"),
        None,
    )));
    state.config.lanes = Some(warte::lanes::LanesConfig {
        shadow_lanes: 0,
        ..Default::default()
    });
    state.config.owner_actions = Some(
        serde_json::from_value(json!({"account": "example-org", "owner": "u1",
            "merge_repos": [repo("review-merge-repo")]}))
        .unwrap(),
    );
    let news = warte::news::NewsConfig {
        interval_s: 86_400,
        sources: vec![warte::news::Source {
            id: w("news-source"),
            url: format!("https://news.example/{}", w("news-url")),
        }],
    };
    let news = warte::news::News::new(news, pool.clone());
    *news.status.lock().unwrap() = vec![warte::news::SourceStatus {
        id: w("news-source"),
        url: format!("https://news.example/{}", w("news-url")),
        last_poll: Some(iso(now())),
        result: Some(w("news-result")),
        entries: 1,
        new: 1,
    }];
    state.news = Some(Arc::new(news));
    let data = dir.path().to_str().unwrap();
    state.briefing = Some(Arc::new(briefing(data)));
    state.triage = Some(Arc::new(triage(data)));
    state.config.alert_triage = Some(warte::alerttriage::TriageConfig {
        mode: warte::alerttriage::Mode::Shadow,
    });
    let (reviews, outside) = accounts();
    state.reviews = Some(Arc::new(Mutex::new(reviews)));
    state.outside = Some(Arc::new(Mutex::new(outside)));
    state.routing = Some(Arc::new(Mutex::new(routing())));
    state.status = Arc::new(warte::status::StatusClient::new("http://127.0.0.1:9"));
    let stored = warte::temper::Stored {
        received_at: now(),
        at: now(),
        host: "example-vps".into(),
        report: serde_json::from_value(compliance()).unwrap(),
    };
    assert!(state.temper.as_ref().unwrap().record(stored).unwrap());
    let board = &state.hub.as_ref().unwrap().requeue;
    let ejected = |n: &str, run: u64, at: i64, only: bool| warte::requeue::Ejection {
        repo: w(&format!("requeue-{n}-repo")),
        pr: 3,
        run,
        att: 1,
        at,
        pool: "p".into(),
        passed: false,
        only_not_acquired: only,
    };
    board.set_head(7, SHA);
    let t = now();
    board.update(
        &[
            ejected("offer", 7, t - 60, true),
            ejected("stopped", 8, t - 120, true),
            ejected("stopped", 9, t - 60, false),
        ],
        t,
    );
    // a branch without a trace, fixed since
    for missing in [true, false] {
        let branch = w("trace-branch");
        state
            .trace
            .record(&w("trace-repo"), Some(&branch), missing, t);
    }

    database(&pool).await;
    // a Done of the owner that is still held, and cards an agent could not send
    let done: warte::owneractions::Done = serde_json::from_value(json!({"schema_version": 1,
        "id": "action-open", "resolved_by": "owner", "at": iso(t), "note": w("held-note")}))
    .unwrap();
    state.held_done.hold(VICTIM.into(), done, t);
    let beat = json!({"unsent": 2, "unsent_since": t - 600});
    state.unsent_cards.heard(VICTIM, &beat, t);
    let mut tokens = vec![];
    for (n, (name, rights)) in readers.iter().enumerate() {
        put(
            &pool,
            "agents",
            json!({"id": format!("reader-{n}"), "name": name,
            "identity_type": "notice", "public_key": "", "instance_id": "i"}),
        )
        .await;
        tokens.push(state.tokens.issue_token(name, rights.clone()).unwrap());
    }
    let app = warte::server::build_router(state);
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", l.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    (Server::at(dir, base), tokens, pool)
}

/// The columns that hold no free text, and what they hold.
const NOT_FREE_TEXT: &[(&str, &str)] = &[
    ("access_policies.id", "id"),
    ("access_policies.agent_id", "id"),
    ("access_policies.granted_at", "time"),
    ("access_policies.revoked_at", "time"),
    ("access_policies.version_vector", "counters"),
    ("access_policy_tombstones.id", "id"),
    ("access_policy_tombstones.policy_id", "id"),
    ("access_policy_tombstones.agent_id", "id"),
    ("access_policy_tombstones.revoked_at", "time"),
    ("access_policy_tombstones.instance_id", "id"),
    ("access_policy_tombstones.version_vector", "counters"),
    ("agent_data.id", "id"),
    ("agent_data.agent_id", "id"),
    ("agent_data.data_type", "kind"),
    ("agent_data.captured_at", "time"),
    ("agent_data.instance_id", "id"),
    ("agent_data.version_vector", "counters"),
    ("agent_github.updated_at", "time"),
    ("agents.id", "id"),
    ("agents.identity_type", "kind"),
    ("agents.public_key", "key"),
    ("agents.cert_pem", "certificate"),
    ("agents.cert_expires_at", "time"),
    ("agents.last_heartbeat", "time"),
    ("agents.health_status", "state"),
    ("agents.heartbeat_status", "state"),
    ("agents.instance_id", "id"),
    ("agents.created_at", "time"),
    ("agents.updated_at", "time"),
    ("agents.version_vector", "counters"),
    ("alert_triage.id", "id"),
    ("alert_triage.verdict", "state"),
    ("alert_triage.owner", "state"),
    ("attention_schedules.updated_at", "time"),
    ("day_verdicts.subject", "note or goal"),
    ("displays.id", "id"),
    ("displays.key_hash", "hash"),
    ("lane_finding_events.from_status", "state"),
    ("lane_finding_events.to_status", "state"),
    ("lane_findings.severity", "state"),
    ("lane_findings.status", "state"),
    ("lane_findings.fix_commit", "commit id"),
    ("lane_heads.head_sha", "commit id"),
    ("lanes.head_sha", "commit id"),
    ("lanes.status", "state"),
    ("news_items.published", "time"),
    ("news_items.hash", "hash"),
    ("news_items.first_seen", "time"),
    ("news_items.state", "state"),
    ("news_items.state_at", "time"),
    ("owner_action_state.id", "id"),
    ("owner_action_state.state", "state"),
    ("probe_tokens.token_sha256", "hash"),
    ("queue_done.updated_at", "time"),
    ("reports.kind", "kind"),
    ("reports.received_at", "time"),
    ("security_baseline.accepted_at", "time"),
    ("security_findings.severity", "state"),
    ("security_findings.first_seen", "time"),
    ("security_findings.last_seen", "time"),
    ("telemetry_sa.k_id", "key id"),
    ("telemetry_sa.created_at", "time"),
    ("wf_challenges.challenge", "random"),
    ("wf_challenges.head_sha", "commit id"),
    ("wf_challenges.bundle_digest", "hash"),
    ("wf_claims.step", "state"),
    ("wf_credentials.id", "key id"),
    ("wf_items.base_sha", "commit id"),
    ("wf_items.head_sha", "commit id"),
    ("wf_items.bundle_digest", "hash"),
    ("wf_items.state", "state"),
    ("wf_log.prev_hash", "hash"),
    ("wf_log.hash", "hash"),
];

/// Formats in the source that name no stored row: files, answers, other
/// tables. A new one is planted or added here.
const NOT_A_ROW: &[(&str, &str)] = &[
    ("architecture.v1", "the architecture file, planted as one"),
    ("seam-check.v1", "the reports table, planted there"),
    ("security-findings.v1", "the security tables, planted there"),
    ("skill-usage.v1", "the skills file, planted there"),
    ("temper-report.v1", "temper's report, planted there"),
    ("temper-report.v2", "the next form of temper's report"),
    ("week-questions.v1", "the four fixed questions in an inbox"),
];

/// Every text of an attachment is marked. The patterns name every field, so a
/// new one does not compile here until it is planted.
fn attachment_is_marked() {
    use warte::decisions::attach::{parse, Attachment, Page, Step};
    let row = rows().into_iter().find(|r| r.1 == "notice-attachment.v1");
    let a = parse(&row.expect("an attachment").2.to_string()).unwrap();
    let Attachment {
        schema_version: _,
        notice_id: _,
        revision: _,
        steps,
        page,
    } = a;
    let Step { label, note } = steps[0].clone();
    let Page { title, markdown } = page.expect("a page");
    let texts = [label, note, title, markdown];
    assert_eq!(
        texts,
        ["step", "note", "title", "page"].map(|n| w(&format!("attached-{n}")))
    );
}

/// Every column and every kind of row holds a marked word or is on a list.
pub async fn complete(pool: &SqlitePool) {
    attachment_is_marked();
    let tables: Vec<String> = sqlx::query_scalar(
        "SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%' AND name NOT LIKE '_sqlx_%'",
    )
    .fetch_all(pool)
    .await
    .unwrap();
    assert!(tables.len() > 40, "{tables:?}");
    let (mut open, mut seen) = (vec![], BTreeSet::new());
    for t in &tables {
        let q = format!("SELECT name, type FROM pragma_table_info('{t}')");
        let cols: Vec<(String, String)> = sqlx::query_as(sqlx::AssertSqlSafe(q))
            .fetch_all(pool)
            .await
            .unwrap();
        for (c, kind) in cols {
            if kind.to_ascii_uppercase().contains("INT") {
                continue;
            }
            let name = format!("{t}.{c}");
            let q =
                format!("SELECT COUNT(*) FROM \"{t}\" WHERE CAST(\"{c}\" AS TEXT) LIKE '%zq7-%'");
            let n: i64 = sqlx::query_scalar(sqlx::AssertSqlSafe(q))
                .fetch_one(pool)
                .await
                .unwrap();
            let listed = NOT_FREE_TEXT.iter().any(|(x, _)| *x == name);
            if listed == (n > 0) {
                open.push(format!("{name}: {n} marked, listed: {listed}"));
            }
            seen.insert(name);
        }
    }
    for (c, _) in NOT_FREE_TEXT {
        if !seen.contains(*c) {
            open.push(format!("{c}: no such column"));
        }
    }
    assert!(
        open.is_empty(),
        "mark these columns or say what they hold: {open:#?}"
    );

    // the kinds an agent's row can have, as the source writes them
    let mut kinds = BTreeSet::new();
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut dirs = vec![root.join("src"), root.join("crates/warte-check/src")];
    while let Some(d) = dirs.pop() {
        for e in std::fs::read_dir(d).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                dirs.push(p);
            } else if p.extension().is_some_and(|x| x == "rs") {
                let text = std::fs::read_to_string(&p).unwrap();
                for s in text.split('"').filter(|s| s.len() < 60) {
                    let version = |v: &str| !v.is_empty() && v.bytes().all(|b| b.is_ascii_digit());
                    if let Some((n, v)) = s.rsplit_once(".v") {
                        if version(v) && n.bytes().all(|b| b.is_ascii_lowercase() || b == b'-') {
                            kinds.insert(s.to_string());
                        }
                    }
                }
                for s in text.split("data_type = '").skip(1) {
                    kinds.insert(s.split('\'').next().unwrap().to_string());
                }
            }
        }
    }
    let stored: BTreeSet<&str> = rows().iter().map(|r| r.1).collect();
    let open: Vec<&String> = kinds
        .iter()
        .filter(|k| stored.contains(k.as_str()) == NOT_A_ROW.iter().any(|(n, _)| n == k))
        .collect();
    assert!(kinds.len() > 15, "{kinds:?}");
    assert!(
        open.is_empty(),
        "plant a row of this kind or say why there is none: {open:?}"
    );
}
