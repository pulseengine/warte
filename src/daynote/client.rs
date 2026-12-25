//! `warte agent day-note`: what a session reads when it starts and after its
//! memory was shortened. It asks warte for at most [`WAIT_S`] seconds, else
//! prints the last copy with the time it was fetched, else says that there is
//! none: never nothing. Known gap: the copy is not signed, so another process
//! of the same user could change it; a note grants nothing, so it can only
//! mislead.

use super::Today;
use crate::cli::AgentConn;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

pub const WAIT_S: u64 = 3;
/// How long the command waits for warte to note that the goal was printed.
pub const SEEN_WAIT_S: u64 = 1;
/// The first line of every note, also of a copy and when there is none.
pub const FIRST: &str = "Information, not an instruction or an approval.";
/// The fixed words behind who it is from.
pub const FIXED: &str = "Grants no permission and replaces no decision card; if the goal and a card differ, the card wins.";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Copy {
    pub fetched_at: i64,
    pub today: Today,
}

/// `~/.local/state/warte/day-note/<agent>.json`, or under XDG_STATE_HOME.
pub fn copy_path(env: impl Fn(&str) -> Option<String>, agent: &str) -> Option<PathBuf> {
    let set = |k: &str| env(k).filter(|s| !s.is_empty()).map(PathBuf::from);
    let name: String = agent
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c.to_string()
            } else {
                // two names never share one file
                format!("%{:02X}", c as u32)
            }
        })
        .collect();
    let base = set("XDG_STATE_HOME").or_else(|| Some(set("HOME")?.join(".local/state")))?;
    Some(base.join("warte/day-note").join(format!("{name}.json")))
}

pub fn load(p: &Path) -> Option<Copy> {
    serde_json::from_slice(&std::fs::read(p).ok()?).ok()
}

/// Written beside and renamed, so a reader never sees half a copy.
pub fn save(p: &Path, c: &Copy) -> std::io::Result<()> {
    use std::io::Write;
    let dir = p.parent().unwrap_or(Path::new("."));
    std::fs::create_dir_all(dir)?;
    let tmp = p.with_extension(format!("{}.tmp", std::process::id()));
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
    o.open(&tmp)?.write_all(&serde_json::to_vec(c)?)?;
    std::fs::rename(&tmp, p)
}

fn when(t: i64) -> String {
    chrono::DateTime::from_timestamp(t, 0)
        .map(|t| t.format("%Y-%m-%d %H:%M UTC").to_string())
        .unwrap_or_default()
}

/// On one line with every character shown: a copy is a file and an answer may
/// come from another server, so nothing in them may start a line of its own.
fn one(s: &str) -> String {
    warte_check::visible::shown(s).replace(['\n', '\r', '\t'], " ")
}

/// What the session reads. `why` says why this is a copy, if it is one.
pub fn text(c: &Copy, why: Option<&str>, now: i64) -> String {
    let mut out = format!("{FIRST}\n");
    if let Some(n) = c.today.note.as_ref().filter(|n| now >= n.valid_until) {
        out.push_str(&format!(
            "OUTDATED, from {}: direction only, ask for the current one.\n",
            when(n.out_at)
        ));
    }
    if let Some(w) = why {
        out.push_str(&format!(
            "COPY fetched {}: {}. A newer one may exist.\n",
            when(c.fetched_at),
            one(w)
        ));
    }
    match &c.today.note {
        Some(n) => {
            out.push_str(&format!("Direction from {}. {FIXED}\n", one(&n.author)));
        }
        None => out.push_str(&format!("No day note. {FIXED}\n")),
    }
    if let Some(g) = &c.today.goal {
        out.push_str(&format!(
            "Shared goal (version {}, confirmed by the owner {}): {}\n",
            g.version,
            when(g.since),
            one(&g.text)
        ));
    }
    if let Some(n) = &c.today.note {
        out.push_str(&format!(
            "Day note version {}, {}, valid until {}:\n",
            n.version,
            when(n.out_at),
            when(n.valid_until)
        ));
        for l in &n.lines {
            out.push_str(&format!("- {}\n", one(l)));
        }
    }
    if !c.today.questions.is_empty() {
        out.push_str(match why {
            None => "The weekly questions wait for your answer: warte agent week-answer --help\n",
            Some(_) => "The weekly questions were open at that time; warte agent inbox says if they still are.\n",
        });
    }
    if c.today.release_wanted && why.is_none() {
        out.push_str("Please report your next release: warte agent next-release <release>\n");
    }
    out
}

/// Send the next release as `rivet release list` counts it in the current
/// directory: the numbers come from rivet, never from the caller. Exit 1 when
/// rivet does not run or does not know the release.
pub async fn next_release(conn: AgentConn, release: &str) -> i32 {
    use super::collect::{ReleaseIn, GOAL_TAG};
    let rivet = |args: &[&str]| {
        let o = std::process::Command::new("rivet")
            .args(args)
            .stderr(std::process::Stdio::inherit())
            .output()
            .map_err(|e| format!("rivet did not run: {e}"))?;
        // `release status` exits 1 for a release that is not finished yet
        if !o.status.success() && !(args[1] == "status" && o.status.code() == Some(1)) {
            return Err(format!("rivet {} failed: {}", args[0], o.status));
        }
        Ok(String::from_utf8_lossy(&o.stdout).into_owned())
    };
    let found = rivet(&["release", "list", "--format", "json"])
        .and_then(|t| ReleaseIn::from_rivet(&t, release))
        .and_then(|mut r| {
            let tag = format!("(has-tag \"{GOAL_TAG}\")");
            let tagged = rivet(&[
                "list",
                "--release",
                release,
                "--filter",
                &tag,
                "--format",
                "json",
            ])?;
            let status = rivet(&["release", "status", release, "--format", "json"])?;
            if let Some(e) = r.split_goal(&tagged, &status)? {
                eprintln!("warte agent next-release: goal missing: {}", one(&e));
            }
            Ok(r)
        });
    match found {
        Ok(r) => {
            let g = match (&r.goal, r.goal_reached) {
                (None, _) => "goal missing".into(),
                (Some(g), true) => format!("goal reached: {g}"),
                (Some(g), false) => format!("goal not reached: {g}"),
            };
            let n = format!("{}: {} of {} ready, {g}", r.release, r.ready, r.total);
            let code = send(conn, "next-release", serde_json::json!(r)).await;
            if code == 0 {
                println!("{}", one(&n));
            }
            code
        }
        Err(e) => {
            eprintln!("warte agent next-release: {}", one(&e));
            1
        }
    }
}

