//! warte resolves an owner action itself when its `done_when` holds
//! (REQ-OWNERACT-003): at intake, and every 10 minutes for open items whose
//! repository is in the `[owner_actions]` account, else the `[routing]` one
//! (REQ-OWNERACT-004). GET only, with read-only App tokens
//! that are never handed out.
//!
//! The same pass computes each open item's state (REQ-OWNERACT-007): ready,
//! blocked on the first `after` condition that does not hold, or stale when a
//! newer push supersedes it or its branch moved elsewhere. Each distinct
//! condition is read once per pass, and at most [`CHECKS_PER_HOUR`] reads are
//! made an hour; past that the last answer stands, or unknown. Each agent
//! may spend at most [`AGENT_CHECKS_PER_HOUR`] of them, charged to the agent
//! whose item needed the read, so one agent cannot spend the hour for all.

use super::{fold, Done, DoneWhen, Folded, Item, ResolvedBy, DONE_KIND, KIND, SCHEMA_VERSION};
use crate::server::AppState;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::{Arc, Mutex};

/// Seconds between passes.
pub const INTERVAL_S: u64 = 600;
/// Condition reads on GitHub an hour, across passes and intake.
pub const CHECKS_PER_HOUR: usize = 120;
/// Of those, the most one agent's items may use an hour.
pub const AGENT_CHECKS_PER_HOUR: usize = 40;

type Rows = Vec<(String, Value)>;

/// Every stored action and resolution, (agents row id, content).
async fn try_load(state: &AppState) -> Result<(Rows, Rows), sqlx::Error> {
    let q = |kind: &'static str| {
        sqlx::query_as::<_, (String, String)>(
            "SELECT agent_id, content FROM agent_data WHERE data_type = ? ORDER BY captured_at DESC LIMIT 5000",
        )
        .bind(kind)
        .fetch_all(state.db.pool())
    };
    let parse = |rows: Vec<(String, String)>| {
        rows.into_iter()
            .filter_map(|(a, c)| serde_json::from_str(&c).ok().map(|v| (a, v)))
            .collect::<Vec<_>>()
    };
    Ok((parse(q(KIND).await?), parse(q(DONE_KIND).await?)))
}

/// Store one row on an agents row.
pub async fn put(state: &AppState, agent_row: &str, kind: &str, content: &Value) -> bool {
    let r = sqlx::query(
        "INSERT INTO agent_data (id, agent_id, data_type, content, captured_at, instance_id) VALUES (?, ?, ?, ?, ?, ?)",
    )
    .bind(uuid::Uuid::now_v7().to_string())
    .bind(agent_row)
    .bind(kind)
    .bind(content.to_string())
    .bind(chrono::Utc::now().to_rfc3339())
    .bind(state.config.instance_id())
    .execute(state.db.pool())
    .await;
    if let Err(e) = &r {
        tracing::error!(error = %e, kind, "owner action row");
    }
    r.is_ok()
}

/// Whether GitHub's answer shows the condition holds; None when the answer
/// does not say.
pub fn holds(dw: &DoneWhen, v: &Value) -> Option<bool> {
    match dw {
        DoneWhen::PrMerged { .. } => v["merged"].as_bool(),
        DoneWhen::RunSuccess { .. } => run_green(v),
        DoneWhen::BranchAt { sha, .. } => v["commit"]["sha"]
            .as_str()
            .map(|s| s.eq_ignore_ascii_case(sha)),
        // the latest run first; none yet is not green
        DoneWhen::WorkflowGreen { .. } => match v["workflow_runs"].as_array()?.first() {
            Some(r) => run_green(r),
            None => Some(false),
        },
        DoneWhen::Tag { tag, .. } => v["ref"].as_str().map(|r| r == format!("refs/tags/{tag}")),
        DoneWhen::RuleMergeQueue { .. } => {
            Some(v.as_array()?.iter().any(|r| r["type"] == "merge_queue"))
        }
        DoneWhen::RuleContext { context, .. } => Some(v.as_array()?.iter().any(|r| {
            r["type"] == "required_status_checks"
                && r["parameters"]["required_status_checks"]
                    .as_array()
                    .is_some_and(|c| c.iter().any(|x| x["context"].as_str() == Some(context)))
        })),
        DoneWhen::Manual | DoneWhen::Item { .. } => None,
    }
}

