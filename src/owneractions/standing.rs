//! The steps that are open but no longer apply (REQ-OWNERACT-031).

use super::{Folded, Item};
use crate::dashboard::fleet::esc;
use std::collections::BTreeMap;

fn count(n: usize, one: &str, many: &str) -> Option<String> {
    match n {
        0 => None,
        1 => Some(format!("1 {one}")),
        n => Some(format!("{n} {many}")),
    }
}

/// Why a step no longer applies, in words.
fn why_outdated(i: &Item) -> &'static str {
    match i.waiting_on.as_deref() {
        Some(w) if w.starts_with("superseded by ") => "replaced by a newer step",
        Some(_) => "its branch has moved on",
        None => "it no longer applies",
    }
}

/// The steps that are open but no longer apply: counted, and named on a
/// click. No command, link or button, so that nobody does one by mistake.
pub fn outdated(f: &Folded, agent_names: &BTreeMap<String, String>, now: i64) -> String {
    let all: Vec<&Item> = f.open.iter().filter(|i| i.is_stale()).collect();
    let Some(n) = count(all.len(), "outdated step", "outdated steps") else {
        return String::new();
    };
    let rows: String = all
        .iter()
        .map(|i| {
            let agent = agent_names.get(&i.agent_row).unwrap_or(&i.agent_row);
            format!(
                r#"<li><b>{} {}</b> — {} · {} · from {}, posted {}</li>"#,
                esc(i.action.action.as_str()),
                esc(&i.action.repo),
                esc(&i.action.why),
                why_outdated(i),
                esc(agent),
                crate::timefmt::ago_html_ts(&i.received_at, now),
            )
        })
        .collect();
    format!(
        r#"<details class="oa-outdated"><summary>{n} not listed</summary><p class="dim">You don't need to do anything here. The agent that posted a step can withdraw it.</p><ul>{rows}</ul></details>"#
    )
}
