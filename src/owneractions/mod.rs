//! Owner actions (REQ-OWNERACT-001..003, warte#254, seam
//! notice-warte/owner-actions): every action only the owner can take, posted
//! by the session that needs it with `warte agent action post`, listed in the
//! signed-in My actions view, resolved by warte when its `done_when` holds or
//! by the owner's button, and reported back as `owner-action-done.v1` on the
//! posting agent. The rules here are pure functions over the stored rows.

pub mod client;
pub mod held;
pub mod notice;
pub mod pickup;
pub mod priority;
pub mod resolve;
pub mod standing;

/// An open item whose conditions all hold: shown to the owner (REQ-OWNERACT-007).
pub const READY: &str = "ready";
/// An open item waiting on an `after` condition: folded away, no command.
pub const BLOCKED: &str = "blocked";
/// An open push item superseded or whose branch moved: shown to its poster only.
pub const STALE: &str = "stale";
/// A resolved item.
pub const RESOLVED: &str = "resolved";

pub use warte_check::owner_action::*;

/// `[owner_actions]`: the App installation (account) whose repositories warte
/// reads to resolve owner actions itself (REQ-OWNERACT-004), and the
/// repositories where only the owner merges (REQ-OWNERACT-005). Without an
/// account warte falls back to `[routing]`'s; without either, the owner's Done
/// button is the only resolution.
#[derive(Debug, Clone, serde::Deserialize, serde::Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct OwnerActionsConfig {
    #[serde(default)]
    pub account: Option<String>,
    /// Repositories (owner/name) where only the owner merges: their green
    /// pull requests without the auto-merge label are collected into My
    /// actions. Each must also be in `[reviews] highlight_repos`, which is how
    /// warte reads them.
    #[serde(default)]
    pub merge_repos: Vec<String>,
    /// A pull request with this label is merged by a gate, not the owner.
    #[serde(default = "default_automerge")]
    pub automerge_label: String,
    /// The owner's login subject, whose attention schedule times the
    /// "owner actions ready" notice (REQ-OWNERACT-008). Without it, the only
    /// stored schedule when there is exactly one.
    #[serde(default)]
    pub owner: Option<String>,
}

fn default_automerge() -> String {
    "automerge".into()
}

impl OwnerActionsConfig {
    /// An error names the field, never its value.
    pub fn check(&self) -> Result<(), String> {
        if self.account.as_deref().is_some_and(|a| a.trim().is_empty()) {
            return Err(
                "[owner_actions] account: the App installation's account is required".into(),
            );
        }
        if !self.merge_repos.iter().all(|r| check_repo(r).is_ok()) {
            return Err("[owner_actions] merge_repos: each is owner/name".into());
        }
        if self.owner.as_deref().is_some_and(|o| {
            o.trim().is_empty() || o.len() > 200 || o.chars().any(char::is_whitespace)
        }) {
            return Err("[owner_actions] owner: a login subject".into());
        }
        let l = self.automerge_label.trim();
        if l.is_empty() || l.chars().count() > 50 || l.chars().any(char::is_control) {
            return Err("[owner_actions] automerge_label: 1 to 50 characters".into());
        }
        Ok(())
    }

    pub fn merge_rule(&self) -> priority::MergeRule {
        priority::MergeRule {
            repos: self.merge_repos.clone(),
            automerge_label: self.automerge_label.clone(),
        }
    }
}

/// The startup check of `[owner_actions]`: its fields, `[github_app]` when an
/// account is set, and each merge repository in `[reviews] highlight_repos`.
pub fn check_config(config: &crate::Config) -> Result<(), String> {
    let Some(o) = &config.owner_actions else {
        return Ok(());
    };
    o.check()?;
    if o.account.is_some() && config.github_app.is_none() {
        return Err("[owner_actions] needs [github_app]: warte reads with the App".into());
    }
    let read = config
        .reviews
        .as_ref()
        .map(|r| r.highlight_repos.clone())
        .unwrap_or_default();
    if o.merge_repos
        .iter()
        .any(|r| !read.iter().any(|x| x.eq_ignore_ascii_case(r)))
    {
        return Err("[owner_actions] merge_repos: each must also be in [reviews] highlight_repos, which is how warte reads its pull requests".into());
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
        .and_then(|o| o.account.clone())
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
    /// `ready`, `blocked` or `stale` while open, `resolved` once resolved
    /// (REQ-OWNERACT-007). `stale` here is a superseded push; the boolean
    /// `stale` above is an item older than 7 days.
    pub state: String,
    /// Blocked: the first condition that does not hold; stale: why.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub waiting_on: Option<String>,
    /// The parsed `after` conditions (v3).
    #[serde(skip)]
    pub after: Vec<DoneWhen>,
}

impl Item {
    pub fn is_stale(&self) -> bool {
        self.state == STALE
    }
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
        let after = s.item.after_conds().unwrap_or_default();
        let resolved = done.get(&(agent.clone(), s.id.clone())).cloned();
        // until a pass says otherwise: blocked on the first condition
        let (state, waiting_on) = match (&resolved, after.first()) {
            (Some(_), _) => (RESOLVED, None),
            (None, Some(c)) => (BLOCKED, Some(c.to_string())),
            (None, None) => (READY, None),
        };
        items.push(Item {
            resolved,
            state: state.into(),
            waiting_on,
            after,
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

/// The stored states (id → (state, waiting_on)) over the open items; an
/// item without a stored state keeps the one fold gave it.
pub fn apply_states(f: &mut Folded, states: &BTreeMap<String, (String, Option<String>)>) {
    for i in &mut f.open {
        if let Some((s, w)) = states.get(&i.id) {
            if [READY, BLOCKED, STALE].contains(&s.as_str()) {
                i.state = s.clone();
                i.waiting_on = w.clone();
            }
        }
    }
}

/// The open item a new action merges into, if any. A stale item is no
/// longer one: the new action is a new item.
pub fn duplicate_of<'a>(open: &'a [Item], new: &OwnerAction, dw: &DoneWhen) -> Option<&'a Item> {
    let key = new.dedup_key(dw);
    open.iter()
        .filter(|i| !i.is_stale())
        .find(|i| i.action.dedup_key(&i.done_when) == key)
}

/// The most open items an agent may have before a post of this version is
/// refused: 100 for v3, 20 for v1 and v2 (REQ-OWNERACT-007).
pub fn open_cap(schema_version: u32) -> usize {
    if schema_version >= 3 {
        MAX_OPEN_PER_AGENT_V3
    } else {
        MAX_OPEN_PER_AGENT
    }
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
            reason: None,
            outcome: None,
            note: None,
        },
    ))
}