fn run_green(r: &Value) -> Option<bool> {
    let status = r["status"].as_str()?;
    Some(status == "completed" && r["conclusion"].as_str() == Some("success"))
}

/// A path segment or query value, percent-encoded but for `/` when `slash`.
pub fn enc(s: &str, slash: bool) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~".contains(&b) || (slash && b == b'/') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// The API path warte reads for it.
pub fn path(dw: &DoneWhen) -> Option<String> {
    match dw {
        DoneWhen::PrMerged { repo, number } => Some(format!("/repos/{repo}/pulls/{number}")),
        DoneWhen::RunSuccess { repo, run } => Some(format!("/repos/{repo}/actions/runs/{run}")),
        DoneWhen::BranchAt { repo, branch, .. } => {
            Some(format!("/repos/{repo}/branches/{}", enc(branch, true)))
        }
        DoneWhen::WorkflowGreen { repo, workflow, at } => {
            let q = if at.len() == 40 && at.bytes().all(|b| b.is_ascii_hexdigit()) {
                format!("head_sha={at}")
            } else {
                format!("branch={}", enc(at, false))
            };
            Some(format!(
                "/repos/{repo}/actions/workflows/{}/runs?{q}&per_page=1",
                enc(workflow, false)
            ))
        }
        DoneWhen::Tag { repo, tag } => {
            Some(format!("/repos/{repo}/git/ref/tags/{}", enc(tag, true)))
        }
        DoneWhen::RuleMergeQueue { repo, branch } | DoneWhen::RuleContext { repo, branch, .. } => {
            Some(format!(
                "/repos/{repo}/rules/branches/{}?per_page=100",
                enc(branch, true)
            ))
        }
        DoneWhen::Manual | DoneWhen::Item { .. } => None,
    }
}

/// Only repositories of the account warte reads for routing.
pub fn in_scope(dw: &DoneWhen, account: &str) -> bool {
    dw.repo().is_some_and(|r| repo_in(r, account))
}

fn repo_in(repo: &str, account: &str) -> bool {
    repo.split_once('/')
        .is_some_and(|(o, _)| !account.is_empty() && o.eq_ignore_ascii_case(account))
}

/// The read-only permission set a read needs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Perm {
    /// actions and pull_requests read: pr-merged, run-success, workflow-green.
    ActionsPulls,
    /// contents read: branch-at, tag, and where a branch is.
    Contents,
    /// metadata read: the branch's active rulesets.
    Metadata,
}

impl Perm {
    pub fn keys(self) -> &'static [&'static str] {
        match self {
            Perm::ActionsPulls => &["actions", "pull_requests"],
            Perm::Contents => &["contents"],
            Perm::Metadata => &["metadata"],
        }
    }
}

fn perms(p: Perm) -> BTreeMap<String, String> {
    p.keys()
        .iter()
        .map(|k| (k.to_string(), "read".to_string()))
        .collect()
}

/// What a pass reads: a condition, or whether a branch is at a sha or
/// descends from it (a push item's stale check).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Check {
    Cond(DoneWhen),
    Contains {
        repo: String,
        branch: String,
        sha: String,
    },
}

impl Check {
    /// The key a condition's answer is kept under.
    pub fn key(&self) -> String {
        match self {
            Check::Cond(c) => c.to_string(),
            Check::Contains { repo, branch, sha } => {
                format!("contains:{}:{branch}:{sha}", repo.to_ascii_lowercase())
            }
        }
    }

    fn repo(&self) -> Option<&str> {
        match self {
            Check::Cond(c) => c.repo(),
            Check::Contains { repo, .. } => Some(repo),
        }
    }

