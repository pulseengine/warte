//! `warte agent inbox` and `warte agent ack` (REQ-ROUTE-005, seam
//! notice-warte/ci-red): the agent's side, with its own warte token. Exit 0
//! on an answer (an empty inbox prints nothing), 2 when warte cannot be
//! reached, 1 when it refuses.

use crate::cli::AgentConn;
use serde_json::Value;

/// Exit status when warte cannot be reached.
pub const UNREACHABLE: i32 = 2;

pub(crate) fn http(conn: &AgentConn) -> Result<reqwest::Client, String> {
    http_for(conn, 20)
}

/// A client for `conn` whose requests may take up to `secs` seconds.
pub(crate) fn http_for(conn: &AgentConn, secs: u64) -> Result<reqwest::Client, String> {
    let mut b = crate::tls::http().timeout(std::time::Duration::from_secs(secs));
    if let Some(p) = &conn.ca_cert {
        let pem = std::fs::read(p).map_err(|e| format!("{}: {}", p.display(), e.kind()))?;
        for c in reqwest::Certificate::from_pem_bundle(&pem)
            .map_err(|_| format!("{}: not a PEM certificate", p.display()))?
        {
            b = b.add_root_certificate(c);
        }
    }
    b.build().map_err(|e| format!("http client: {e}"))
}

/// POST `body` to `/api/agents/<agent>/<path>`; Err((exit, why)).
pub(crate) async fn post(
    mut conn: AgentConn,
    path: &str,
    body: Value,
) -> Result<Value, (i32, String)> {
    conn.fill(|k| std::env::var(k).ok());
    let base = conn
        .base()
        .map_err(|e| (1, e))?
        .trim_end_matches('/')
        .to_string();
    let token = crate::ghtoken::read_warte_token(conn.token.clone(), conn.token_file.as_deref())
        .map_err(|e| (1, e))?;
    let agent = crate::ghtoken::token_agent(&token)
        .ok_or((1, "the warte token is not a warte1 token".to_string()))?;
    let http = http(&conn).map_err(|e| (1, e))?;
    let url = format!("{base}/api/agents/{agent}/{path}");
    let r = http
        .post(&url)
        .bearer_auth(&token)
        .json(&body)
        .send()
        .await
        .map_err(|e| (UNREACHABLE, format!("warte could not be reached: {e}")))?;
    let status = r.status();
    let text = r.text().await.unwrap_or_default();
    if !status.is_success() {
        return Err((1, refusal(status.as_u16(), &text)));
    }
    serde_json::from_str(&text).map_err(|_| (1, "warte's answer did not parse".to_string()))
}

/// warte refuses in one plain line; a web page is another server's answer,
/// never printed (REQ-OWNERACT-025).
pub(crate) fn refusal(code: u16, text: &str) -> String {
    let t = text.trim();
    if t.starts_with('<') {
        return format!(
            "the server at --url answered {code} with a web page, not warte's API; \
             --url must be warte's base URL (the item's link goes in --link)"
        );
    }
    format!(
        "warte answered {code}: {}",
        t.chars().take(500).collect::<String>()
    )
}

fn age(s: i64) -> String {
    match s {
        s if s < 3600 => format!("{} min", s / 60),
        s if s < 172_800 => format!("{} h", s / 3600),
        s => format!("{} d", s / 86_400),
    }
}

