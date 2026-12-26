//! Steps and a background page for a decision (REQ-DECIDE-014): the row
//! `notice-attachment.v1`, kept apart from the notice so that an older
//! notice.py never sees a field it does not know.
//!
//! The page is Markdown from an agent, so it is data: [`markdown`] escapes
//! every text, writes only the tags listed there, and links only to https.

use serde::Deserialize;
use serde_json::Value;

pub const KIND: &str = "notice-attachment.v1";
pub const LABEL_MAX: usize = 40;
pub const NOTE_MAX: usize = 120;
pub const TITLE_MAX: usize = 100;
pub const PAGE_MAX: usize = 20_000;

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Step {
    pub label: String,
    #[serde(default)]
    pub note: String,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Page {
    pub title: String,
    pub markdown: String,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Attachment {
    pub schema_version: u64,
    pub notice_id: String,
    pub revision: u64,
    #[serde(default)]
    pub steps: Vec<Step>,
    #[serde(default)]
    pub page: Option<Page>,
}

/// The attachment, or why it is refused.
pub fn parse(content: &str) -> Result<Attachment, String> {
    let a: Attachment = serde_json::from_str(content).map_err(|e| e.to_string())?;
    let line = |what: &str, s: &str, max: usize| {
        if s.chars().count() > max {
            Err(format!("{what}: at most {max} characters"))
        } else if s.chars().any(char::is_control) {
            Err(format!("{what}: one line"))
        } else {
            Ok(())
        }
    };
    if a.schema_version != 1 {
        return Err("schema_version: 1".into());
    }
    if a.notice_id.is_empty() || a.notice_id.len() > super::NOTICE_ID_MAX {
        return Err("notice_id: the id of the decision".into());
    }
    if a.revision == 0 {
        return Err("revision: 1 or more".into());
    }
    if a.steps.is_empty() && a.page.is_none() {
        return Err("give steps, a page, or both".into());
    }
    if !a.steps.is_empty() && !(2..=6).contains(&a.steps.len()) {
        return Err("steps: 2 to 6".into());
    }
    for s in &a.steps {
        if s.label.trim().is_empty() {
            return Err("steps.label: not empty".into());
        }
        line("steps.label", &s.label, LABEL_MAX)?;
        line("steps.note", &s.note, NOTE_MAX)?;
    }
    if let Some(p) = &a.page {
        if p.title.trim().is_empty() || p.markdown.trim().is_empty() {
            return Err("page: a title and text".into());
        }
        line("page.title", &p.title, TITLE_MAX)?;
        if p.markdown.chars().count() > PAGE_MAX {
            return Err(format!("page.markdown: at most {PAGE_MAX} characters"));
        }
    }
    Ok(a)
}

/// The attachment for this revision among the agent's own rows, newest
/// first: the exact revision, else the latest earlier one.
pub fn choose(rows: &[String], id: &str, revision: u64) -> Option<Attachment> {
    let mut best: Option<Attachment> = None;
    for a in rows.iter().filter_map(|c| parse(c).ok()) {
        if a.notice_id == id
            && a.revision <= revision
            && best.as_ref().is_none_or(|b| a.revision > b.revision)
        {
            best = Some(a);
        }
    }
    best
}

/// The attachment of each open decision, keyed by the notice id. Only rows
/// the asking agent posted itself count.
pub async fn of(
    pool: &sqlx::SqlitePool,
    open: &[super::Decision],
) -> Result<std::collections::BTreeMap<String, Attachment>, sqlx::Error> {
    let mut out = std::collections::BTreeMap::new();
    for d in open {
        let (Some(id), Some(rev)) = (d.notice["id"].as_str(), d.notice["revision"].as_u64()) else {
            continue;
        };
        let rows: Vec<(String,)> = sqlx::query_as(
            "SELECT content FROM agent_data WHERE agent_id = ? AND data_type = ? \
             AND CASE WHEN json_valid(content) THEN json_extract(content, '$.notice_id') = ? ELSE 0 END \
             ORDER BY captured_at DESC LIMIT 20",
        )
        .bind(&d.agent_row)
        .bind(KIND)
        .bind(id)
        .fetch_all(pool)
        .await?;
        let rows: Vec<String> = rows.into_iter().map(|r| r.0).collect();
        if let Some(a) = choose(&rows, id, rev) {
            out.insert(id.to_string(), a);
        }
    }
    Ok(out)
}

fn minutes(text: &str) -> String {
    let m = (text.split_whitespace().count() as u64)
        .div_ceil(super::WPM)
        .max(1);
    format!("{m} minute{}", if m == 1 { "" } else { "s" })
}

/// The mark on the one-line card: that there is background, and how long.
pub fn chip(a: Option<&Attachment>) -> String {
    a.and_then(|a| a.page.as_ref())
        .map(|p| {
            format!(
                r#"<span class="at-chip">Background, {}</span>"#,
                minutes(&p.markdown)
            )
        })
        .unwrap_or_default()
}

/// The steps, drawn as boxes in a row, and the folded page.
pub fn html(a: Option<&Attachment>, n: &Value) -> String {
    let esc = crate::dashboard::fleet::esc;
    let Some(a) = a else {
        return String::new();
    };
    let old = if Some(a.revision) == n["revision"].as_u64() {
        ""
    } else {
        r#"<p class="at-old" role="note">Background not updated for this revision.</p>"#
    };
    let steps: String = a
        .steps
        .iter()
        .map(|s| {
            let note = if s.note.is_empty() {
                String::new()
            } else {
                format!("<span>{}</span>", esc(&s.note))
            };
            format!("<li><b>{}</b>{note}</li>", esc(&s.label))
        })
        .collect();
    let steps = if steps.is_empty() {
        steps
    } else {
        format!(r#"<p class="d-lbl">What would happen</p><ol class="at-steps">{steps}</ol>"#)
    };
    let page = a
        .page
        .as_ref()
        .map(|p| {
            format!(
                r#"<details class="at-page"><summary>Background: {} <span class="dim">{}</span></summary><div class="at-text">{}</div></details>"#,
                esc(&p.title),
                minutes(&p.markdown),
                markdown(&p.markdown)
            )
        })
        .unwrap_or_default();
    format!("{old}{steps}{page}")
}

/// Text with `code`, **bold** and [links](https://...); all else escaped.
fn inline(mut s: &str) -> String {
    let esc = crate::dashboard::fleet::esc;
    let mut out = String::new();
    while let Some(i) = s.find(['`', '*', '[']) {
        out.push_str(&esc(&s[..i]));
        let rest = &s[i..];
        // what the mark opens, and the text after it
        let hit = if let Some(r) = rest.strip_prefix('`') {
            r.split_once('`')
                .filter(|(c, _)| !c.is_empty())
                .map(|(c, after)| (format!("<code>{}</code>", esc(c)), after))
        } else if let Some(r) = rest.strip_prefix("**") {
            r.split_once("**")
                .filter(|(b, _)| !b.is_empty())
                .map(|(b, after)| (format!("<strong>{}</strong>", inline(b)), after))
        } else if let Some(r) = rest.strip_prefix('[') {
            link(r)
        } else {
            None
        };
        match hit {
            Some((h, after)) => {
                out.push_str(&h);
                s = after;
            }
            None => {
                let n = if rest.starts_with("**") { 2 } else { 1 };
                out.push_str(&esc(&rest[..n]));
                s = &rest[n..];
            }
        }
    }
    out.push_str(&esc(s));
    out
}

/// `text](https://...)` as a link that names its host, so the text can't
/// pass for another address.
fn link(r: &str) -> Option<(String, &str)> {
    let esc = crate::dashboard::fleet::esc;
    let end = r.find(['[', ']'])?;
    let target = r[end..].strip_prefix("](")?;
    let stop = target.find(|c: char| c == ')' || c.is_whitespace() || c.is_control())?;
    let (url, after) = (&target[..stop], target[stop..].strip_prefix(')')?);
    let host = url
        .strip_prefix("https://")?
        .split(['/', '?', '#'])
        .next()?;
    let plain = !host.is_empty()
        && host
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | ':'));
    (end > 0 && plain).then(|| {
        (
            format!(
                r#"<a href="{}" target="_blank" rel="noopener noreferrer">{}</a> <span class="dim">({})</span>"#,
                esc(url),
                esc(&r[..end]),
                esc(host)
            ),
            after,
        )
    })
}

/// `- text`, `* text` or `1. text`: whether numbered, and the text.
fn item(l: &str) -> Option<(bool, &str)> {
    let l = l.trim_start();
    if let Some(t) = l.strip_prefix("- ").or_else(|| l.strip_prefix("* ")) {
        return Some((false, t));
    }
    let digits = l.chars().take_while(char::is_ascii_digit).count();
    (1..=3)
        .contains(&digits)
        .then(|| l[digits..].strip_prefix(". "))
        .flatten()
        .map(|t| (true, t))
}

fn heading(l: &str) -> Option<(usize, &str)> {
    let n = l.chars().take_while(|c| *c == '#').count();
    (1..=6)
        .contains(&n)
        .then(|| l[n..].strip_prefix(' '))
        .flatten()
        .map(|t| (n, t.trim()))
}

fn cells(l: &str) -> Option<Vec<&str>> {
    let t = l.trim().strip_prefix('|')?;
    Some(
        t.strip_suffix('|')
            .unwrap_or(t)
            .split('|')
            .map(str::trim)
            .collect(),
    )
}

fn rule(l: &str) -> bool {
    cells(l).is_some_and(|c| {
        c.iter()
            .all(|x| x.contains('-') && x.chars().all(|c| matches!(c, '-' | ':')))
    })
}

/// The small part of Markdown a background page needs: headings, paragraphs,
/// lists, quotes, tables, fenced code, and [`inline`]. Anything else, HTML
/// and images included, shows as the text it is.
pub fn markdown(src: &str) -> String {
    let esc = crate::dashboard::fleet::esc;
    let lines: Vec<&str> = src.lines().collect();
    let starts = |i: usize| {
        let l = lines[i];
        l.trim().is_empty()
            || l.starts_with("```")
            || l.starts_with('>')
            || heading(l).is_some()
            || item(l).is_some()
            || (cells(l).is_some() && lines.get(i + 1).is_some_and(|n| rule(n)))
    };
    let mut out = String::new();
    let mut i = 0;
    while i < lines.len() {
        let l = lines[i];
        if l.trim().is_empty() {
            i += 1;
        } else if l.starts_with("```") {
            let end = (i + 1..lines.len())
                .find(|j| lines[*j].starts_with("```"))
                .unwrap_or(lines.len());
            out.push_str(&format!(
                "<pre><code>{}</code></pre>",
                esc(&lines[i + 1..end].join("\n"))
            ));
            i = end + 1;
        } else if let Some((n, t)) = heading(l) {
            let tag = if n <= 2 { "h5" } else { "h6" };
            out.push_str(&format!("<{tag}>{}</{tag}>", inline(t)));
            i += 1;
        } else if let Some((numbered, _)) = item(l) {
            let tag = if numbered { "ol" } else { "ul" };
            out.push_str(&format!("<{tag}>"));
            while let Some((_, t)) = lines
                .get(i)
                .and_then(|l| item(l))
                .filter(|(n, _)| *n == numbered)
            {
                let mut text = t.to_string();
                i += 1;
                while i < lines.len() && lines[i].starts_with(' ') && !starts(i) {
                    text.push(' ');
                    text.push_str(lines[i].trim());
                    i += 1;
                }
                out.push_str(&format!("<li>{}</li>", inline(&text)));
            }
            out.push_str(&format!("</{tag}>"));
        } else if l.starts_with('>') {
            let mut text = Vec::new();
            while let Some(t) = lines.get(i).and_then(|l| l.strip_prefix('>')) {
                text.push(t.trim());
                i += 1;
            }
            out.push_str(&format!(
                "<blockquote>{}</blockquote>",
                inline(&text.join(" "))
            ));
        } else if starts(i) {
            let row = |l: &str, tag: &str| {
                let c: String = cells(l)
                    .unwrap_or_default()
                    .iter()
                    .map(|c| format!("<{tag}>{}</{tag}>", inline(c)))
                    .collect();
                format!("<tr>{c}</tr>")
            };
            out.push_str(&format!(
                r#"<div class="scroll"><table class="data-table"><thead>{}</thead><tbody>"#,
                row(l, "th")
            ));
            i += 2;
            while lines.get(i).is_some_and(|l| cells(l).is_some()) {
                out.push_str(&row(lines[i], "td"));
                i += 1;
            }
            out.push_str("</tbody></table></div>");
        } else {
            let mut text = vec![l.trim()];
            i += 1;
            while i < lines.len() && !starts(i) {
                text.push(lines[i].trim());
                i += 1;
            }
            out.push_str(&format!("<p>{}</p>", inline(&text.join(" "))));
        }
    }
    out
}