/// The owner's result on their Done (REQ-OWNERACT-021): `outcome` is `done`
/// or `failed`, `note` is checked by [`check_note`]. A plain done with no
/// note stores neither, so it serializes as before.
pub fn with_result(mut d: Done, outcome: Option<&str>, note: Option<&str>) -> Result<Done, String> {
    d.outcome = match outcome {
        None | Some("done") => None,
        Some("failed") => Some(Outcome::Failed),
        Some(_) => return Err("outcome: done or failed".into()),
    };
    if let Some(n) = note {
        check_note(n)?;
        if !n.trim().is_empty() {
            d.note = Some(n.to_string());
        }
    }
    Ok(d)
}

/// What withdrawing an item comes to (REQ-OWNERACT-019).
#[derive(Debug)]
pub enum Withdrawal<'a> {
    /// Store this resolution on this agents row.
    Store(String, Done),
    /// Already resolved: nothing changes; its current resolution.
    Already(&'a Item),
}

/// The posting agent takes back its own item (REQ-OWNERACT-019): `mine` are
/// the agents rows of the token's agent. Err is (HTTP status, reason): 422
/// for a bad reason, 404 for an unknown id, 403 for another agent's item.
pub fn withdraw<'a>(
    f: &'a Folded,
    mine: &BTreeSet<String>,
    id: &str,
    reason: &str,
    now_rfc3339: &str,
) -> Result<Withdrawal<'a>, (u16, String)> {
    check_reason(reason).map_err(|e| (422, e))?;
    if id.is_empty() || id.len() > 80 {
        return Err((404, "id: not an owner action id".into()));
    }
    let Some((i, open)) = f
        .open
        .iter()
        .map(|i| (i, true))
        .chain(f.resolved.iter().map(|i| (i, false)))
        .find(|(i, _)| i.id == id)
    else {
        return Err((404, "id: no owner action".into()));
    };
    if !mine.contains(&i.agent_row) {
        return Err((403, "id: another agent's owner action".into()));
    }
    if !open {
        return Ok(Withdrawal::Already(i));
    }
    Ok(Withdrawal::Store(
        i.agent_row.clone(),
        Done {
            schema_version: SCHEMA_VERSION,
            id: id.to_string(),
            resolved_by: ResolvedBy::Withdrawn,
            at: now_rfc3339.to_string(),
            reason: Some(reason.to_string()),
            outcome: None,
            note: None,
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

/// The My actions view of posted items alone (no collected items, no
/// decisions): what [`ranked_view`] shows with nothing else known.
pub fn view(f: &Folded, agent_names: &BTreeMap<String, String>, csrf: &str) -> String {
    let ctx = priority::Ctx {
        now: crate::hub::now(),
        ..Default::default()
    };
    let chores = chores(f, agent_names, &ctx, vec![]);
    let blocked = blocked_view(f, agent_names);
    ranked_view("", &chores, &blocked, &f.refused, "", csrf, false, "")
}

/// The blocked items, folded (REQ-OWNERACT-007): one line each, what the
/// item is and the condition it waits on. No command and no button: it is
/// not the owner's turn yet. Stale items are in [`standing::outdated`].
pub fn blocked_view(f: &Folded, agent_names: &BTreeMap<String, String>) -> String {
    let esc = crate::dashboard::fleet::esc;
    let blocked: Vec<&Item> = f.open.iter().filter(|i| i.state == BLOCKED).collect();
    if blocked.is_empty() {
        return String::new();
    }
    let lines: String = blocked
        .iter()
        .map(|i| {
            let agent = agent_names
                .get(&i.agent_row)
                .map(String::as_str)
                .unwrap_or(&i.agent_row);
            format!(
                r#"<li class="owner-action-blocked"><b>{} {}</b> — {} · waits on <code>{}</code> · from {}</li>"#,
                esc(i.action.action.as_str()),
                esc(&i.action.repo),
                esc(&i.action.why),
                esc(i.waiting_on.as_deref().unwrap_or("a condition")),
                esc(agent),
            )
        })
        .collect();
    format!(
        r#"<details class="owner-actions-blocked"><summary>{} blocked</summary><ul>{lines}</ul></details>"#,
        blocked.len()
    )
}

/// How long a closed item stays in Recently closed (REQ-OWNERACT-016).
pub const CLOSED_DAYS: i64 = 7;

/// Items closed in the last [`CLOSED_DAYS`], newest first.
pub fn recently_closed(f: &Folded, now: i64) -> Vec<&Item> {
    let mut v: Vec<&Item> = f
        .resolved
        .iter()
        .filter(|i| {
            i.resolved
                .as_ref()
                .and_then(|d| epoch(&d.at))
                .is_some_and(|t| now - t <= CLOSED_DAYS * 86_400)
        })
        .collect();
    v.sort_by(|a, b| {
        let at = |i: &Item| i.resolved.as_ref().map(|d| d.at.clone());
        at(b).cmp(&at(a))
    });
    v
}

/// The closed item the owner may reopen: closed by the owner (not by its
/// condition) within [`CLOSED_DAYS`], with no open item for the same action.
/// Done absorbs, so reopening posts a copy as a new item (REQ-OWNERACT-016).
pub fn reopenable<'a>(f: &'a Folded, id: &str, now: i64) -> Result<&'a Item, String> {
    if id.is_empty() || id.len() > 80 {
        return Err("id: not an owner action id".into());
    }
    let Some(i) = recently_closed(f, now).into_iter().find(|i| i.id == id) else {
        return Err(format!("id: not closed in the last {CLOSED_DAYS} days"));
    };
    match i.resolved.as_ref().map(|d| d.resolved_by) {
        Some(ResolvedBy::Owner) => {}
        Some(ResolvedBy::Withdrawn) => {
            return Err(
                "id: its agent withdrew it; the agent posts it again if it still applies".into(),
            )
        }
        _ => return Err("id: its condition closed it, so it would close again".into()),
    }
    if duplicate_of(&f.open, &i.action, &i.done_when).is_some() {
        return Err("id: it is open again already".into());
    }
    Ok(i)
}

/// The Recently closed tab: what closed, how and when; the owner's own Done
/// can be reopened.
pub fn closed_view(
    f: &Folded,
    agent_names: &BTreeMap<String, String>,
    now: i64,
    owner: bool,
) -> String {
    closed_view_marked(f, agent_names, now, owner, None)
}

/// Pickups by (agents row, key) and the agents' last sign of life.
pub type Marks<'a> = (
    &'a BTreeMap<(String, String), i64>,
    &'a BTreeMap<String, i64>,
);