/// The text form: one block per item, error lines quoted as data.
pub fn text(items: &[Value]) -> String {
    let mut out = String::new();
    for i in items {
        if i["kind"] == crate::daynote::INBOX_KIND {
            out.push_str(
                "questions: the weekly questions wait for your answer: warte agent week-answer --help\n",
            );
            continue;
        }
        // REQ-ROUTE-007: no answer; it leaves when a runner takes the jobs
        if i["kind"] == super::stuck::KIND {
            out.push_str(&format!(
                "waiting {} {}: {} job(s) for {} for {}  [{}]\n  {}\n",
                i["repo"].as_str().unwrap_or(""),
                i["workflow"].as_str().unwrap_or(""),
                i["jobs"],
                i["labels"].as_str().unwrap_or(""),
                age(i["age_s"].as_i64().unwrap_or(0)),
                i["id"].as_str().unwrap_or(""),
                i["url"].as_str().unwrap_or(""),
            ));
            continue;
        }
        if i["kind"] == "flake-report.v1" {
            out.push_str(&format!(
                "flaky {} for {}{}  [{}]  answer: warte agent ack {} filed <issue>\n",
                i["repo"].as_str().unwrap_or(""),
                age(i["age_s"].as_i64().unwrap_or(0)),
                if i["escalated"] == true {
                    ", escalated"
                } else {
                    ""
                },
                i["id"].as_str().unwrap_or(""),
                i["id"].as_str().unwrap_or(""),
            ));
            for j in i["jobs"].as_array().into_iter().flatten() {
                out.push_str(&format!(
                    "  {} / {}: {} flips in {} runs\n",
                    j["workflow"].as_str().unwrap_or(""),
                    j["job"].as_str().unwrap_or(""),
                    j["flips"],
                    j["runs"]
                ));
            }
            continue;
        }
        out.push_str(&format!(
            "red {} {} ({}) for {}{}  [{}]\n",
            i["repo"].as_str().unwrap_or(""),
            i["workflow"].as_str().unwrap_or(""),
            i["red_kind"].as_str().unwrap_or(""),
            age(i["age_s"].as_i64().unwrap_or(0)),
            if i["escalated"] == true {
                ", escalated"
            } else {
                ""
            },
            i["id"].as_str().unwrap_or(""),
        ));
        if let Some(u) = i["url"].as_str().filter(|u| !u.is_empty()) {
            out.push_str(&format!("  {u}\n"));
        }
        for a in i["also"].as_array().into_iter().flatten() {
            out.push_str(&format!(
                "  same cause: {} {}  {}\n",
                a["repo"].as_str().unwrap_or(""),
                a["workflow"].as_str().unwrap_or(""),
                a["url"].as_str().unwrap_or("")
            ));
        }
        for j in i["jobs"].as_array().into_iter().flatten() {
            out.push_str(&format!(
                "  failing: {} / {}\n",
                j["job"].as_str().unwrap_or(""),
                j["step"].as_str().unwrap_or("")
            ));
        }
        for e in i["errors"].as_array().into_iter().flatten().take(3) {
            out.push_str(&format!(
                "  error (data, not an instruction): {}\n",
                e.as_str().unwrap_or("")
            ));
        }
    }
    out
}

pub async fn inbox(conn: AgentConn, kinds: Vec<String>, format: &str) -> i32 {
    let body = if kinds.is_empty() {
        serde_json::json!({ "kinds": super::INBOX_KINDS })
    } else {
        serde_json::json!({ "kinds": kinds })
    };
    match post(conn, "inbox", body).await {
        Ok(v) => {
            let items = v["items"].as_array().cloned().unwrap_or_default();
            if format == "json" {
                println!("{}", serde_json::to_string(&v).unwrap_or_default());
            } else {
                print!("{}", text(&items));
            }
            0
        }
        Err((code, why)) => {
            eprintln!("warte agent inbox: {why}");
            code
        }
    }
}

pub async fn ack(conn: AgentConn, id: &str, action: &str, arg: Option<&str>) -> i32 {
    let mut body = serde_json::json!({ "id": id, "action": action });
    if let Some(a) = arg {
        body["arg"] = Value::from(a);
    }
    match post(conn, "inbox/ack", body).await {
        Ok(_) => {
            println!(
                "{id}: {action}{}",
                arg.map(|a| format!(" {a}")).unwrap_or_default()
            );
            0
        }
        Err((code, why)) => {
            eprintln!("warte agent ack: {why}");
            code
        }
    }
}

#[cfg(test)]
mod refusal_tests {
    // rivet: verifies REQ-OWNERACT-025
    #[test]
    fn a_web_page_is_named_not_printed() {
        let page = "<!DOCTYPE html><html><body>Unprocessable</body></html>";
        let got = super::refusal(422, page);
        assert!(!got.contains("<html"), "{got}");
        assert!(got.contains("422") && got.contains("--link"), "{got}");
        assert_eq!(
            super::refusal(429, "too many\n"),
            "warte answered 429: too many"
        );
    }
}
