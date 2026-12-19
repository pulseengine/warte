//! `warte agent action post` and `warte agent action list`
//! (REQ-OWNERACT-001): the session's side, with its own warte token. The
//! intake rules run here first, so a session learns why at once, and again in
//! warte, which is the one that counts.

use super::{Action, OwnerAction};
use crate::cli::{AgentConn, OwnerActionCommands};
use crate::routing::client::post;
use serde_json::Value;

pub async fn run(cmd: OwnerActionCommands) -> i32 {
    match cmd {
        OwnerActionCommands::Post {
            action,
            repo,
            machine,
            command,
            link,
            why,
            done_when,
            unblocks,
            reversible,
            waits_on,
            after,
            expect_sha,
            conn,
        } => {
            let Some(action) = Action::parse(&action) else {
                eprintln!("warte agent action post: action: not one this warte knows");
                return 1;
            };
            let a = OwnerAction {
                schema_version: version(
                    action,
                    unblocks.is_some() || reversible.is_some() || !waits_on.is_empty(),
                    !after.is_empty() || expect_sha.is_some(),
                ),
                action,
                repo,
                machine,
                command,
                url: link,
                why,
                done_when,
                posted_by: None,
                unblocks,
                reversible: reversible.map(|r| r == "yes"),
                waits_on,
                after,
                expect_sha,
            };
            // the GHE host is warte's to know: an https url on another host
            // is checked there
            if let Err(e) = a.check(None).or_else(|e| {
                let https = a.url.as_deref().is_some_and(|u| u.starts_with("https://"));
                if e.starts_with("url:") && https {
                    super::DoneWhen::parse(&a.done_when)
                } else {
                    Err(e)
                }
            }) {
                eprintln!("warte agent action post: {e}");
                return 1;
            }
            if let Err(e) = a.check_visible() {
                eprintln!("warte agent action post: {e}");
                return 1;
            }
            post_one(conn, &a).await
        }
        OwnerActionCommands::List { format, conn } => list(conn, &format).await,
        OwnerActionCommands::Withdraw { id, reason, conn } => {
            let body = serde_json::json!({"id": id, "reason": reason});
            match post(conn, "owner-actions/withdraw", body).await {
                Ok(v) => {
                    let by = v["resolved_by"].as_str().map(|b| format!(" by {b}"));
                    println!(
                        "{} {}{}",
                        v["id"].as_str().unwrap_or(""),
                        v["status"].as_str().unwrap_or(""),
                        by.unwrap_or_default()
                    );
                    0
                }
                Err((code, why)) => {
                    eprintln!("warte agent action withdraw: {why}");
                    code
                }
            }
        }
    }
}

/// The schema version a post needs: 3 with `after`, `expect_sha`, label or
/// tag-go; 2 with any v2 field; else 1, so v1 and v2 posts stay as they were.
pub fn version(action: Action, v2_fields: bool, v3_fields: bool) -> u32 {
    if v3_fields || matches!(action, Action::Label | Action::TagGo) {
        3
    } else if v2_fields {
        2
    } else {
        1
    }
}

async fn post_one(conn: AgentConn, a: &OwnerAction) -> i32 {
    let body = serde_json::to_value(a).unwrap_or(Value::Null);
    match post(conn, "owner-actions", body).await {
        Ok(v) => {
            println!(
                "{} {}",
                v["id"].as_str().unwrap_or(""),
                v["status"].as_str().unwrap_or("")
            );
            0
        }
        Err((code, why)) => {
            eprintln!("warte agent action post: {why}");
            code
        }
    }
}

/// The text form: one line per item, open first.
pub fn text(items: &[Value]) -> String {
    let mut out = String::new();
    for i in items {
        let state = match i["resolved"]["resolved_by"].as_str() {
            Some("withdrawn") => format!(
                "withdrawn at {}: {}",
                i["resolved"]["at"].as_str().unwrap_or(""),
                i["resolved"]["reason"].as_str().unwrap_or("")
            ),
            Some(by) => {
                // REQ-OWNERACT-021: the owner's result and note
                let mut s = format!(
                    "done by {by} at {}",
                    i["resolved"]["at"].as_str().unwrap_or("")
                );
                if i["resolved"]["outcome"] == "failed" {
                    s.push_str(", didn't work");
                }
                if let Some(n) = i["resolved"]["note"].as_str() {
                    s.push_str(&format!(", note: {}", n.replace('\n', "\n    ")));
                }
                s
            }
            None => {
                let mut s = match (i["state"].as_str(), i["waiting_on"].as_str()) {
                    (Some("blocked"), Some(w)) => format!("open, blocked on {w}"),
                    (Some("stale"), Some(w)) => format!("open, stale: {w}"),
                    (Some("stale"), None) => "open, stale".into(),
                    _ => "open".into(),
                };
                // older than 7 days, as before v3
                if i["stale"] == true && i["state"] != "stale" {
                    s.push_str(", stale");
                }
                s
            }
        };
        out.push_str(&format!(
            "{}  {} {} on {}: {}  [{state}]\n",
            i["id"].as_str().unwrap_or(""),
            i["action"].as_str().unwrap_or(""),
            i["repo"].as_str().unwrap_or(""),
            i["machine"].as_str().unwrap_or(""),
            i["why"].as_str().unwrap_or(""),
        ));
    }
    out
}

async fn list(conn: AgentConn, format: &str) -> i32 {
    match post(conn, "owner-actions/list", serde_json::json!({})).await {
        Ok(v) => {
            if format == "json" {
                println!("{}", serde_json::to_string(&v).unwrap_or_default());
            } else {
                print!(
                    "{}",
                    text(v["items"].as_array().map(Vec::as_slice).unwrap_or(&[]))
                );
            }
            0
        }
        Err((code, why)) => {
            eprintln!("warte agent action list: {why}");
            code
        }
    }
}