/// [`closed_view`], each item done by the owner or its condition marked
/// picked up or not (REQ-OWNERACT-024) when `marks` is given.
pub fn closed_view_marked(
    f: &Folded,
    agent_names: &BTreeMap<String, String>,
    now: i64,
    owner: bool,
    marks: Option<Marks>,
) -> String {
    let esc = crate::dashboard::fleet::esc;
    let items = recently_closed(f, now);
    if items.is_empty() {
        return format!(r#"<p class="empty">Nothing closed in the last {CLOSED_DAYS} days.</p>"#);
    }
    let lines: String = items
        .iter()
        .map(|i| {
            let d = i.resolved.as_ref();
            let by_owner = d.map(|d| d.resolved_by) == Some(ResolvedBy::Owner);
            let agent = agent_names
                .get(&i.agent_row)
                .map(String::as_str)
                .unwrap_or(&i.agent_row);
            let how = match d.map(|d| (d.resolved_by, d.reason.as_deref())) {
                Some((ResolvedBy::Owner, _)) => {
                    // REQ-OWNERACT-021: the result and the note
                    let failed = d.and_then(|d| d.outcome) == Some(Outcome::Failed);
                    let note = d
                        .and_then(|d| d.note.as_deref())
                        .map(|n| format!(r#"<pre class="oa-note">{}</pre>"#, esc(n)))
                        .unwrap_or_default();
                    format!(
                        "{}{note}",
                        if failed {
                            r#"<span class="mark red">you marked it: didn't work</span>"#
                        } else {
                            "you marked it done"
                        }
                    )
                }
                Some((ResolvedBy::Withdrawn, r)) => {
                    format!("its agent withdrew it: {}", esc(r.unwrap_or("")))
                }
                _ => "its condition held".to_string(),
            };
            let pickup = match (marks, d) {
                (Some((picked, seen)), Some(d)) if d.resolved_by != ResolvedBy::Withdrawn => {
                    let k = pickup::key(pickup::OWNER_ACTION, &i.id, None);
                    format!(
                        " · {}",
                        pickup::mark_html(
                            picked.get(&(i.agent_row.clone(), k)).copied(),
                            epoch(&d.at).unwrap_or(now),
                            seen.get(&i.agent_row).copied(),
                            now,
                        )
                    )
                }
                _ => String::new(),
            };
            let reopen = if by_owner && owner {
                r#" <button type="button" class="btn-small" data-reopen>Reopen</button>"#
            } else {
                ""
            };
            format!(
                r#"<li class="owner-action-closed" data-id="{}"><b>{} {}</b> — {} · from {} · {how}, {}{pickup}{reopen}<span class="status" role="status"></span></li>"#,
                esc(&i.id),
                esc(i.action.action.as_str()),
                esc(&i.action.repo),
                esc(&i.action.why),
                esc(agent),
                crate::timefmt::ago_html_ts(
                    d.map(|d| d.at.as_str()).unwrap_or(""),
                    now
                ),
            )
        })
        .collect();
    format!(
        r#"<p class="dim">Closed in the last {CLOSED_DAYS} days, newest first. Reopen puts your own Done back on the list as a new item; one its condition closed would close again.</p><ul class="owner-actions-closed">{lines}</ul>"#
    )
}

/// The posted items as ranked chores, merged with the collected ones.
pub fn chores(
    f: &Folded,
    agent_names: &BTreeMap<String, String>,
    ctx: &priority::Ctx,
    collected: Vec<priority::Chore>,
) -> Vec<priority::Chore> {
    let open: Vec<Item> = f.open.iter().filter(|i| !i.is_stale()).cloned().collect();
    let waits = priority::waiting(&open);
    let posted = open
        .iter()
        .filter(|i| i.state == READY)
        .map(|i| {
            let agent = agent_names
                .get(&i.agent_row)
                .map(String::as_str)
                .unwrap_or(&i.agent_row);
            priority::chore(i, agent, &waits, ctx)
        })
        .collect();
    priority::merge(posted, collected)
}

/// My actions (REQ-OWNERACT-002, -005): a count by rank, then Decisions
/// (`decisions`, already rendered), then Chores by machine, each with its rank
/// and the reason, why, what it unblocks and whether it can be undone. A
/// command is shown verbatim with a copy button, never run or linked.
#[allow(clippy::too_many_arguments)] // one rendered part each
pub fn ranked_view(
    decisions: &str,
    chores: &[priority::Chore],
    blocked: &str,
    refused: &BTreeMap<String, usize>,
    closed: &str,
    csrf: &str,
    owner: bool,
    standing: &str,
) -> String {
    let esc = crate::dashboard::fleet::esc;
    // under every tab
    let standing = match standing {
        "" => String::new(),
        s => format!(r#"<div class="oa-standing">{s}</div>"#),
    };
    let refused = if refused.is_empty() {
        String::new()
    } else {
        let parts: Vec<String> = refused
            .iter()
            .map(|(r, n)| format!("{n} × {}", esc(r)))
            .collect();
        format!(
            r#"<p class="dim">Not shown, because they break the intake rules: {}.</p>"#,
            parts.join(", ")
        )
    };
    let mut counts = [0usize; 5];
    for c in chores {
        counts[usize::from(c.prio.rank.min(4))] += 1;
    }
    let summary = if chores.is_empty() {
        String::new()
    } else {
        let parts: Vec<String> = [
            (counts[1], "urgent"),
            (counts[2] + counts[3], "soon"),
            (counts[4], "not urgent"),
        ]
        .iter()
        .filter(|(n, _)| *n > 0)
        .map(|(n, w)| format!("{n} {w}"))
        .collect();
        format!(
            r#"<p class="dim">{} open: {}.</p>"#,
            chores.len(),
            parts.join(", ")
        )
    };
    let groups: String = priority::by_machine(chores)
        .into_iter()
        .map(|(m, items)| {
            let card = |c: &priority::Chore| {
                    let posted_by = c
                        .posted_by
                        .as_deref()
                        .filter(|p| *p != c.from)
                        .map(|p| format!(r#" · says it is “{}”"#, esc(p)))
                        .unwrap_or_default();
                    let marks: String = c
                        .red
                        .iter()
                        .map(|r| format!(r#" <span class="mark red">{r}</span>"#))
                        .collect();
                    // REQ-OWNERACT-018: the GitHub page that does the step,
                    // or the mark that it waits for the computer
                    let link = c
                        .url
                        .as_deref()
                        .map(|u| {
                            format!(
                                r#"<a href="{}" rel="noopener noreferrer" target="_blank">{}</a>"#,
                                esc(u),
                                if u.starts_with("https://") { "open on GitHub ↗" } else { "open" }
                            )
                        })
                        .unwrap_or_default();
                    let (head, kind, rest) = words(c);
                    let why: Vec<String> = [esc(&rest), link]
                        .into_iter()
                        .filter(|s| !s.is_empty())
                        .collect();
                    let why = match why.join(" · ") {
                        w if w.is_empty() => w,
                        w => format!(r#"<span class="oa-dash"> — </span>{w}"#),
                    };
                    let computer = if c.computer {
                        r#" <span class="mark computer">computer needed</span>"#
                    } else {
                        ""
                    };
                    let unblocks = match &c.unblocks {
                        Some(u) => esc(u),
                        None => r#"<span class="mark">not said</span>"#.into(),
                    };
                    let command = c
                        .command
                        .as_deref()
                        .map(|cmd| {
                            format!(
                                r#"<div class="oa-cmd"><pre class="command"><code>{}</code></pre><button type="button" class="btn-small" data-copy>Copy</button></div><p class="oa-marks"><span class="mark">runs as you</span>{computer}{marks}</p>"#,
                                esc(&warte_check::visible::shown_command(cmd))
                            )
                        })
                        .unwrap_or_default();
                    // REQ-DECIDE-012: the steps in words, on the focus page
                    let own = c.done_when.as_deref().is_some_and(|d| d != "manual") || c.id.is_none();
                    let last = if own {
                        "That's all. warte sees it and closes this by itself."
                    } else {
                        "Then press Done here."
                    };
                    let steps = match (&c.command, &c.url) {
                        (Some(_), _) => format!(
                            r#"<p class="d-lbl">What to do</p><ol class="oa-steps"><li>Open a terminal on {}.</li><li>Paste this command:{command}</li><li>{last}</li></ol>"#,
                            esc(&machine(&c.machine))
                        ),
                        (None, Some(u)) if c.lane.is_none() => format!(
                            r#"<p class="d-lbl">What to do</p><ol class="oa-steps"><li>Open <a href="{}" rel="noopener noreferrer" target="_blank">the page that does it</a>.</li><li>{last}</li></ol>"#,
                            esc(u)
                        ),
                        _ => String::new(),
                    };
                    let done = match (&c.id, &c.lane) {
                        (Some(_), _) => r#"<p><button type="button" class="btn-small" data-done>Done</button></p>"#.to_string(),
                        // an adversarial finding: its buttons, for the owner only
                        (None, Some(l)) if owner => {
                            let b: String = l
                                .actions
                                .iter()
                                .map(|a| {
                                    format!(
                                        r#"<button type="button" class="btn-small" data-lane-action="{a}" data-finding="{}">{}</button> "#,
                                        l.finding,
                                        lane_label(a)
                                    )
                                })
                                .collect();
                            format!("<p>{b}</p>")
                        }
                        (None, Some(_)) => r#"<p class="dim">The owner decides it.</p>"#.to_string(),
                        _ => r#"<p class="dim">warte closes it when the condition clears.</p>"#.to_string(),
                    };
                    format!(
                        r#"<li class="owner-action p{}{}{}" data-id="{}"><p class="prio">{}</p><p class="oa-line"><b class="oa-title">{}</b><span class="oa-why">{}</span></p><p class="oa-meta">{}{}{}</p>{steps}{done}<details class="oa-facts"><summary>More: who asked, when, what it unblocks</summary><p class="dim">unblocks: {} · can be undone: {}</p><p class="dim">{} · from {}{} · <span class="age">posted {}</span>{}</p></details><p class="status" role="status"></p></li>"#,
                        c.prio.rank,
                        if c.stale { " stale" } else { "" },
                        if c.computer { " computer" } else { "" },
                        esc(c.id.as_deref().unwrap_or("")),
                        esc(&c.prio.reason),
                        esc(&head),
                        why,
                        if kind.is_empty() {
                            String::new()
                        } else {
                            format!(r#"<span class="oa-kind">{}</span>"#, esc(&kind))
                        },
                        esc(&quiet_line(c, crate::hub::now())),
                        if c.stale { r#" <span class="mark">stale</span>"# } else { "" },
                        unblocks,
                        match c.undo_said {
                            Some(true) => "yes",
                            Some(false) => "no",
                            None => "not said",
                        },
                        esc(&c.title),
                        esc(&c.from),
                        posted_by,
                        crate::timefmt::ago_html_ts(&c.at, crate::hub::now()),
                        c.done_when
                            .as_deref()
                            .filter(|d| *d != "manual")
                            .map(|d| format!(" · done when {}", esc(d)))
                            .unwrap_or_default(),
                    )
            };
            let cards: String = same_words(&items)
                .iter()
                .map(|g| match g.split_first() {
                    Some((c, [])) => card(c),
                    Some((c, older)) => format!(
                        r#"{}<li class="oa-older"><details><summary>{} older with the same reason</summary><ul class="owner-actions">{}</ul></details></li>"#,
                        card(c),
                        older.len(),
                        older.iter().map(|c| card(c)).collect::<String>()
                    ),
                    None => String::new(),
                })
                .collect();
            format!(
                r#"<h4>{}</h4><ul class="owner-actions">{cards}</ul>"#,
                esc(machine(&m).trim_start_matches("the "))
            )
        })
        .collect();
    let chores_html = if chores.is_empty() {
        r#"<h3>Chores</h3><p class="empty">No chore on this list.</p>"#.to_string()
    } else {
        // REQ-OWNERACT-018: hide what only the computer can do
        let phone = if chores.iter().any(|c| c.computer) {
            r#"<p><label><input type="checkbox" data-phone-only> Only what I can do on GitHub from the phone</label></p>"#
        } else {
            ""
        };
        format!(
            r#"<h3>Chores</h3><p>By machine, most urgent first. A command is shown, never run; read it before you paste it.</p>{phone}{summary}{groups}"#
        )
    };
    let focus_js = crate::decisions::focus::js("owner-actions");
    let blocked = if blocked.is_empty() {
        r#"<p class="empty">Nothing is blocked.</p>"#
    } else {
        blocked
    };
    format!(
        r##"<div class="overview" id="owner-actions" data-csrf="{csrf}"><h2>My actions</h2><nav class="oa-tabs" role="tablist" aria-label="My actions">{tabs}</nav><section class="oa-panel" data-tab="decisions" role="tabpanel">{decisions}</section><section class="oa-panel" data-tab="chores" role="tabpanel">{chores_html}{refused}</section><section class="oa-panel" data-tab="blocked" role="tabpanel">{blocked}</section><section class="oa-panel" data-tab="closed" role="tabpanel">{closed}</section>{standing}<script>
{TABS_JS}
{LIVE_JS}
{focus_js}
(function () {{
  var root = document.getElementById("owner-actions");
  if (!root) return;
  var phone = root.querySelector("input[data-phone-only]");
  if (phone) {{
    try {{ phone.checked = localStorage.getItem("warte.myactions.phone") === "1"; }} catch (e) {{}}
    root.classList.toggle("phone-only", phone.checked);
    phone.addEventListener("change", function () {{
      root.classList.toggle("phone-only", phone.checked);
      try {{ localStorage.setItem("warte.myactions.phone", phone.checked ? "1" : "0"); }} catch (e) {{}}
    }});
  }}
  root.querySelectorAll("li.owner-action").forEach(function (li) {{
    var s = li.querySelector(".status");
    var copy = li.querySelector("button[data-copy]");
    if (copy) copy.addEventListener("click", function () {{
      var t = li.querySelector("pre.command code").textContent;
      if (navigator.clipboard) navigator.clipboard.writeText(t).then(function () {{ s.textContent = "Copied."; }}, function () {{ s.textContent = "Copy failed; select the text."; }});
    }});
    var done = li.querySelector("button[data-done]"), kept = li.dataset.note || "";
    if (done) done.addEventListener("click", function () {{
      if (li.querySelector(".oa-form")) return;
      // Open stays usable: the list can be shown while the form is open
      var btns = li.querySelectorAll("button:not(.fx-open)");
      btns.forEach(function (x) {{ x.disabled = true; }});
      // REQ-OWNERACT-021: how it went, with an optional note for the agent
      var form = document.createElement("div");
      form.className = "oa-form";
      var q = document.createElement("p");
      q.textContent = "How did it go? The note goes to the agent; don't paste secrets.";
      var note = document.createElement("textarea");
      note.maxLength = 4000; note.rows = 4; note.className = "oa-note-in";
      note.placeholder = "Optional: what happened, or the output";
      note.value = kept; // after a restart of warte the note is not typed twice
      var row = document.createElement("p");
      function btn(label, cls) {{ var b = document.createElement("button"); b.type = "button"; b.className = "btn-small " + cls; b.textContent = label; row.appendChild(b); row.appendChild(document.createTextNode(" ")); return b; }}
      var ok = btn("Done", "oa-ok"), bad = btn("Didn't work", "oa-failed"), cancel = btn("Cancel", "oa-cancel");
      form.appendChild(q); form.appendChild(note); form.appendChild(row);
      li.insertBefore(form, s);
      note.focus();
      cancel.addEventListener("click", function () {{ form.remove(); btns.forEach(function (x) {{ x.disabled = false; }}); }});
      ok.addEventListener("click", function () {{ start("done"); }});
      bad.addEventListener("click", function () {{ start("failed"); }});
      function start(outcome) {{
      var text = note.value;
      kept = text;
      form.remove();
      // REQ-OWNERACT-027: sent at once; warte keeps it for 10 s
      s.className = "status"; s.textContent = "sending…";
      var body = {{id: li.dataset.id, outcome: outcome, hold: true}};
      if (text.trim()) body.note = text;
      post("done", body, function (t) {{
        var n = 10, seq = 0;
        try {{ var r = JSON.parse(t); n = Number(r.hold_s) || 10; seq = Number(r.seq) || 0; }} catch (e) {{}}
        countdown(outcome, n, !!text.trim(), seq);
      }});
      }}
    }});
    function enable(on) {{ li.querySelectorAll("button:not(.fx-open)").forEach(function (x) {{ x.disabled = !on; }}); }}
    function fail(t) {{ li.classList.remove("held", "failed"); s.className = "status err"; s.textContent = t; enable(true); }}
    function post(path, body, ok, lost) {{
      fetch("api/owner-actions/" + path, {{method: "POST", headers: {{"Content-Type": "application/json", "X-Warte-CSRF": root.dataset.csrf}}, body: JSON.stringify(body)}})
        .then(function (r) {{ return r.text().then(function (t) {{ if (r.ok) ok(t); else fail(t); }}); }})
        .catch(function () {{ if (lost) lost(); else fail("Could not reach warte."); }});
    }}
    function countdown(outcome, left, noted, seq) {{
      var what = outcome === "failed" ? "Didn't work" : "Done";
      li.classList.add("held");
      li.classList.toggle("failed", outcome === "failed");
      enable(false);
      var end = Date.now() + left * 1000, undo = document.createElement("button");
      undo.type = "button"; undo.textContent = "Undo"; undo.className = "btn-small oa-undo";
      s.className = "status"; s.textContent = "";
      var word = document.createTextNode("");
      s.appendChild(word); s.appendChild(undo);
      function show() {{ word.data = (outcome === "failed" ? "✗ " : "✓ ") + what + " · the agent is told in " + Math.max(0, Math.ceil((end - Date.now()) / 1000)) + " s "; }}
      show();
      var tick = setInterval(function () {{
        // a refresh replaced this card: the new one counts down, and warte
        // passes it on without any page
        if (!li.isConnected) {{ clearInterval(tick); return; }}
        if (Date.now() < end) {{ show(); return; }}
        clearInterval(tick); undo.disabled = true;
        // REQ-OWNERACT-022: pinned before the Undo button goes, so the card
        // never shrinks from here on
        var h = root.dataset.fx === "focus" ? 0 : li.getBoundingClientRect().height;
        if (h) {{ li.style.boxSizing = "border-box"; li.style.minHeight = h + "px"; }}
        post("done", {{id: li.dataset.id, held: true, seq: seq}}, function () {{ stub(outcome, noted, h); }}, function () {{
          // warte holds it and passes it on without this page
          s.textContent = "Can't reach warte right now. It has your answer and passes it on by itself.";
        }});
      }}, 1000);
      undo.addEventListener("click", function () {{
        clearInterval(tick); undo.disabled = true;
        post("undo", {{id: li.dataset.id, seq: seq}}, function () {{ li.classList.remove("held", "failed"); s.className = "status"; s.textContent = "Not done."; enable(true); }});
      }});
    }}
    // REQ-OWNERACT-022: the card keeps its place and height as a stub, never
    // removed by a timer, so nothing below it moves
    function stub(outcome, noted, h) {{
      li.classList.remove("held");
      li.classList.add("done", "oa-stub");
      if (h) li.style.height = h + "px";
      while (li.firstChild) li.removeChild(li.firstChild);
      var p = document.createElement("p");
      p.className = "oa-stub-text"; p.setAttribute("role", "status");
      p.textContent = (outcome === "failed" ? "✗ Didn't work" : "✓ Done") + (noted ? " · note sent to the agent" : "") + " · it leaves the list on the next reload";
      li.appendChild(p);
    }}
    // REQ-OWNERACT-033: said again on every load until the next press
    if (li.dataset.unsaved) fail(li.dataset.unsaved);
    if (li.dataset.held) countdown(li.dataset.outcome, Number(li.dataset.held), false, Number(li.dataset.seq));
{lane_js}  }});
  root.querySelectorAll("li.owner-action-closed button[data-reopen]").forEach(function (b) {{
    var li = b.closest("li"), s = li.querySelector(".status");
    b.addEventListener("click", function () {{
      b.disabled = true; s.className = "status"; s.textContent = " sending…";
      fetch("api/owner-actions/reopen", {{method: "POST", headers: {{"Content-Type": "application/json", "X-Warte-CSRF": root.dataset.csrf}}, body: JSON.stringify({{id: li.dataset.id}})}})
        .then(function (r) {{ return r.text().then(function (t) {{
          if (!r.ok) {{ s.className = "status err"; s.textContent = " " + t; b.disabled = false; return; }}
          s.className = "status ok"; s.textContent = " ✓ Reopened: back under Chores";
          setTimeout(function () {{ if (window.htmx) htmx.ajax("GET", "api/dashboard/owner-actions-partial", "#content"); }}, 1500);
        }}); }})
        .catch(function () {{ s.className = "status err"; s.textContent = " Could not reach warte."; b.disabled = false; }});
    }});
  }});
}})();
</script></div>"##,
        csrf = esc(csrf),
        lane_js = if owner { LANE_JS } else { "" },
        tabs = TABS
            .iter()
            .map(|(k, label)| format!(
                r#"<button type="button" role="tab" class="oa-tab" data-tab="{k}">{label} <span class="n"></span><span class="p1" hidden>P1</span></button>"#
            ))
            .collect::<String>(),
    )
}

/// The revision of what My actions lists (REQ-OWNERACT-020): FNV-1a over
/// the keys, never over the page, whose ages change every minute. The page
/// polls it and updates when it changes.
pub fn revision<'a>(keys: impl IntoIterator<Item = &'a str>) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for k in keys {
        for b in k.bytes().chain([0x1f]) {
            h ^= u64::from(b);
            h = h.wrapping_mul(0x0100_0000_01b3);
        }
    }
    format!("{h:016x}")
}

/// The keys of a chore that, when they change, change what the owner sees
/// in its card: which item, its rank, stale, and computer needed.
pub fn chore_key(c: &priority::Chore) -> String {
    format!(
        "c:{}:{}:{}:{}",
        c.id.as_deref()
            .or(c.key.as_deref())
            .unwrap_or(c.title.as_str()),
        c.prio.rank,
        c.stale,
        c.computer
    )
}

/// The My actions page with its revision on the root, for the poll.
pub fn with_rev(html: &str, rev: &str) -> String {
    html.replacen(
        r#"id="owner-actions""#,
        &format!(
            r#"id="owner-actions" data-rev="{}""#,
            crate::dashboard::fleet::esc(rev)
        ),
        1,
    )
}

/// The sublevel of My actions (owner feedback 2026-12-11): one tab per
/// section, in this order.
pub const TABS: [(&str, &str); 4] = [
    ("decisions", "Decisions"),
    ("chores", "Chores"),
    ("blocked", "Blocked"),
    ("closed", "Recently closed"),
];

/// The tabs: each counts what is still open in its section and shows a red
/// P1 mark when one is P1; one section shows at a time, the last chosen tab
/// is remembered, else the first that has anything. Without script every
/// section stays visible. Counts follow Done and answers as cards leave.
const TABS_JS: &str = r##"(function () {
  var root = document.getElementById("owner-actions");
  if (!root) return;
  var sel = {
    decisions: [".decisions .decision:not(.done)", ".decisions .decision.urgent:not(.done)"],
    chores: ["li.owner-action:not(.done)", "li.owner-action.p1:not(.done)"],
    blocked: ["li.owner-action-blocked", null],
    closed: ["li.owner-action-closed", null]
  };
  var tabs = root.querySelectorAll(".oa-tab");
  function panel(k) { return root.querySelector('.oa-panel[data-tab="' + k + '"]'); }
  // writes only what changed: each write is itself a mutation, and an
  // unconditional one fed the observer below forever (REQ-OWNERACT-017)
  function count() {
    tabs.forEach(function (t) {
      var k = t.dataset.tab, p = panel(k), q = sel[k];
      var n = p ? p.querySelectorAll(q[0]).length : 0;
      var el = t.querySelector(".n"), txt = "(" + n + ")";
      if (el.textContent !== txt) el.textContent = txt;
      if (t.dataset.n !== String(n)) t.dataset.n = n;
      var mark = t.querySelector(".p1"), hide = !(q[1] && p && p.querySelector(q[1]));
      if (mark.hidden !== hide) mark.hidden = hide;
    });
  }
  function show(k) {
    tabs.forEach(function (t) { var on = t.dataset.tab === k; t.classList.toggle("on", on); t.setAttribute("aria-selected", on ? "true" : "false"); });
    root.querySelectorAll(".oa-panel").forEach(function (p) { p.classList.toggle("on", p.dataset.tab === k); });
    try { localStorage.setItem("warte.myactions.tab", k); } catch (e) {}
  }
  count();
  // a data attribute, not a class: after a swap htmx puts back the class an
  // element with the same id arrived with, about 20 ms after this script ran
  // (REQ-OWNERACT-026)
  root.dataset.tabbed = "1";
  var saved = null;
  try { saved = localStorage.getItem("warte.myactions.tab"); } catch (e) {}
  var p1 = Array.prototype.filter.call(tabs, function (t) { return !t.querySelector(".p1").hidden; })[0];
  var first = p1 || Array.prototype.filter.call(tabs, function (t) { return Number(t.dataset.n) > 0; })[0];
  show(saved && sel[saved] ? saved : (first ? first.dataset.tab : "decisions"));
  tabs.forEach(function (t) { t.addEventListener("click", function () { show(t.dataset.tab); }); });
  if (window.MutationObserver) new MutationObserver(count).observe(root, {childList: true, subtree: true, attributes: true, attributeFilter: ["class"]});
})();"##;

/// REQ-OWNERACT-020: My actions shows new items without a reload. Every
/// 30 s while visible (and on coming back to the tab), it fetches the page
/// and compares `data-rev`. On a change it updates in place when the owner
/// is idle, keeping tab, phone filter and scroll. Mid-action (an Undo
/// counting down, a click in flight, a note being typed, text selected, a
/// fold open) it only shows a bar; nothing moves until the owner clicks it.
const LIVE_JS: &str = r##"(function () {
  var root = document.getElementById("owner-actions");
  if (!root || !root.dataset.rev) return;
  try {
    var y = sessionStorage.getItem("warte.myactions.y");
    if (y !== null) { sessionStorage.removeItem("warte.myactions.y"); window.scrollTo(0, Number(y)); }
  } catch (e) {}
  var bar = null, busy = false;
  function idle() {
    if (root.querySelector(".oa-undo")) return false;
    // REQ-OWNERACT-022: a done stub or an open result form holds the list still
    if (root.querySelector(".oa-stub, .oa-form")) return false;
    if (root.querySelector("button:disabled")) return false;
    // an answer that did not go through: the message and the note stay
    if (root.querySelector(".decision-status.err:not(:empty), li.owner-action .status.err:not(:empty)")) return false;
    // nor a note typed on a card that is still open, seen or not
    if (Array.prototype.some.call(root.querySelectorAll(".decision:not(.done) input[name=note]"), function (n) { return n.value.trim(); })) return false;
    if (root.querySelector("details[open]")) return false;
    var a = document.activeElement;
    if (a && root.contains(a) && (a.tagName === "TEXTAREA" || (a.tagName === "INPUT" && a.type === "text"))) return false;
    var s = window.getSelection ? window.getSelection() : null;
    if (s && !s.isCollapsed && root.contains(s.anchorNode)) return false;
    return true;
  }
  function swap() {
    try { sessionStorage.setItem("warte.myactions.y", String(window.scrollY)); } catch (e) {}
    if (!window.htmx) return;
    // REQ-OWNERACT-026: if another view opened while this loads, drop it. Only
    // this refresh has the body as its source; a menu click has its button.
    function guard(e) {
      var c = e.detail && e.detail.requestConfig;
      if (!c || c.elt !== document.body || document.body.contains(root)) return;
      e.detail.shouldSwap = false;
      try { sessionStorage.removeItem("warte.myactions.y"); } catch (x) {}
    }
    function off() { document.body.removeEventListener("htmx:beforeSwap", guard); }
    document.body.addEventListener("htmx:beforeSwap", guard);
    htmx.ajax("GET", "api/dashboard/owner-actions-partial", "#content").then(off, off);
  }
  function check() {
    if (busy || document.hidden || !document.body.contains(root)) return;
    busy = true;
    fetch("api/dashboard/owner-actions-partial", {credentials: "same-origin", cache: "no-store"})
      .then(function (r) { return r.ok ? r.text() : ""; })
      .then(function (t) {
        busy = false;
        if (!document.body.contains(root)) return;
        var m = t.match(/data-rev="([0-9a-f]+)"/);
        if (!m || m[1] === root.dataset.rev) return;
        if (idle()) { swap(); return; }
        if (bar) return;
        bar = document.createElement("p");
        bar.className = "oa-new";
        bar.setAttribute("role", "status");
        bar.textContent = "New or changed items. ";
        var b = document.createElement("button");
        b.type = "button"; b.className = "btn-small"; b.textContent = "Show";
        b.addEventListener("click", swap);
        bar.appendChild(b);
        root.insertBefore(bar, root.querySelector(".oa-tabs"));
      }, function () { busy = false; });
  }
  function vis() { if (!document.hidden) check(); }
  var timer = setInterval(function () {
    if (!document.body.contains(root)) { clearInterval(timer); document.removeEventListener("visibilitychange", vis); return; }
    check();
  }, 30000);
  document.addEventListener("visibilitychange", vis);
})();"##;

/// A posted step's `merge org/repo#5` in words, and its project with the owner
/// (REQ-DECIDE-012); none for a title that is already a sentence.
fn kind(title: &str) -> Option<(String, &str)> {
    let (verb, on) = title.split_once(' ')?;
    if on.contains(' ') || !on.contains('/') {
        return None;
    }
    // with its owner: another account can have a project of the same name
    let (repo, pr) = match on.split_once('#') {
        Some((r, n)) => (r, format!("pull request {n}")),
        None => (on, "a pull request".into()),
    };
    let what = match verb {
        "push" => "Push a branch".into(),
        "merge" => format!("Merge {pr}"),
        "review" => format!("Review {pr}"),
        "rerun" => "Run a check again".into(),
        "setting" => "Change a setting".into(),
        "label" => format!("Put a label on {pr}"),
        "tag-go" => "Give the go for a release tag".into(),
        "confirm" => "Confirm a step".into(),
        _ => return None,
    };
    Some((what, repo))
}

/// A headline longer than this many characters is cut at its colon.
const HEAD_LONG: usize = 80;

/// The first sentence of the agent's reason, up to a `;` or a full stop, and
/// the rest of it.
fn first_sentence(why: &str) -> (&str, &str) {
    let why = why.trim();
    let stop = why.match_indices(". ").map(|(i, _)| i).find(|i| {
        // not after `e.g`
        !why[..*i].rsplit(' ').next().unwrap_or("").contains('.')
    });
    let cut = match (why.find(';'), stop) {
        (Some(a), Some(b)) => a.min(b),
        (a, b) => a.or(b).unwrap_or(why.len()),
    };
    // a long one ends at its colon, when enough stands before it
    let cut = match why[..cut].find(": ") {
        Some(i) if why[..cut].chars().count() > HEAD_LONG && i >= 20 => i,
        _ => cut,
    };
    let rest = why.get(cut + 1..).unwrap_or("").trim();
    (why[..cut].trim_end().trim_end_matches('.'), rest)
}

/// What a chore shows: its headline, the kind and project below it, and the
/// rest of the reason. A posted step's own words are the headline; what warte
/// collected has a title of its own.
fn words(c: &priority::Chore) -> (String, String, String) {
    match kind(&c.title) {
        Some((what, repo)) => match first_sentence(&c.why) {
            ("", _) => (format!("{what} in {repo}"), String::new(), String::new()),
            (head, rest) => (
                head.into(),
                format!("{what} · {repo}"),
                crate::decisions::capital(rest),
            ),
        },
        None => (c.title.clone(), String::new(), c.why.clone()),
    }
}

/// The chores of one machine with those that read the same (urgency, headline,
/// kind, project and marks), come from the same agent and claim the same name put together, newest
/// first; each group where its oldest one stood. One agent's step never stands
/// in front of another's.
fn same_words<'a>(items: &[&'a priority::Chore]) -> Vec<Vec<&'a priority::Chore>> {
    /// Urgency, headline, kind with project, agent, the name it claims, marks.
    type Key<'k> = (
        u8,
        String,
        String,
        &'k str,
        Option<&'k str>,
        &'k [&'static str],
    );
    let mut out: Vec<(Key<'a>, Vec<&'a priority::Chore>)> = Vec::new();
    for c in items.iter().copied() {
        let (head, kind, _) = words(c);
        let by = c.posted_by.as_deref();
        let key = (c.prio.rank, head, kind, c.from.as_str(), by, &c.red[..]);
        match out.iter_mut().find(|(k, _)| c.id.is_some() && *k == key) {
            Some((_, v)) => v.push(c),
            None => out.push((key, vec![c])),
        }
    }
    out.into_iter()
        .map(|(_, mut v)| {
            v.sort_by(|a, b| b.at.cmp(&a.at));
            v
        })
        .collect()
}