    /// The permission set and path of the read; None when nothing is read.
    pub fn request(&self) -> Option<(Perm, String)> {
        match self {
            Check::Cond(c) => {
                let perm = match c {
                    DoneWhen::BranchAt { .. } | DoneWhen::Tag { .. } => Perm::Contents,
                    DoneWhen::RuleMergeQueue { .. } | DoneWhen::RuleContext { .. } => {
                        Perm::Metadata
                    }
                    _ => Perm::ActionsPulls,
                };
                Some((perm, path(c)?))
            }
            Check::Contains { repo, branch, sha } => Some((
                Perm::Contents,
                format!("/repos/{repo}/compare/{sha}...{}", enc(branch, true)),
            )),
        }
    }

    /// GitHub's answer, status and body: whether it holds, None when it does
    /// not say. A missing tag is an answer: it does not hold.
    pub fn answer(&self, status: u16, v: &Value) -> Option<bool> {
        if status == 404 && matches!(self, Check::Cond(DoneWhen::Tag { .. })) {
            return Some(false);
        }
        if !(200..300).contains(&status) {
            return None;
        }
        match self {
            Check::Cond(c) => holds(c, v),
            Check::Contains { .. } => match v["status"].as_str()? {
                "identical" | "ahead" => Some(true),
                "behind" | "diverged" => Some(false),
                _ => None,
            },
        }
    }
}

/// Reads GitHub for a pass. The real one mints read-only App tokens; tests
/// pass their own.
#[async_trait::async_trait]
pub trait GithubRead: Send + Sync {
    /// GET `path` with a token holding `perm`: (status, body), or None when
    /// GitHub cannot be reached or no token is had.
    async fn get(&mut self, perm: Perm, path: &str) -> Option<(u16, Value)>;
}

/// No GitHub: every read is unknown (no `[github_app]` or account).
pub struct NoGithub;

#[async_trait::async_trait]
impl GithubRead for NoGithub {
    async fn get(&mut self, _: Perm, _: &str) -> Option<(u16, Value)> {
        None
    }
}

/// At most `cap` reads in any hour, shared by every pass and intake.
#[derive(Clone)]
pub struct Budget {
    log: Arc<Mutex<VecDeque<i64>>>,
    cap: usize,
}

impl Budget {
    pub fn new(cap: usize) -> Budget {
        Budget {
            log: Arc::new(Mutex::new(VecDeque::new())),
            cap,
        }
    }

    /// Whether one more read at `now` fits, without counting it.
    pub fn allows(&self, now: i64) -> bool {
        self.used(now) < self.cap
    }

    /// Count one read at `now`; false when the hour's reads are spent.
    pub fn take(&self, now: i64) -> bool {
        let Ok(mut l) = self.log.lock() else {
            return false;
        };
        while l.front().is_some_and(|t| *t <= now - 3600) {
            l.pop_front();
        }
        if l.len() >= self.cap {
            return false;
        }
        l.push_back(now);
        true
    }

    /// Reads made in the hour before `now`.
    pub fn used(&self, now: i64) -> usize {
        self.log
            .lock()
            .map(|l| l.iter().filter(|t| **t > now - 3600).count())
            .unwrap_or(0)
    }
}

/// warte's own budget, one per process.
fn budget() -> &'static Budget {
    static B: std::sync::OnceLock<Budget> = std::sync::OnceLock::new();
    B.get_or_init(|| Budget::new(CHECKS_PER_HOUR))
}

/// One read budget per agent row, all with the same cap.
#[derive(Clone)]
pub struct AgentBudgets {
    per: Arc<Mutex<BTreeMap<String, Budget>>>,
    cap: usize,
}

impl AgentBudgets {
    pub fn new(cap: usize) -> AgentBudgets {
        AgentBudgets {
            per: Arc::new(Mutex::new(BTreeMap::new())),
            cap,
        }
    }

    fn get(&self, agent: &str) -> Option<Budget> {
        let mut m = self.per.lock().ok()?;
        Some(
            m.entry(agent.to_string())
                .or_insert_with(|| Budget::new(self.cap))
                .clone(),
        )
    }
}

/// warte's per-agent budgets, one set per process.
fn agent_budgets() -> &'static AgentBudgets {
    static B: std::sync::OnceLock<AgentBudgets> = std::sync::OnceLock::new();
    B.get_or_init(|| AgentBudgets::new(AGENT_CHECKS_PER_HOUR))
}

