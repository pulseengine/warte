//! Owner actions (REQ-OWNERACT-001..003, warte#254, seam
//! notice-warte/owner-actions): every action only the owner can take, posted
//! by the session that needs it with `warte agent action post`, listed in the
//! signed-in My actions view, resolved by warte when its `done_when` holds or
//! by the owner's button, and reported back as `owner-action-done.v1` on the
//! posting agent. The rules here are pure functions over the stored rows.

pub mod client;
pub mod resolve;

pub use warte_check::owner_action::*;

/// `[owner_actions]`: the App installation (account) whose repositories warte
/// reads to resolve owner actions itself (REQ-OWNERACT-004). Without it warte
/// falls back to `[routing]`'s account; without either, the owner's Done
/// button is the only resolution.
#[derive(Debug, Clone, serde::Deserialize, serde::Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct OwnerActionsConfig {
    pub account: String,
}

impl OwnerActionsConfig {
    /// An error names the field, never its value.
    pub fn check(&self) -> Result<(), String> {
        if self.account.trim().is_empty() {
            return Err(
                "[owner_actions] account: the App installation's account is required".into(),
            );
        }
        Ok(())
    }
}

/// The startup check of `[owner_actions]`: a non-empty account, and
/// `[github_app]` to read with.
pub fn check_config(config: &crate::Config) -> Result<(), String> {
    let Some(o) = &config.owner_actions else {
        return Ok(());
    };
    o.check()?;
    if config.github_app.is_none() {
        return Err("[owner_actions] needs [github_app]: warte reads with the App".into());
    }
    Ok(())
}

/// The account the resolver reads, `[owner_actions]` first, then `[routing]`;
/// None when neither is set or `[github_app]` is missing.
pub fn resolver_account(config: &crate::Config) -> Option<String> {
    config.github_app.as_ref()?;
    config
        .owner_actions
        .as_ref()
        .map(|o| o.account.clone())
        .or_else(|| config.routing.as_ref().map(|r| r.account.clone()))
        .filter(|a| !a.trim().is_empty())
}

use serde::Serialize;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

/// One accepted action, with the agents row it was posted under.
#[derive(Debug, Clone, Serialize)]
pub struct Item {
    #[serde(skip)]
    pub agent_row: String,
    pub id: String,
    pub received_at: String,
    #[serde(flatten)]
    pub action: OwnerAction,
    #[serde(skip)]
    pub done_when: DoneWhen,
    pub stale: bool,
    pub red: Vec<&'static str>,
    /// Set once resolved.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resolved: Option<Done>,
}

/// Every stored action, sorted into open and resolved, with the refused rows
/// counted by reason (their text is never kept).
#[derive(Debug, Clone, Default, Serialize)]
pub struct Folded {
    pub open: Vec<Item>,
    pub resolved: Vec<Item>,
    pub refused: BTreeMap<String, usize>,
}

fn epoch(rfc3339: &str) -> Option<i64> {
    chrono::DateTime::parse_from_rfc3339(rfc3339)
        .ok()
        .map(|t| t.timestamp())
}

/// `rows` and `dones` are (agents row id, content). A resolution counts only
/// on the agents row the action was posted under, so no agent closes another
/// agent's item. Oldest first.
pub fn fold(
    rows: &[(String, Value)],
    dones: &[(String, Value)],
    ghe_host: Option<&str>,
    now: i64,
) -> Folded {
    let mut done: BTreeMap<(String, String), Done> = BTreeMap::new();
    for (agent, v) in dones {
        if let Ok(d) = serde_json::from_value::<Done>(v.clone()) {
            if d.schema_version == SCHEMA_VERSION {
                done.entry((agent.clone(), d.id.clone())).or_insert(d);
            }
        }
    }
    let mut out = Folded::default();
    let mut seen = BTreeSet::new();
    let mut items: Vec<Item> = vec![];
    for (agent, v) in rows {
        let s: Stored = match serde_json::from_value(v.clone()) {
            Ok(s) => s,
            Err(_) => {
                *out.refused.entry("not an owner action".into()).or_default() += 1;
                continue;
            }
        };
        let dw = match s.item.check(ghe_host) {
            Ok(d) => d,
            Err(e) => {
                let reason = e.split(':').next().unwrap_or("invalid").to_string();
                *out.refused.entry(reason).or_default() += 1;
                continue;
            }
        };
        if !seen.insert((agent.clone(), s.id.clone())) {
            continue;
        }
        let stale = epoch(&s.received_at).is_some_and(|t| now - t > STALE_DAYS * 86_400);
        items.push(Item {
            resolved: done.get(&(agent.clone(), s.id.clone())).cloned(),
            agent_row: agent.clone(),
            id: s.id,
            received_at: s.received_at,
            red: red_marks(&s.item.command),
            action: s.item,
            done_when: dw,
            stale,
        });
    }
    items.sort_by(|a, b| a.received_at.cmp(&b.received_at).then(a.id.cmp(&b.id)));
    for i in items {
        if i.resolved.is_some() {
            out.resolved.push(i);
        } else {
            out.open.push(i);
        }
    }
    out
}

/// The open item a new action merges into, if any.
pub fn duplicate_of<'a>(open: &'a [Item], new: &OwnerAction, dw: &DoneWhen) -> Option<&'a Item> {
    let key = new.dedup_key(dw);
    open.iter()
        .find(|i| i.action.dedup_key(&i.done_when) == key)
}

/// Open items by machine label, `any` last, each group oldest first.
pub fn by_machine(open: &[Item]) -> Vec<(String, Vec<&Item>)> {
    let mut g: BTreeMap<(bool, String), Vec<&Item>> = BTreeMap::new();
    for i in open {
        let m = i.action.machine.clone();
        g.entry((m == "any", m)).or_default().push(i);
    }
    g.into_iter().map(|((_, m), v)| (m, v)).collect()
}