/// The line under a chore's title: how urgent, who asks, where, how old, and whether it
/// can be undone if the agent said so (REQ-DECIDE-012).
fn quiet_line(c: &priority::Chore, now: i64) -> String {
    let why = c.prio.reason.split_once(": ").map_or("", |(_, w)| w);
    let mut parts = vec![match c.prio.rank {
        1 => format!("Urgent: {why}"),
        2 => "Soon".to_string(),
        3 => format!("Soon: {why}"),
        _ => "Not urgent".to_string(),
    }];
    // `from` is the agent whose token posted it; the name it gives itself
    // (`posted_by`) is a claim and stands only in the details, as one
    parts.push(if c.id.is_none() && c.from == "warte" {
        "found by warte".into()
    } else {
        format!("asked by {}", c.from)
    });
    parts.push(format!("on {}", machine(&c.machine)));
    parts.extend(crate::decisions::ago_words(&c.at, now).map(|a| format!("posted {a}")));
    parts.extend(c.undo_said.map(|yes| {
        if yes {
            "can be undone".to_string()
        } else {
            "cannot be undone".to_string()
        }
    }));
    parts.join(" · ")
}

/// A machine label in words.
fn machine(label: &str) -> String {
    match label {
        "any" => "any computer".into(),
        "macbook" => "the MacBook".into(),
        m => format!("the {m}"),
    }
}