/// One pass over the open items: the answers read so far and those kept
/// from earlier passes.
pub struct Pass<'a> {
    gh: &'a mut dyn GithubRead,
    account: String,
    now: i64,
    budget: Budget,
    /// Each agent's share of the reads; unlimited unless set.
    agents: Option<AgentBudgets>,
    /// The agent row the next reads are charged to.
    charge: String,
    /// The last stored answer per condition key (NULL: unknown).
    cached: BTreeMap<String, Option<bool>>,
    seen: BTreeMap<String, Option<bool>>,
    /// Answers read from GitHub in this pass, to store.
    pub checked: Vec<(String, Option<bool>)>,
    /// Reads made in this pass.
    pub reads: usize,
}

impl<'a> Pass<'a> {
    pub fn new(
        gh: &'a mut dyn GithubRead,
        account: &str,
        now: i64,
        budget: Budget,
        cached: BTreeMap<String, Option<bool>>,
    ) -> Pass<'a> {
        Pass {
            gh,
            account: account.to_string(),
            now,
            budget,
            agents: None,
            charge: String::new(),
            cached,
            seen: BTreeMap::new(),
            checked: vec![],
            reads: 0,
        }
    }

    /// Limit each agent's reads with `agents` (warte's own pass does).
    pub fn with_agents(mut self, agents: AgentBudgets) -> Self {
        self.agents = Some(agents);
        self
    }

    /// Charge the next reads to `agent_row`'s share.
    pub fn charge_to(&mut self, agent_row: &str) {
        self.charge = agent_row.to_string();
    }

    /// Whether `c` holds: read once per pass when `fresh` and the hour's
    /// reads allow, else the stored answer; None when unknown.
    pub async fn value(&mut self, c: &Check, fresh: bool) -> Option<bool> {
        let key = c.key();
        if let Some(v) = self.seen.get(&key) {
            return *v;
        }
        let stored = self.cached.get(&key).copied().flatten();
        if !fresh {
            return stored;
        }
        if !c.repo().is_some_and(|r| repo_in(r, &self.account)) {
            self.seen.insert(key, None);
            return None;
        }
        let (perm, path) = c.request()?;
        let share = self.agents.as_ref().and_then(|a| a.get(&self.charge));
        let share_left = share.as_ref().is_none_or(|b| b.allows(self.now));
        if !share_left {
            // past this agent's share: the last answer stands, or unknown.
            // Not kept for the pass: another agent's item needing the same
            // condition may still read it from its own share.
            return stored;
        }
        if !self.budget.take(self.now) {
            // past the hour's reads: the last answer stands, or unknown
            self.seen.insert(key, stored);
            return stored;
        }
        if let Some(b) = share {
            b.take(self.now);
        }
        self.reads += 1;
        let v = match self.gh.get(perm, &path).await {
            Some((status, body)) => c.answer(status, &body),
            None => None,
        };
        self.seen.insert(key.clone(), v);
        self.checked.push((key, v));
        v
    }
}

/// What a pass found.
#[derive(Debug, Default, Clone)]
pub struct Outcome {
    /// (agents row, id) of the items whose done_when now holds.
    pub resolved: Vec<(String, String)>,
    /// id → (state, waiting_on) of every item still open.
    pub states: BTreeMap<String, (String, Option<String>)>,
}