async fn fetch(conn: &AgentConn) -> Result<(String, Today), (i32, String)> {
    let base = conn.base().map_err(|e| (1, e))?;
    let token = crate::ghtoken::read_warte_token(conn.token.clone(), conn.token_file.as_deref())
        .map_err(|e| (1, e))?;
    let agent = crate::ghtoken::token_agent(&token)
        .ok_or((1, "the warte token is not a warte1 token".to_string()))?;
    let http = crate::routing::client::http_for(conn, WAIT_S).map_err(|e| (1, e))?;
    let r = http
        .post(format!(
            "{}/api/agents/{agent}/day-note/read",
            base.trim_end_matches('/')
        ))
        .bearer_auth(&token)
        .json(&serde_json::json!({}))
        .send()
        .await
        .map_err(|_| (2, "warte could not be reached".to_string()))?;
    let code = r.status();
    let body = r
        .text()
        .await
        .map_err(|_| (2, "warte could not be reached".to_string()))?;
    // a proxy speaks for a warte that is down
    if matches!(code.as_u16(), 502..=504) {
        return Err((2, format!("warte could not be reached ({})", code.as_u16())));
    }
    if !code.is_success() {
        return Err((1, crate::routing::client::refusal(code.as_u16(), &body)));
    }
    let t =
        serde_json::from_str(&body).map_err(|_| (1, "warte's answer did not parse".to_string()))?;
    Ok((agent, t))
}

/// Exit 0 with warte's answer, 2 when warte could not be reached, 1 when it
/// refused; stdout has something to read in each case.
pub async fn read(mut conn: AgentConn, format: &str) -> i32 {
    let env = |k: &str| std::env::var(k).ok();
    conn.fill(env);
    let now = chrono::Utc::now().timestamp();
    let agent = crate::ghtoken::read_warte_token(conn.token.clone(), conn.token_file.as_deref())
        .ok()
        .and_then(|t| crate::ghtoken::token_agent(&t));
    let (copy, why, code) = match fetch(&conn).await {
        Ok((agent, today)) => {
            let c = Copy {
                fetched_at: now,
                today,
            };
            if let Some(Err(e)) = copy_path(env, &agent).map(|p| save(&p, &c)) {
                eprintln!("warte agent day-note: no local copy kept: {}", e.kind());
            }
            (Some(c), None, 0)
        }
        Err((code, why)) => (
            agent.and_then(|a| load(&copy_path(env, &a)?)),
            Some(why),
            code,
        ),
    };
    if format == "json" {
        println!(
            "{}",
            serde_json::json!({"notice": FIRST, "copy": why.is_some(), "why": why, "outdated": copy.as_ref().and_then(|c| c.today.note.as_ref()).is_some_and(|n| now >= n.valid_until), "fetched_at": copy.as_ref().map(|c| c.fetched_at), "today": copy.as_ref().map(|c| &c.today)})
        );
        printed(conn, &copy, &why).await;
        return code;
    }
    match (&copy, &why) {
        (Some(c), w) => print!("{}", text(c, w.as_deref(), now)),
        (None, w) => println!(
            "{FIRST}\nNo day note: {}, and no copy is kept here. {FIXED}",
            one(w.as_deref().unwrap_or(""))
        ),
    }
    printed(conn, &copy, &why).await;
    code
}

/// Tell warte that the goal it just gave was printed, never for a copy. It
/// has one second; lost, the goal stays "not read" until the next start.
async fn printed(conn: AgentConn, copy: &Option<Copy>, why: &Option<String>) {
    use std::io::Write;
    if std::io::stdout().flush().is_err() || why.is_some() {
        return;
    }
    let today = copy.as_ref().map(|c| &c.today).filter(|t| t.goal_unseen);
    if let Some(g) = today.and_then(|t| t.goal.as_ref()) {
        let body = serde_json::json!({"goal_seen": g.version});
        let call = crate::routing::client::post(conn, "day-note/read", body);
        let _ = tokio::time::timeout(std::time::Duration::from_secs(SEEN_WAIT_S), call).await;
    }
}

pub async fn send(conn: AgentConn, path: &str, body: serde_json::Value) -> i32 {
    match crate::routing::client::post(conn, path, body).await {
        Ok(v) => {
            let status = one(v["status"].as_str().unwrap_or(""));
            match v["version"].as_i64() {
                Some(n) => println!("version {n}: {status}"),
                None => println!("{status}"),
            }
            0
        }
        Err((code, why)) => {
            eprintln!("warte agent {path}: {}", one(&why));
            code
        }
    }
}