fn lane_label(action: &str) -> &'static str {
    match action {
        "accept" => "Accept",
        "reject" => "Reject",
        "close" => "Close",
        _ => "?",
    }
}

/// The adversarial findings' buttons (REQ-LANE-006), sent only with the
/// owner's session: each posts the finding to its owner route with the CSRF
/// token, as the queue's Done does.
const LANE_JS: &str = r#"    li.querySelectorAll("button[data-lane-action]").forEach(function (b) {
      b.addEventListener("click", function () {
        fetch("api/lanes/findings/" + b.dataset.laneAction, {method: "POST", headers: {"Content-Type": "application/json", "X-Warte-CSRF": root.dataset.csrf}, body: JSON.stringify({id: Number(b.dataset.finding)})})
          .then(function (r) { return r.text().then(function (t) { s.textContent = r.ok ? "Done: " + b.textContent + "." : t; if (r.ok) li.querySelectorAll("button").forEach(function (x) { x.disabled = true; }); }); })
          .catch(function () { s.textContent = "Could not reach warte."; });
      });
    });
"#;

#[cfg(test)]
mod look_tests {
    use super::*;

    // rivet: verifies REQ-DECIDE-012
    #[test]
    fn a_posted_step_says_its_kind_and_a_sentence_stays() {
        for (title, want) in [
            ("push example-org/app", Some("Push a branch")),
            ("merge example-org/app#5", Some("Merge pull request 5")),
            ("review example-org/app", Some("Review a pull request")),
            ("something example-org/app", None),
            ("red main on example-org/app", None),
            ("check the host", None),
            ("one", None),
        ] {
            assert_eq!(kind(title).map(|k| k.0).as_deref(), want, "{title}");
        }
        for a in Action::ALL {
            let t = format!("{} example-org/app", a.as_str());
            assert_eq!(kind(&t).expect(&t).1, "example-org/app");
        }
    }