/// The state of each open item (REQ-OWNERACT-007). `fresh` says which
/// items' conditions are read now; the others keep the stored answers.
/// `resolved` are the resolved items: `item:` conditions name them, and a
/// resolved push still supersedes an older one.
pub async fn evaluate(
    p: &mut Pass<'_>,
    open: &[Item],
    resolved: &[Item],
    fresh: impl Fn(&Item) -> bool,
) -> Outcome {
    let mut out = Outcome::default();
    // a withdrawn item never counts as done: what waits on it stays blocked
    // and says why (REQ-OWNERACT-019)
    let withdrawn: BTreeMap<String, String> = resolved
        .iter()
        .filter_map(|i| {
            let d = i.resolved.as_ref()?;
            (d.resolved_by == ResolvedBy::Withdrawn)
                .then(|| (i.id.clone(), d.reason.clone().unwrap_or_default()))
        })
        .collect();
    let mut done: BTreeSet<String> = resolved
        .iter()
        .filter(|i| !withdrawn.contains_key(&i.id))
        .map(|i| i.id.clone())
        .collect();
    // 1. done_when
    for i in open {
        p.charge_to(&i.agent_row);
        if fresh(i)
            && i.done_when != DoneWhen::Manual
            && p.value(&Check::Cond(i.done_when.clone()), true).await == Some(true)
        {
            out.resolved.push((i.agent_row.clone(), i.id.clone()));
            done.insert(i.id.clone());
        }
    }
    let still: Vec<&Item> = open.iter().filter(|i| !done.contains(&i.id)).collect();
    // 2. stale (a): a newer push for the same repository and branch with
    // another expect_sha, from any agent
    let pushes: Vec<(&Item, (String, String, String))> = open
        .iter()
        .chain(resolved)
        .filter_map(|i| i.action.push_branch().map(|b| (i, b)))
        .collect();
    // Two rounds: the first reads what each item needs (each read charged to
    // the item's agent); the second decides every item from the newest
    // answers of this pass. An item whose read was refused for its agent's
    // share must not be ready on an older answer that another agent's read
    // replaced later in the same pass.
    for i in &still {
        p.charge_to(&i.agent_row);
        let fresh_i = fresh(i);
        item_state(p, i, &done, &pushes, fresh_i).await;
    }
    for i in still {
        let (st, mut waiting) = item_state(p, i, &done, &pushes, false).await;
        if let Some(w) = &waiting {
            if let Some(r) = w.strip_prefix("item:").and_then(|id| withdrawn.get(id)) {
                waiting = Some(format!("{w}, which its agent withdrew: {r}"));
            }
        }
        out.states.insert(i.id.clone(), (st, waiting));
    }
    out
}

/// One open item's state from the pass's answers; reads only when `fresh`.
async fn item_state(
    p: &mut Pass<'_>,
    i: &Item,
    done: &BTreeSet<String>,
    pushes: &[(&Item, (String, String, String))],
    fresh_i: bool,
) -> (String, Option<String>) {
    {
        if let Some((repo, branch, sha)) = i.action.push_branch() {
            let newer = pushes.iter().find(|(o, (r, b, s))| {
                o.id != i.id
                    && r.eq_ignore_ascii_case(&repo)
                    && *b == branch
                    && *s != sha
                    && (o.received_at.as_str(), o.id.as_str())
                        > (i.received_at.as_str(), i.id.as_str())
            });
            if let Some((o, _)) = newer {
                return (super::STALE.into(), Some(format!("superseded by {}", o.id)));
            }
            // stale (b): the branch is neither at expect_sha nor after it
            let c = Check::Contains {
                repo: repo.clone(),
                branch: branch.clone(),
                sha: sha.clone(),
            };
            if p.value(&c, fresh_i).await == Some(false) {
                return (
                    super::STALE.into(),
                    Some(format!(
                        "{branch} on {repo} is no longer at or after expect_sha"
                    )),
                );
            }
        }
        // 3. after: all must hold
        let mut waiting = None;
        for c in &i.after {
            let v = match c {
                DoneWhen::Item { id } => Some(done.contains(id)),
                c => p.value(&Check::Cond(c.clone()), fresh_i).await,
            };
            if v != Some(true) {
                waiting = Some(c.to_string());
                break;
            }
        }
        let st = if waiting.is_some() {
            super::BLOCKED
        } else {
            super::READY
        };
        (st.into(), waiting)
    }
}

struct Reader {
    http: reqwest::Client,
    app: crate::ghtoken::GithubAppConfig,
    account: String,
    tokens: BTreeMap<Perm, Option<String>>,
}

impl Reader {
    fn new(state: &AppState) -> Option<Reader> {
        let account = super::resolver_account(&state.config)?;
        let app = state.config.github_app.clone()?;
        let http = crate::tls::http()
            .user_agent("warte")
            .timeout(std::time::Duration::from_secs(15))
            .build()
            .ok()?;
        Some(Reader {
            http,
            app,
            account,
            tokens: BTreeMap::new(),
        })
    }
}