/// The owner's resolution of an open item, or why not.
pub fn mark_done(open: &[Item], id: &str, now_rfc3339: &str) -> Result<(String, Done), String> {
    if id.is_empty() || id.len() > 80 {
        return Err("id: not an owner action id".into());
    }
    let Some(i) = open.iter().find(|i| i.id == id) else {
        return Err("id: no open owner action".into());
    };
    Ok((
        i.agent_row.clone(),
        Done {
            schema_version: SCHEMA_VERSION,
            id: id.to_string(),
            resolved_by: ResolvedBy::Owner,
            at: now_rfc3339.to_string(),
        },
    ))
}

/// The GHE web host named by `[github] api_url`, if it is not github.com:
/// `https://api.<tenant>.ghe.com` gives `<tenant>.ghe.com`, a GHES
/// `https://<host>/api/v3` gives `<host>`.
pub fn ghe_host(api_url: Option<&str>) -> Option<String> {
    let u = api_url?.strip_prefix("https://")?;
    let (host, path) = u.split_once('/').unwrap_or((u, ""));
    if host.eq_ignore_ascii_case("api.github.com") {
        return None;
    }
    if let Some(h) = host
        .strip_prefix("api.")
        .filter(|h| h.ends_with(".ghe.com"))
    {
        return Some(h.to_ascii_lowercase());
    }
    path.starts_with("api/v3")
        .then(|| host.to_ascii_lowercase())
}

/// The My actions view: open items by machine, each command verbatim with a
/// copy button, a done button for the owner.
pub fn view(f: &Folded, agent_names: &BTreeMap<String, String>, csrf: &str) -> String {
    let esc = crate::dashboard::fleet::esc;
    let refused = if f.refused.is_empty() {
        String::new()
    } else {
        let parts: Vec<String> = f
            .refused
            .iter()
            .map(|(r, n)| format!("{n} × {}", esc(r)))
            .collect();
        format!(
            r#"<p class="dim">Not shown, because they break the intake rules: {}.</p>"#,
            parts.join(", ")
        )
    };
    if f.open.is_empty() {
        return format!(
            r#"<div class="overview"><h2>My actions</h2><p class="empty">Nothing waits for you.</p>{refused}</div>"#
        );
    }
    let groups: String = by_machine(&f.open)
        .into_iter()
        .map(|(m, items)| {
            let cards: String = items
                .iter()
                .map(|i| {
                    let a = &i.action;
                    let agent = agent_names
                        .get(&i.agent_row)
                        .map(String::as_str)
                        .unwrap_or(&i.agent_row);
                    let posted_by = a
                        .posted_by
                        .as_deref()
                        .filter(|p| *p != agent)
                        .map(|p| format!(r#" · says it is “{}”"#, esc(p)))
                        .unwrap_or_default();
                    let marks: String = i
                        .red
                        .iter()
                        .map(|r| format!(r#" <span class="mark red">{r}</span>"#))
                        .collect();
                    let link = a
                        .url
                        .as_deref()
                        .map(|u| {
                            format!(
                                r#" · <a href="{}" rel="noopener noreferrer" target="_blank">open</a>"#,
                                esc(u)
                            )
                        })
                        .unwrap_or_default();
                    format!(
                        r#"<li class="owner-action{}" data-id="{}"><p><b>{}</b> {} — {}{}{}</p><p class="dim">from {}{} · {} · done when {}</p><pre class="command"><code>{}</code></pre><p><button type="button" class="btn-small" data-copy>Copy</button> <span class="mark">runs as you</span>{} <button type="button" class="btn-small" data-done>Done</button></p><p class="status" role="status"></p></li>"#,
                        if i.stale { " stale" } else { "" },
                        esc(&i.id),
                        a.action.as_str(),
                        esc(&a.repo),
                        esc(&a.why),
                        if i.stale { r#" <span class="mark">stale</span>"# } else { "" },
                        link,
                        esc(agent),
                        posted_by,
                        esc(&i.received_at),
                        esc(&a.done_when),
                        esc(&a.command),
                        marks,
                    )
                })
                .collect();
            format!(r#"<h3>{}</h3><ul class="owner-actions">{cards}</ul>"#, esc(&m))
        })
        .collect();
    format!(
        r#"<div class="overview" id="owner-actions" data-csrf="{csrf}"><h2>My actions</h2><p>What the agents need you to do, by machine. A command is shown, never run; read it before you paste it.</p>{groups}{refused}<script>
(function () {{
  var root = document.getElementById("owner-actions");
  if (!root) return;
  root.querySelectorAll("li.owner-action").forEach(function (li) {{
    var s = li.querySelector(".status");
    li.querySelector("button[data-copy]").addEventListener("click", function () {{
      var t = li.querySelector("pre.command code").textContent;
      if (navigator.clipboard) navigator.clipboard.writeText(t).then(function () {{ s.textContent = "Copied."; }}, function () {{ s.textContent = "Copy failed; select the text."; }});
    }});
    li.querySelector("button[data-done]").addEventListener("click", function () {{
      fetch("api/owner-actions/done", {{method: "POST", headers: {{"Content-Type": "application/json", "X-Warte-CSRF": root.dataset.csrf}}, body: JSON.stringify({{id: li.dataset.id}})}})
        .then(function (r) {{ return r.text().then(function (t) {{ s.textContent = r.ok ? "Done." : t; if (r.ok) li.querySelectorAll("button").forEach(function (x) {{ x.disabled = true; }}); }}); }})
        .catch(function () {{ s.textContent = "Could not reach warte."; }});
    }});
  }});
}})();
</script></div>"#,
        csrf = esc(csrf),
    )
}