    // rivet: verifies REQ-DECIDE-012
    #[test]
    fn the_headline_is_the_first_sentence_of_the_reason() {
        for (why, want) in [
            (
                "One runner lost; the rest passed",
                ("One runner lost", "the rest passed"),
            ),
            (
                "It is red. Run it again; soon.",
                ("It is red", "Run it again; soon."),
            ),
            (
                "Needs a key, e.g. from the host",
                ("Needs a key, e.g. from the host", ""),
            ),
            ("Ends with a stop.", ("Ends with a stop", "")),
            ("Größe prüfen; später", ("Größe prüfen", "später")),
            (
                "Six waiting runs nobody needs: two from dropped entries in one project and four in another; stop them",
                (
                    "Six waiting runs nobody needs",
                    "two from dropped entries in one project and four in another; stop them",
                ),
            ),
            ("Short one: with a colon; x", ("Short one: with a colon", "x")),
            ("; x", ("", "x")),
            ("", ("", "")),
        ] {
            assert_eq!(first_sentence(why), want, "{why}");
        }
    }

    fn step(id: &str, why: &str, at: &str) -> priority::Chore {
        priority::Chore {
            id: Some(id.into()),
            machine: "any".into(),
            title: "rerun example-org/app".into(),
            why: why.into(),
            unblocks: None,
            reversible: true,
            undo_said: None,
            command: Some("gh run rerun 1".into()),
            url: None,
            from: "agent-a".into(),
            posted_by: None,
            at: at.into(),
            prio: priority::Prio {
                rank: 4,
                reason: "P4: mechanical (rerun), 1 h old".into(),
                waiting: 0,
            },
            red: vec![],
            stale: false,
            done_when: Some("manual".into()),
            computer: false,
            key: None,
            lane: None,
        }
    }