#[async_trait::async_trait]
impl GithubRead for Reader {
    async fn get(&mut self, perm: Perm, path: &str) -> Option<(u16, Value)> {
        if !self.tokens.contains_key(&perm) {
            let t = crate::ghtoken::installation_token_with(
                &self.http,
                &self.app,
                &self.account,
                perms(perm),
                crate::hub::now(),
            )
            .await;
            if let Err(e) = &t {
                tracing::warn!(error = %e, "owner actions: no read token");
            }
            self.tokens.insert(perm, t.ok());
        }
        let token = self.tokens.get(&perm)?.as_ref()?;
        let r = self
            .http
            .get(format!("{}{path}", self.app.api_base.trim_end_matches('/')))
            .bearer_auth(token)
            .header("Accept", "application/vnd.github+json")
            .header("X-GitHub-Api-Version", "2022-11-28")
            .send()
            .await
            .ok()?;
        let status = r.status().as_u16();
        if !r.status().is_success() && status != 404 {
            tracing::warn!(status, "owner actions: GitHub read refused");
        }
        Some((status, r.json().await.unwrap_or(Value::Null)))
    }
}

fn done_row(id: &str) -> Value {
    serde_json::to_value(Done {
        schema_version: SCHEMA_VERSION,
        id: id.to_string(),
        resolved_by: ResolvedBy::Warte,
        at: chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
        reason: None,
        outcome: None,
        note: None,
    })
    .unwrap_or(Value::Null)
}

/// The stored answers, by condition key.
async fn conditions(state: &AppState) -> Result<BTreeMap<String, Option<bool>>, sqlx::Error> {
    let rows = sqlx::query_as::<_, (String, Option<i64>)>(
        "SELECT cond, holds FROM owner_action_conditions",
    )
    .fetch_all(state.db.pool())
    .await?;
    Ok(rows
        .into_iter()
        .map(|(k, h)| (k, h.map(|h| h != 0)))
        .collect())
}

/// The stored state of each open item: id → (state, waiting_on).
async fn try_load_states(
    state: &AppState,
) -> Result<BTreeMap<String, (String, Option<String>)>, sqlx::Error> {
    let rows = sqlx::query_as::<_, (String, String, Option<String>)>(
        "SELECT id, state, waiting_on FROM owner_action_state",
    )
    .fetch_all(state.db.pool())
    .await?;
    Ok(rows.into_iter().map(|(i, s, w)| (i, (s, w))).collect())
}

/// Every stored item folded, with each open item's stored state.
pub async fn try_folded(state: &AppState) -> Result<Folded, sqlx::Error> {
    let (rows, dones) = try_load(state).await?;
    let ghe = super::ghe_host(state.config.github.as_ref().map(|g| g.api_url.as_str()));
    let mut f = fold(&rows, &dones, ghe.as_deref(), crate::hub::now());
    super::apply_states(&mut f, &try_load_states(state).await?);
    Ok(f)
}

/// Store the answers read and every open item's state. A full pass touches
/// every row; intake and a refresh write only what changed. When the states
/// before cannot be read nothing is written: every item would count as newly
/// in its state.
async fn store(
    state: &AppState,
    p: &Pass<'_>,
    out: &Outcome,
    now: i64,
    full: bool,
) -> Result<(), sqlx::Error> {
    let pool = state.db.pool();
    type Old = (String, Option<String>, i64);
    let old: BTreeMap<String, Old> = sqlx::query_as::<_, (String, String, Option<String>, i64)>(
        "SELECT id, state, waiting_on, since FROM owner_action_state",
    )
    .fetch_all(pool)
    .await?
    .into_iter()
    .map(|(i, s, w, t)| (i, (s, w, t)))
    .collect();
    for (k, v) in &p.checked {
        let _ = sqlx::query(
            "INSERT INTO owner_action_conditions (cond, holds, checked_at) VALUES (?, ?, ?)
             ON CONFLICT(cond) DO UPDATE SET holds = excluded.holds, checked_at = excluded.checked_at",
        )
        .bind(k)
        .bind(v.map(i64::from))
        .bind(now)
        .execute(pool)
        .await;
    }
    for (id, (st, w)) in &out.states {
        let since = match old.get(id) {
            Some((s, ow, t)) if s == st => {
                if !full && ow == w {
                    continue;
                }
                *t
            }
            _ => now,
        };
        let _ = sqlx::query(
            "INSERT INTO owner_action_state (id, state, waiting_on, checked_at, since) VALUES (?, ?, ?, ?, ?)
             ON CONFLICT(id) DO UPDATE SET state = excluded.state, waiting_on = excluded.waiting_on,
             checked_at = excluded.checked_at, since = excluded.since",
        )
        .bind(id)
        .bind(st)
        .bind(w)
        .bind(now)
        .bind(since)
        .execute(pool)
        .await;
    }
    for id in old.keys().filter(|i| !out.states.contains_key(*i)) {
        let _ = sqlx::query("DELETE FROM owner_action_state WHERE id = ?")
            .bind(id)
            .execute(pool)
            .await;
    }
    Ok(())
}

