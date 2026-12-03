//! `warte agent action post` and `warte agent action list`
//! (REQ-OWNERACT-001): the session's side, with its own warte token. The
//! intake rules run here first, so a session learns why at once, and again in
//! warte, which is the one that counts.

use super::{Action, OwnerAction, SCHEMA_VERSION};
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
            conn,
        } => {
            let v2 = unblocks.is_some() || reversible.is_some() || !waits_on.is_empty();
            let Some(action) = Action::parse(&action) else {
                eprintln!("warte agent action post: action: not one this warte knows");
                return 1;
            };
            let a = OwnerAction {
                schema_version: if v2 {
                    super::ACTION_SCHEMA_MAX
                } else {
                    SCHEMA_VERSION
                },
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
            post_one(conn, &a).await
        }
        OwnerActionCommands::List { format, conn } => list(conn, &format).await,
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
            Some(by) => format!(
                "done by {by} at {}",
                i["resolved"]["at"].as_str().unwrap_or("")
            ),
            None if i["stale"] == true => "open, stale".into(),
            None => "open".into(),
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