    // rivet: verifies REQ-DECIDE-012
    #[test]
    fn steps_that_read_the_same_fold_under_the_newest_and_none_is_lost() {
        let a = step("a", "No free runner; first", "2026-01-01T00:00:00Z");
        let b = step("b", "Another reason", "2026-01-02T00:00:00Z");
        let c = step("c", "No free runner; second", "2026-01-03T00:00:00Z");
        let ids = |v: &[&priority::Chore]| -> Vec<Vec<String>> {
            same_words(v)
                .iter()
                .map(|g| g.iter().filter_map(|x| x.id.clone()).collect())
                .collect()
        };
        assert_eq!(ids(&[&a, &b, &c]), [vec!["c", "a"], vec!["b"]]);
        // a more urgent one never hides under a lesser one
        let mut urgent = a.clone();
        urgent.prio.rank = 1;
        assert_eq!(ids(&[&urgent, &c]), [vec!["a"], vec!["c"]]);
        // nor one agent's step under another's, nor another owner's project,
        // nor one with a mark
        let mut agent = a.clone();
        agent.from = "agent-b".into();
        let mut poster = a.clone();
        poster.posted_by = Some("agent-b".into());
        let mut owner = a.clone();
        owner.title = "rerun other-org/app".into();
        let mut mark = a.clone();
        mark.red = vec!["warning"];
        for x in [&agent, &poster, &owner, &mark] {
            assert_eq!(ids(&[x, &c]), [vec!["a"], vec!["c"]], "{x:?}");
        }
    }

    // rivet: verifies REQ-DECIDE-012
    #[test]
    fn who_asks_stands_in_the_line_that_always_shows() {
        let mut c = step("a", "x", "2026-01-01T00:00:00Z");
        assert!(quiet_line(&c, 0).contains("asked by agent-a · "));
        // the name an agent gives itself is a claim, not who asked
        c.posted_by = Some("agent-b · can be undone".into());
        let line = quiet_line(&c, 0);
        assert!(
            line.contains("asked by agent-a · ") && !line.contains("agent-b"),
            "{line}"
        );
        assert_eq!(words(&c).1, "Run a check again · example-org/app");
    }

    // rivet: verifies REQ-DECIDE-012
    #[test]
    fn undo_is_mentioned_only_when_the_agent_said_so() {
        let mut c = step("a", "x", "2026-01-01T00:00:00Z");
        assert!(!quiet_line(&c, 0).contains("undone"));
        c.undo_said = Some(true);
        assert!(quiet_line(&c, 0).ends_with("can be undone"));
        c.undo_said = Some(false);
        assert!(quiet_line(&c, 0).ends_with("cannot be undone"));
    }
}