/// Which items a run reads on GitHub.
enum Reads<'a> {
    All,
    One(&'a str),
    None,
}

/// One pass: resolve, compute and store every open item's state. `reads`
/// limits the reads (intake: the new item; a refresh: none); the rest keep
/// the stored answers. A pass that cannot read the database is skipped: the
/// stored states stay as they are (REQ-OWNERACT-032).
async fn run(state: &AppState, reads: Reads<'_>) -> Outcome {
    match try_run(state, reads).await {
        Ok(out) => out,
        Err(e) => {
            tracing::error!(error = %e, "owner actions: pass skipped, the database cannot be read");
            Outcome::default()
        }
    }
}

async fn try_run(state: &AppState, reads: Reads<'_>) -> Result<Outcome, sqlx::Error> {
    let now = crate::hub::now();
    let (rows, dones) = try_load(state).await?;
    let cached = conditions(state).await?;
    let ghe = super::ghe_host(state.config.github.as_ref().map(|g| g.api_url.as_str()));
    let f = fold(&rows, &dones, ghe.as_deref(), now);
    let account = super::resolver_account(&state.config).unwrap_or_default();
    let mut real = Reader::new(state);
    let mut none = NoGithub;
    let gh: &mut dyn GithubRead = match real.as_mut() {
        Some(r) => r,
        None => &mut none,
    };
    let mut p =
        Pass::new(gh, &account, now, budget().clone(), cached).with_agents(agent_budgets().clone());
    let full = matches!(reads, Reads::All);
    let out = evaluate(&mut p, &f.open, &f.resolved, |i| match reads {
        Reads::All => true,
        Reads::One(id) => i.id == id,
        Reads::None => false,
    })
    .await;
    for (row, id) in &out.resolved {
        put(state, row, DONE_KIND, &done_row(id)).await;
    }
    if let Err(e) = store(state, &p, &out, now, full).await {
        tracing::error!(error = %e, "owner actions: states not stored, those before cannot be read");
    }
    Ok(out)
}

/// At intake: resolve the new item at once when its condition already
/// holds, and compute every open item's state (a new push may supersede an
/// older one). True when the new item was resolved.
pub async fn at_intake(state: &AppState, _agent_row: &str, id: &str) -> bool {
    run(state, Reads::One(id))
        .await
        .resolved
        .iter()
        .any(|(_, i)| i == id)
}

/// After the owner's Done: the states again, from the stored answers, so an
/// item waiting on the one done is ready at once. Nothing is read on GitHub.
pub async fn refresh(state: &AppState) {
    run(state, Reads::None).await;
}

/// Start the pass. Without `[github_app]` and an account from
/// `[owner_actions]` or `[routing]` nothing is read on GitHub, so a
/// condition there stays unknown and the owner's button is the only
/// resolution; states and the notice still run.
pub fn spawn(state: AppState) {
    tokio::spawn(async move {
        loop {
            run(&state, Reads::All).await;
            super::notice::send(&state, crate::hub::now()).await;
            tokio::time::sleep(std::time::Duration::from_secs(INTERVAL_S)).await;
        }
    });
}
