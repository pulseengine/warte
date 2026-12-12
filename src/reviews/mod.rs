//! The reviews view (REQ-PRREVIEW-001, warte#85): the pull requests one person
//! has to review, how big each is, whether it is green, how long it has
//! waited, and which need a re-review. Read with that reviewer's own
//! read-only token, one GraphQL search per bucket, on an interval.
//!
//! PR titles and authors are private work data: the view and its API answer
//! a signed-in user, or, without `[auth]`, only a warte bound to loopback.
//!
//! The queue (REQ-PRREVIEW-002, warte#236/#237) reads every configured
//! source (github.com, GitHub Enterprise Cloud or Server, each with its own
//! token and login) and adds, next to the review requests, the PRs and issues
//! assigned to the person and the mentions they have not answered since.

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};

/// One GitHub host the queue reads, with the person's token there.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Source {
    #[serde(default = "default_api")]
    pub api_url: String,
    /// A file holding the person's read-only token on this host (mode 0600).
    /// Leave it out with `app_account`.
    #[serde(default)]
    pub token_file: String,
    /// Read through warte's GitHub App (`[github_app]`) installed on this
    /// account (org or user), instead of a personal token (REQ-PRREVIEW-003).
    /// The search is limited to this account's repositories and runs as
    /// `login`.
    #[serde(default)]
    pub app_account: Option<String>,
    /// The GitHub login whose queue an App source reads; default the
    /// top-level `login`.
    #[serde(default)]
    pub login: Option<String>,
    /// Teams whose review requests count on this host, as `org/team`.
    #[serde(default)]
    pub teams: Vec<String>,
    /// The name the view shows; default `login@host`.
    #[serde(default)]
    pub label: Option<String>,
}

/// `[reviews]` in warte.toml.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReviewsConfig {
    /// A file holding the reviewer's read-only token (mode 0600). With
    /// `sources`, leave it out; without, it and `api_url`/`teams` are the
    /// one source.
    #[serde(default)]
    pub token_file: String,
    #[serde(default = "default_api")]
    pub api_url: String,
    /// Teams whose review requests count, as `org/team`.
    #[serde(default)]
    pub teams: Vec<String>,
    #[serde(default)]
    pub highlight_authors: Vec<String>,
    #[serde(default)]
    pub highlight_repos: Vec<String>,
    #[serde(default)]
    pub highlight_labels: Vec<String>,
    #[serde(default = "default_interval")]
    pub interval_s: u64,
    /// Every host the queue reads (`[[reviews.sources]]`).
    #[serde(default)]
    pub sources: Vec<Source>,
    /// The GitHub login App sources read for, until the sign-in token names
    /// the person (#240). A personal-token source reads as its token's owner.
    #[serde(default)]
    pub login: Option<String>,
}

impl ReviewsConfig {
    /// The sources to read: the list, or the single top-level one.
    pub fn sources(&self) -> Vec<Source> {
        if !self.sources.is_empty() {
            return self.sources.clone();
        }
        if self.token_file.is_empty() {
            return vec![];
        }
        vec![Source {
            api_url: self.api_url.clone(),
            token_file: self.token_file.clone(),
            teams: self.teams.clone(),
            label: None,
            app_account: None,
            login: None,
        }]
    }

    /// This config narrowed to one source: its host and teams.
    pub fn for_source(&self, s: &Source) -> ReviewsConfig {
        ReviewsConfig {
            api_url: s.api_url.clone(),
            token_file: s.token_file.clone(),
            teams: s.teams.clone(),
            sources: vec![],
            ..self.clone()
        }
    }
}

/// The host part of an API URL, as a person reads it: `github.com` for
/// `https://api.github.com`, `<tenant>.ghe.com`, or a GHES host.
pub fn host_of(api_url: &str) -> String {
    let h = api_url
        .trim_start_matches("https://")
        .trim_start_matches("http://");
    let h = h.split('/').next().unwrap_or(h);
    h.strip_prefix("api.").unwrap_or(h).to_string()
}

fn default_api() -> String {
    "https://api.github.com".into()
}
fn default_interval() -> u64 {
    600
}

/// One pull request as the view needs it.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Pr {
    /// The source it came from (its label).
    pub account: String,
    pub repo: String,
    pub number: u64,
    pub title: String,
    pub url: String,
    pub author: String,
    /// Why it is listed: `me`, `team:<org/team>`, `assigned`, `author`, `repo`.
    pub why: String,
    pub created_at: String,
    pub updated_at: String,
    /// When review was last requested, if known.
    pub requested_at: Option<String>,
    pub additions: u64,
    pub deletions: u64,
    pub changed_files: u64,
    /// S, M, L or XL.
    pub size: String,
    /// `green`, `red`, `running` or `none`.
    pub build: String,
    /// The first failed check, when red.
    pub failed_check: Option<String>,
    /// APPROVED, CHANGES_REQUESTED, REVIEW_REQUIRED, or empty.
    pub decision: String,
    /// The reviewer's own latest review state, if any.
    pub my_review: Option<String>,
    /// Commits were pushed after the reviewer's latest review.
    pub re_review: bool,
    /// Approved, green and mergeable: nothing left for the reviewer.
    pub done: bool,
    pub highlighted: bool,
    pub labels: Vec<String>,
}

/// The size bucket of a change, by lines changed.
pub fn size(additions: u64, deletions: u64) -> &'static str {
    match additions + deletions {
        0..=50 => "S",
        51..=250 => "M",
        251..=1000 => "L",
        _ => "XL",
    }
}

/// One search result node into a [`Pr`], for the reviewer `me`.
pub fn from_node(n: &Value, why: &str, me: &str, cfg: &ReviewsConfig) -> Option<Pr> {
    let repo = n["repository"]["nameWithOwner"].as_str()?.to_string();
    let author = n["author"]["login"].as_str().unwrap_or("ghost").to_string();
    let (additions, deletions) = (
        n["additions"].as_u64().unwrap_or(0),
        n["deletions"].as_u64().unwrap_or(0),
    );
    let rollup = &n["commits"]["nodes"][0]["commit"]["statusCheckRollup"];
    let build = match rollup["state"].as_str() {
        Some("SUCCESS") => "green",
        Some("FAILURE" | "ERROR") => "red",
        Some("PENDING" | "EXPECTED") => "running",
        _ => "none",
    };
    let failed_check = rollup["contexts"]["nodes"].as_array().and_then(|cs| {
        cs.iter().find_map(|c| {
            let bad = matches!(
                c["conclusion"].as_str(),
                Some("FAILURE" | "TIMED_OUT" | "CANCELLED")
            ) || matches!(c["state"].as_str(), Some("FAILURE" | "ERROR"));
            bad.then(|| {
                c["name"]
                    .as_str()
                    .or(c["context"].as_str())
                    .unwrap_or("")
                    .to_string()
            })
        })
    });
    let head = n["headRefOid"].as_str().unwrap_or("");
    let mine = n["reviews"]["nodes"]
        .as_array()
        .map(|rs| {
            rs.iter()
                .filter(|r| {
                    r["author"]["login"]
                        .as_str()
                        .is_some_and(|l| l.eq_ignore_ascii_case(me))
                })
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let latest = mine.last();
    let my_review = latest.and_then(|r| r["state"].as_str()).map(String::from);
    let re_review = latest
        .and_then(|r| r["commit"]["oid"].as_str())
        .is_some_and(|oid| !head.is_empty() && oid != head);
    let decision = n["reviewDecision"].as_str().unwrap_or("").to_string();
    let done = decision == "APPROVED" && build == "green" && n["mergeable"] == "MERGEABLE";
    let labels: Vec<String> = n["labels"]["nodes"]
        .as_array()
        .map(|l| {
            l.iter()
                .filter_map(|x| x["name"].as_str().map(String::from))
                .collect()
        })
        .unwrap_or_default();
    let highlighted = cfg
        .highlight_authors
        .iter()
        .any(|a| a.eq_ignore_ascii_case(&author))
        || cfg
            .highlight_repos
            .iter()
            .any(|r| r.eq_ignore_ascii_case(&repo))
        || labels.iter().any(|l| {
            cfg.highlight_labels
                .iter()
                .any(|h| h.eq_ignore_ascii_case(l))
        });
    let requested_at = n["timelineItems"]["nodes"]
        .as_array()
        .and_then(|t| t.last())
        .and_then(|e| e["createdAt"].as_str())
        .map(String::from);
    Some(Pr {
        account: String::new(),
        number: n["number"].as_u64()?,
        title: n["title"].as_str().unwrap_or("").to_string(),
        url: n["url"].as_str().unwrap_or("").to_string(),
        why: why.to_string(),
        created_at: n["createdAt"].as_str().unwrap_or("").to_string(),
        updated_at: n["updatedAt"].as_str().unwrap_or("").to_string(),
        requested_at,
        additions,
        deletions,
        changed_files: n["changedFiles"].as_u64().unwrap_or(0),
        size: size(additions, deletions).to_string(),
        build: build.to_string(),
        failed_check,
        decision,
        my_review,
        re_review,
        done,
        highlighted,
        labels,
        repo,
        author,
    })
}

/// Merge the buckets (a PR listed twice keeps its first, strongest reason)
/// and order them: re-review needed first, then the oldest waiting requests,
/// then the rest; done ones last.
pub fn order(mut prs: Vec<Pr>) -> Vec<Pr> {
    let mut seen = std::collections::BTreeSet::new();
    prs.retain(|p| seen.insert((p.repo.clone(), p.number)));
    prs.sort_by(|a, b| {
        let key = |p: &Pr| {
            (
                p.done,
                !p.re_review,
                p.requested_at
                    .clone()
                    .unwrap_or_else(|| p.created_at.clone()),
            )
        };
        key(a).cmp(&key(b))
    });
    prs
}

/// The GraphQL fields of one pull request.
const PR_FIELDS: &str = "... on PullRequest { number title url createdAt updatedAt additions deletions changedFiles headRefOid reviewDecision mergeable isDraft repository { nameWithOwner } author { login } labels(first: 10) { nodes { name } } commits(last: 1) { nodes { commit { statusCheckRollup { state contexts(first: 50) { nodes { ... on CheckRun { name conclusion } ... on StatusContext { context state } } } } } } } reviews(last: 30) { nodes { author { login } state commit { oid } } } timelineItems(itemTypes: [REVIEW_REQUESTED_EVENT], last: 1) { nodes { ... on ReviewRequestedEvent { createdAt } } } }";

/// The searches, one per bucket, with the reason each lists a PR.
pub fn searches(cfg: &ReviewsConfig) -> Vec<(String, String)> {
    searches_for(cfg, "@me", None)
}

/// The searches for `who` (`@me`, or a login for an App source), each limited
/// to `scope` (an org or user account) when given.
pub fn searches_for(cfg: &ReviewsConfig, who: &str, scope: Option<&str>) -> Vec<(String, String)> {
    let base = match scope {
        Some(s) => format!("is:pr is:open archived:false user:{s}"),
        None => "is:pr is:open archived:false".to_string(),
    };
    let mut out = vec![("me".to_string(), format!("{base} review-requested:{who}"))];
    for t in &cfg.teams {
        out.push((
            format!("team:{t}"),
            format!("{base} team-review-requested:{t}"),
        ));
    }
    out.push(("assigned".into(), format!("{base} assignee:{who}")));
    for a in &cfg.highlight_authors {
        out.push(("author".into(), format!("{base} author:{a}")));
    }
    for r in &cfg.highlight_repos {
        out.push(("repo".into(), format!("{base} repo:{r}")));
    }
    out
}

/// The GraphQL fields of an issue or PR in the issue buckets. Bodies and
/// comments are read only to find a mention and a later reply; they are
/// never kept.
const ITEM_FIELDS: &str = "... on Issue { number title url createdAt updatedAt repository { nameWithOwner } author { login } body comments(last: 30) { nodes { author { login } createdAt body } } } ... on PullRequest { number title url createdAt updatedAt isDraft repository { nameWithOwner } author { login } body comments(last: 30) { nodes { author { login } createdAt body } } }";

/// The issue searches, with the reason each lists an item.
pub fn item_searches() -> Vec<(String, String)> {
    item_searches_for("@me", None)
}

/// The issue searches for `who`, limited to `scope` when given.
pub fn item_searches_for(who: &str, scope: Option<&str>) -> Vec<(String, String)> {
    let user = scope.map(|s| format!(" user:{s}")).unwrap_or_default();
    vec![
        (
            "assigned".into(),
            format!("is:issue is:open archived:false{user} assignee:{who}"),
        ),
        (
            "mentioned".into(),
            format!("is:open archived:false{user} mentions:{who}"),
        ),
    ]
}

/// An issue assigned to the person, or an issue or PR that mentions them.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Item {
    pub account: String,
    /// `issue` or `pr`.
    pub kind: String,
    pub repo: String,
    pub number: u64,
    pub title: String,
    pub url: String,
    pub author: String,
    /// `assigned` or `mentioned`.
    pub why: String,
    pub created_at: String,
    /// Assigned: when it was opened. Mentioned: the mention still unanswered.
    pub waiting_since: String,
    /// GitHub's updatedAt: a new commit, comment or review request moves it,
    /// which brings an item marked done back (REQ-PRREVIEW-004).
    pub updated_at: String,
}

/// Whether `text` mentions `@login` (case-insensitive, whole login).
pub fn mentions(text: &str, login: &str) -> bool {
    let (t, l) = (
        text.to_ascii_lowercase(),
        format!("@{}", login.to_ascii_lowercase()),
    );
    let mut from = 0;
    while let Some(i) = t[from..].find(&l) {
        let end = from + i + l.len();
        let next = t[end..].chars().next();
        if !next.is_some_and(|c| c.is_ascii_alphanumeric() || c == '-') {
            return true;
        }
        from = end;
    }
    false
}

/// For a mention: when the person was last mentioned without answering
/// since, or None once they have answered. `posts` are (author, created_at,
/// body), oldest first, the item's own body first. A mention the text does
/// not show (a team mention, an edited body) counts from the first post,
/// and any post by the person answers it.
pub fn unanswered_since(me: &str, posts: &[(String, String, String)]) -> Option<String> {
    let by_me = |a: &str| a.eq_ignore_ascii_case(me);
    match posts
        .iter()
        .rposition(|p| mentions(&p.2, me) && !by_me(&p.0))
    {
        Some(k) => (!posts[k + 1..].iter().any(|p| by_me(&p.0))).then(|| posts[k].1.clone()),
        None => posts
            .first()
            .filter(|_| !posts.iter().any(|p| by_me(&p.0)))
            .map(|p| p.1.clone()),
    }
}

/// One node of an issue search into an [`Item`]; None for drafts, the
/// person's own items, and answered mentions.
pub fn item_from_node(n: &Value, why: &str, me: &str) -> Option<Item> {
    let author = n["author"]["login"].as_str().unwrap_or("ghost").to_string();
    if n["isDraft"] == true || author.eq_ignore_ascii_case(me) {
        return None;
    }
    let created_at = n["createdAt"].as_str().unwrap_or("").to_string();
    let waiting_since = if why == "mentioned" {
        let mut posts = vec![(
            author.clone(),
            created_at.clone(),
            n["body"].as_str().unwrap_or("").to_string(),
        )];
        for c in n["comments"]["nodes"].as_array().into_iter().flatten() {
            posts.push((
                c["author"]["login"].as_str().unwrap_or("ghost").to_string(),
                c["createdAt"].as_str().unwrap_or("").to_string(),
                c["body"].as_str().unwrap_or("").to_string(),
            ));
        }
        unanswered_since(me, &posts)?
    } else {
        created_at.clone()
    };
    Some(Item {
        account: String::new(),
        kind: if n.get("isDraft").is_some() {
            "pr"
        } else {
            "issue"
        }
        .into(),
        repo: n["repository"]["nameWithOwner"].as_str()?.to_string(),
        number: n["number"].as_u64()?,
        title: n["title"].as_str().unwrap_or("").to_string(),
        url: n["url"].as_str().unwrap_or("").to_string(),
        author,
        why: why.into(),
        created_at,
        waiting_since,
        updated_at: n["updatedAt"].as_str().unwrap_or("").to_string(),
    })
}

/// Merge the issue buckets (assigned wins over mentioned) and order them by
/// how long they have waited, longest first.
pub fn order_items(mut items: Vec<Item>) -> Vec<Item> {
    let mut seen = std::collections::BTreeSet::new();
    items.retain(|i| seen.insert((i.account.clone(), i.repo.clone(), i.number)));
    items.sort_by(|a, b| (&a.why, &a.waiting_since).cmp(&(&b.why, &b.waiting_since)));
    items
}

/// The share of a token's GraphQL budget a scan leaves untouched: below it
/// the scan is skipped (REQ-PRREVIEW-003).
pub const RATE_FLOOR_PCT: i64 = 20;

/// Whether `remaining` of `limit` is under the floor. An unknown limit counts
/// as under, so a scan never runs blind.
pub fn below_floor(limit: i64, remaining: i64) -> bool {
    limit <= 0 || remaining * 100 < limit * RATE_FLOOR_PCT
}

/// One source's latest scan.
#[derive(Debug, Clone, Default, Serialize)]
pub struct Snapshot {
    /// The source's label (`login@host` unless configured).
    pub account: String,
    pub reviewer: String,
    /// When the lists were last read successfully (Unix seconds, 0 = never).
    pub scanned_at: i64,
    pub prs: Vec<Pr>,
    pub items: Vec<Item>,
    /// Why the last scan failed, if it did (never the token).
    pub error: Option<String>,
    /// When that failed scan ran (Unix seconds; 0 when the last scan worked).
    pub failed_at: i64,
}

/// Every source's latest scan, in configured order.
#[derive(Debug, Clone, Default, Serialize)]
pub struct Queue {
    pub accounts: Vec<Snapshot>,
}

pub type Shared = Arc<Mutex<Queue>>;

/// Wakes the scan loop for an immediate scan (REQ-PRREVIEW-004).
pub static REFRESH: tokio::sync::Notify = tokio::sync::Notify::const_new();
static LAST_REFRESH: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(0);
/// The least time between two scans asked from the page, in seconds.
pub const REFRESH_EVERY_S: i64 = 60;

/// Ask for a scan now: Ok when the loop was woken, Err(seconds to wait)
/// within [`REFRESH_EVERY_S`] of the last one asked.
pub fn request_refresh(now: i64) -> Result<(), i64> {
    use std::sync::atomic::Ordering;
    let last = LAST_REFRESH.load(Ordering::SeqCst);
    if now - last < REFRESH_EVERY_S {
        return Err(REFRESH_EVERY_S - (now - last));
    }
    if LAST_REFRESH
        .compare_exchange(last, now, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        return Err(REFRESH_EVERY_S);
    }
    REFRESH.notify_one();
    Ok(())
}

/// Read the token: a file only its owner may read.
pub fn read_token(path: &str) -> Result<String, String> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let m = std::fs::metadata(path).map_err(|e| format!("{path}: {e}"))?;
        if m.permissions().mode() & 0o077 != 0 {
            return Err(format!("{path}: other users can read it; chmod 600"));
        }
    }
    let t = std::fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))?;
    let t = t.trim().to_string();
    if t.is_empty() || t.chars().any(char::is_whitespace) {
        return Err(format!("{path}: not a token"));
    }
    Ok(t)
}

async fn graphql(
    http: &reqwest::Client,
    api: &str,
    token: &str,
    query: &str,
    vars: Value,
) -> Result<Value, String> {
    let r = http
        .post(format!("{}/graphql", api.trim_end_matches('/')))
        .bearer_auth(token)
        .json(&json!({"query": query, "variables": vars}))
        .send()
        .await
        .map_err(|e| format!("GitHub unreachable: {}", e.without_url()))?;
    let status = r.status();
    let v: Value = r
        .json()
        .await
        .map_err(|_| format!("GitHub answered {status} without JSON"))?;
    if !status.is_success() {
        return Err(format!("GitHub refused the search ({status})"));
    }
    if let Some(e) = v.get("errors") {
        return Err(graphql_error(e));
    }
    Ok(v)
}

/// A search GitHub answered with HTTP 200 but with GraphQL errors: name the
/// first error's type (a code such as RATE_LIMITED), never its message.
pub fn graphql_error(errors: &Value) -> String {
    let kind: String = errors[0]["type"]
        .as_str()
        .unwrap_or_default()
        .chars()
        .filter(|c| c.is_ascii_uppercase() || *c == '_')
        .take(40)
        .collect();
    if kind.is_empty() {
        "GitHub answered the search with an error".into()
    } else {
        format!("GitHub answered the search with an error ({kind})")
    }
}

/// One scan of one source: the person's login there, then each search. The
/// snapshot's account is `login@host`; the caller may relabel it.
pub async fn scan(
    http: &reqwest::Client,
    cfg: &ReviewsConfig,
    token: &str,
) -> Result<Snapshot, String> {
    scan_as(http, cfg, token, None, None).await
}

/// A scan for `login` with a token that is not that person's own (an App
/// installation token), limited to the `scope` account; or, with no login, as
/// the token's owner (`@me`).
pub async fn scan_as(
    http: &reqwest::Client,
    cfg: &ReviewsConfig,
    token: &str,
    login: Option<&str>,
    scope: Option<&str>,
) -> Result<Snapshot, String> {
    let me = match login {
        Some(l) => l.to_string(),
        None => graphql(
            http,
            &cfg.api_url,
            token,
            "query { viewer { login } }",
            json!({}),
        )
        .await?["data"]["viewer"]["login"]
            .as_str()
            .ok_or("GitHub did not name the reviewer")?
            .to_string(),
    };
    // the token's budget is shared (with the agent broker for an App token):
    // below the floor, skip this scan and keep the last lists
    let rl = graphql(
        http,
        &cfg.api_url,
        token,
        "query { rateLimit { limit remaining } }",
        json!({}),
    )
    .await?;
    let (limit, remaining) = (
        rl["data"]["rateLimit"]["limit"].as_i64().unwrap_or(0),
        rl["data"]["rateLimit"]["remaining"].as_i64().unwrap_or(0),
    );
    tracing::info!(limit, remaining, "queue scan: GitHub rate limit");
    if below_floor(limit, remaining) {
        return Err(format!(
            "GitHub rate limit low ({remaining} of {limit} left); scan skipped to leave room for agents"
        ));
    }
    let who = if login.is_some() {
        me.clone()
    } else {
        "@me".to_string()
    };
    let account = format!("{me}@{}", host_of(&cfg.api_url));
    let q = format!("query($q: String!) {{ search(query: $q, type: ISSUE, first: 50) {{ nodes {{ {PR_FIELDS} }} }} }}");
    let mut prs = Vec::new();
    for (why, query) in searches_for(cfg, &who, scope) {
        let v = graphql(http, &cfg.api_url, token, &q, json!({"q": query})).await?;
        for n in v["data"]["search"]["nodes"]
            .as_array()
            .into_iter()
            .flatten()
        {
            if n["isDraft"] == true
                || n["author"]["login"]
                    .as_str()
                    .is_some_and(|a| a.eq_ignore_ascii_case(&me))
            {
                continue;
            }
            if let Some(mut p) = from_node(n, &why, &me, cfg) {
                p.account = account.clone();
                prs.push(p);
            }
        }
    }
    let qi = format!("query($q: String!) {{ search(query: $q, type: ISSUE, first: 50) {{ nodes {{ {ITEM_FIELDS} }} }} }}");
    let mut items = Vec::new();
    for (why, query) in item_searches_for(&who, scope) {
        let v = graphql(http, &cfg.api_url, token, &qi, json!({"q": query})).await?;
        for n in v["data"]["search"]["nodes"]
            .as_array()
            .into_iter()
            .flatten()
        {
            if let Some(mut i) = item_from_node(n, &why, &me) {
                i.account = account.clone();
                items.push(i);
            }
        }
    }
    let prs = order(prs);
    // a PR already in the review buckets is not listed again as a mention
    items.retain(|i| !prs.iter().any(|p| p.repo == i.repo && p.number == i.number));
    Ok(Snapshot {
        account,
        reviewer: me,
        scanned_at: crate::hub::now(),
        prs,
        items: order_items(items),
        error: None,
        failed_at: 0,
    })
}

/// Scan every source every `interval_s`. A source that fails keeps its last
/// good lists, marked with the error; the others are not held up.
/// The token a source reads with: its file, or a read-only installation token
/// of warte's GitHub App for its `app_account`, with the login it reads for
/// (None: the token's owner).
pub async fn source_token(
    http: &reqwest::Client,
    cfg: &ReviewsConfig,
    src: &Source,
    app: Option<&crate::ghtoken::GithubAppConfig>,
    now: i64,
) -> Result<(String, Option<String>), String> {
    let Some(account) = &src.app_account else {
        return read_token(&src.token_file).map(|t| (t, None));
    };
    let app = app.ok_or("app_account needs [github_app]")?;
    if host_of(&app.api_base) != host_of(&src.api_url) {
        return Err(format!(
            "the GitHub App is on {}, this source on {}",
            host_of(&app.api_base),
            host_of(&src.api_url)
        ));
    }
    let login = src
        .login
        .clone()
        .or_else(|| cfg.login.clone())
        .ok_or("an App source needs login, in the source or in [reviews]")?;
    let t = crate::ghtoken::installation_read_token(http, app, account, !src.teams.is_empty(), now)
        .await?;
    Ok((t, Some(login)))
}

pub fn spawn(cfg: ReviewsConfig, app: Option<crate::ghtoken::GithubAppConfig>, shared: Shared) {
    tokio::spawn(async move {
        let http = match reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(30))
            .user_agent(concat!("warte/", env!("CARGO_PKG_VERSION")))
            .build()
        {
            Ok(h) => h,
            Err(_) => return,
        };
        let sources = cfg.sources();
        loop {
            for (k, src) in sources.iter().enumerate() {
                let one = cfg.for_source(src);
                let r = match source_token(&http, &cfg, src, app.as_ref(), crate::hub::now()).await
                {
                    Ok((t, login)) => {
                        scan_as(
                            &http,
                            &one,
                            &t,
                            login.as_deref(),
                            src.app_account.as_deref(),
                        )
                        .await
                    }
                    Err(e) => Err(e),
                };
                if let Ok(mut q) = shared.lock() {
                    while q.accounts.len() <= k {
                        q.accounts.push(Snapshot {
                            account: src.label.clone().unwrap_or_else(|| host_of(&src.api_url)),
                            ..Default::default()
                        });
                    }
                    match r {
                        Ok(mut snap) => {
                            if let Some(l) = &src.label {
                                snap.account = l.clone();
                                snap.prs.iter_mut().for_each(|p| p.account = l.clone());
                                snap.items.iter_mut().for_each(|i| i.account = l.clone());
                            }
                            q.accounts[k] = snap;
                        }
                        Err(e) => {
                            q.accounts[k].error = Some(e);
                            q.accounts[k].failed_at = crate::hub::now();
                        }
                    }
                }
            }
            tokio::select! {
                _ = tokio::time::sleep(std::time::Duration::from_secs(cfg.interval_s.max(60))) => {}
                _ = REFRESH.notified() => {}
            }
        }
    });
}

/// The Done button for one row: hides it until its updatedAt moves
/// (REQ-PRREVIEW-004). Only with a signed-in session's CSRF token.
fn done_cell(url: &str, updated_at: &str, csrf: Option<&str>) -> String {
    let esc = crate::dashboard::fleet::esc;
    match csrf {
        Some(_) => format!(
            r#"<td><button type="button" class="btn-small" data-done-url="{}" data-updated="{}" title="Hide until it gets a new commit, comment or review request">Done</button></td>"#,
            esc(url),
            esc(updated_at)
        ),
        None => "<td></td>".into(),
    }
}

fn link(url: &str, text: &str) -> String {
    let esc = crate::dashboard::fleet::esc;
    format!(
        r#"<a href="{}" target="_blank" rel="noopener">{}</a>"#,
        esc(url),
        esc(text)
    )
}

fn pr_rows(prs: &[&Pr], csrf: Option<&str>) -> String {
    let esc = crate::dashboard::fleet::esc;
    prs.iter()
        .map(|p| {
            let class = [
                p.done.then_some("done"),
                p.re_review.then_some("rereview"),
                p.highlighted.then_some("highlight"),
            ]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(" ");
            let since = p.requested_at.as_deref().unwrap_or(&p.created_at);
            format!(
                r#"<tr class="{class}"><td data-sort="{}">{} {}<br><span class="dim">{} · {} · {}</span></td><td>{}{}</td><td data-sort="{}">{} (+{} −{}, {} files)</td><td>{}{}</td><td>{}</td><td data-sort="{}">{}</td>{}</tr>"#,
                esc(&format!("{}#{:08}", p.repo, p.number)),
                link(&p.url, &format!("{}#{}", p.repo, p.number)),
                esc(&p.title),
                esc(&p.author),
                esc(&p.why),
                esc(&p.account),
                if p.re_review { "<b>re-review</b> · " } else { "" },
                esc(p.my_review.as_deref().unwrap_or("not reviewed")),
                p.additions + p.deletions,
                esc(&p.size),
                p.additions,
                p.deletions,
                p.changed_files,
                esc(&p.build),
                p.failed_check.as_deref().map(|c| format!(" ({})", esc(c))).unwrap_or_default(),
                esc(&p.decision),
                esc(since),
                esc(since),
                done_cell(&p.url, &p.updated_at, csrf),
            )
        })
        .collect()
}

fn pr_table(title: &str, prs: &[&Pr], csrf: Option<&str>) -> String {
    if prs.is_empty() {
        return String::new();
    }
    format!(
        r#"<section class="panel"><h3>{title} ({})</h3><div class="scroll"><table class="data-table sortable"><thead><tr><th>Pull request</th><th>Your review</th><th>Size</th><th>Build</th><th>Decision</th><th>Waiting since</th><th></th></tr></thead><tbody>{}</tbody></table></div></section>"#,
        prs.len(),
        pr_rows(prs, csrf)
    )
}

fn item_table(title: &str, items: &[&Item], csrf: Option<&str>) -> String {
    let esc = crate::dashboard::fleet::esc;
    if items.is_empty() {
        return String::new();
    }
    let rows: String = items
        .iter()
        .map(|i| {
            format!(
                r#"<tr><td data-sort="{}">{} {}<br><span class="dim">{} · {} · {}</span></td><td data-sort="{}">{}</td>{}</tr>"#,
                esc(&format!("{}#{:08}", i.repo, i.number)),
                link(&i.url, &format!("{}#{}", i.repo, i.number)),
                esc(&i.title),
                esc(&i.kind),
                esc(&i.author),
                esc(&i.account),
                esc(&i.waiting_since),
                esc(&i.waiting_since),
                done_cell(&i.url, &i.updated_at, csrf),
            )
        })
        .collect();
    format!(
        r#"<section class="panel"><h3>{title} ({})</h3><div class="scroll"><table class="data-table sortable"><thead><tr><th>Issue or pull request</th><th>Waiting since</th><th></th></tr></thead><tbody>{rows}</tbody></table></div></section>"#,
        items.len()
    )
}

/// What the owner marked done: url → the updatedAt it had then.
pub type DoneMarks = std::collections::HashMap<String, String>;

/// Whether an item marked done stays hidden: only while its updatedAt is
/// the one it had when marked (REQ-PRREVIEW-004).
pub fn hidden(done: &DoneMarks, url: &str, updated_at: &str) -> bool {
    done.get(url)
        .is_some_and(|u| !u.is_empty() && u == updated_at)
}

/// The queue without a session: no Done buttons, nothing hidden.
pub fn view(q: &Queue, account: Option<&str>) -> String {
    view_with(q, account, &DoneMarks::new(), None, crate::hub::now())
}

/// The queue, every source or only `account`: review requests to the
/// person, then to their teams, assigned PRs, assigned issues and mentions
/// without an answer. Done PRs stay in their section, greyed and last.
/// Items the owner marked done are hidden until they change; with a CSRF
/// token each row has a Done button and the page a Refresh button.
pub fn view_with(
    q: &Queue,
    account: Option<&str>,
    done: &DoneMarks,
    csrf: Option<&str>,
    now: i64,
) -> String {
    let esc = crate::dashboard::fleet::esc;
    let shown: Vec<&Snapshot> = q
        .accounts
        .iter()
        .filter(|s| account.is_none_or(|a| s.account == a))
        .collect();
    let all_prs: Vec<&Pr> = shown.iter().flat_map(|s| &s.prs).collect();
    let all_items: Vec<&Item> = shown.iter().flat_map(|s| &s.items).collect();
    let prs: Vec<&Pr> = all_prs
        .iter()
        .copied()
        .filter(|p| !hidden(done, &p.url, &p.updated_at))
        .collect();
    let items: Vec<&Item> = all_items
        .iter()
        .copied()
        .filter(|i| !hidden(done, &i.url, &i.updated_at))
        .collect();
    let n_hidden = all_prs.len() + all_items.len() - prs.len() - items.len();
    let pick = |f: &dyn Fn(&Pr) -> bool| prs.iter().copied().filter(|p| f(p)).collect::<Vec<_>>();
    let mine = pick(&|p| p.why == "me");
    let team = pick(&|p| p.why.starts_with("team:"));
    let assigned = pick(&|p| p.why == "assigned");
    let watched = pick(&|p| p.why == "author" || p.why == "repo");
    let assigned_issues: Vec<&Item> = items
        .iter()
        .copied()
        .filter(|i| i.why == "assigned")
        .collect();
    let mentioned: Vec<&Item> = items
        .iter()
        .copied()
        .filter(|i| i.why == "mentioned")
        .collect();
    let filter = if q.accounts.len() > 1 {
        let link = |label: &str, value: Option<&str>| {
            let on = value == account;
            let url = match value {
                Some(v) => format!("api/dashboard/reviews-partial?account={}", urlencode(v)),
                None => "api/dashboard/reviews-partial".into(),
            };
            format!(
                r##"<button type="button" class="nav-btn{}" hx-get="{}" hx-target="#content" hx-swap="innerHTML">{}</button>"##,
                if on { " active" } else { "" },
                esc(&url),
                esc(label)
            )
        };
        let mut f = link("All accounts", None);
        for s in &q.accounts {
            f.push_str(&link(&s.account, Some(&s.account)));
        }
        format!(r#"<nav class="nav account-filter" aria-label="Accounts">{f}</nav>"#)
    } else {
        String::new()
    };
    let errors: String = shown
        .iter()
        .filter_map(|s| {
            s.error.as_ref().map(|e| {
                let when = if s.failed_at > 0 {
                    format!(", {},", crate::timefmt::ago_html(s.failed_at, now))
                } else {
                    String::new()
                };
                let lists = if s.scanned_at > 0 {
                    format!(
                        "Its lists are from the last scan that worked, {}.",
                        crate::timefmt::ago_html(s.scanned_at, now)
                    )
                } else {
                    "No scan has worked yet, so it lists nothing.".into()
                };
                format!(
                    r#"<p class="warn">{}: the last scan{when} failed: {}. {lists}</p>"#,
                    esc(&s.account),
                    esc(e)
                )
            })
        })
        .collect();
    let sections = [
        pr_table("Review requested from you", &mine, csrf),
        pr_table("Review requested from your teams", &team, csrf),
        pr_table("Pull requests assigned to you", &assigned, csrf),
        item_table("Issues assigned to you", &assigned_issues, csrf),
        item_table("Mentions you have not answered", &mentioned, csrf),
        pr_table("Watched authors and repositories", &watched, csrf),
    ]
    .concat();
    let note = if !sections.is_empty() {
        String::new()
    } else if shown.iter().all(|s| s.scanned_at == 0) {
        r#"<p class="empty">The first scan has not finished.</p>"#.into()
    } else {
        r#"<p class="empty">Nothing waits for you.</p>"#.into()
    };
    let who: Vec<String> = shown.iter().map(|s| esc(&s.account)).collect();
    let oldest_scan = shown.iter().map(|s| s.scanned_at).filter(|t| *t > 0).min();
    let scanned = match oldest_scan {
        Some(t) => format!("updated {}", crate::timefmt::ago_html(t, now)),
        None => "not scanned yet".to_string(),
    };
    let hidden_note = if n_hidden > 0 {
        format!(" · {n_hidden} marked done, back when they change")
    } else {
        String::new()
    };
    let controls = match csrf {
        Some(_) => {
            r#" <button type="button" class="btn-small" id="queue-refresh">Refresh now</button> <span id="queue-status" role="status"></span>"#
        }
        None => "",
    };
    // the Done and Refresh handlers only go to the owner's page
    let owner_js = if csrf.is_some() { OWNER_JS } else { "" };
    format!(
        r#"<div class="overview reviews" id="my-queue" data-csrf="{csrf}"><h2>My queue</h2>{filter}<p>For {}: re-reviews first, then the longest waiting; done ones last. Click a column heading to sort.</p><p class="dim">{scanned}{hidden_note}{controls}</p>{errors}{note}{sections}<script>
(function () {{
  var root = document.getElementById("my-queue");
  if (!root) return;
  root.querySelectorAll("table.sortable th").forEach(function (th, col) {{
    th.style.cursor = "pointer";
    th.addEventListener("click", function () {{
      var table = th.closest("table"), body = table.tBodies[0];
      var asc = th.dataset.dir !== "asc";
      table.querySelectorAll("th").forEach(function (x) {{ delete x.dataset.dir; }});
      th.dataset.dir = asc ? "asc" : "desc";
      var key = function (tr) {{ var c = tr.children[th.cellIndex]; return c ? (c.dataset.sort || c.textContent).trim() : ""; }};
      Array.from(body.rows).sort(function (a, b) {{
        var x = key(a), y = key(b), nx = Number(x), ny = Number(y);
        var r = (x !== "" && y !== "" && !isNaN(nx) && !isNaN(ny)) ? nx - ny : x.localeCompare(y);
        return asc ? r : -r;
      }}).forEach(function (tr) {{ body.appendChild(tr); }});
    }});
  }});
{owner_js}}})();
</script></div>"#,
        if who.is_empty() {
            "nobody yet".to_string()
        } else {
            who.join(", ")
        },
        csrf = esc(csrf.unwrap_or("")),
    )
}

/// Done and Refresh in My queue, sent only with the owner's session.
const OWNER_JS: &str = r#"  var status = document.getElementById("queue-status");
  function post(path, body) {
    return fetch(path, {method: "POST", headers: {"Content-Type": "application/json", "X-Warte-CSRF": root.dataset.csrf}, body: JSON.stringify(body)});
  }
  root.querySelectorAll("button[data-done-url]").forEach(function (b) {
    b.addEventListener("click", function () {
      post("api/reviews/done", {url: b.dataset.doneUrl, updated_at: b.dataset.updated}).then(function (r) {
        if (r.ok) { b.closest("tr").remove(); } else { r.text().then(function (t) { if (status) status.textContent = t; }); }
      }).catch(function () { if (status) status.textContent = "Could not reach warte."; });
    });
  });
  var refresh = document.getElementById("queue-refresh");
  if (refresh) refresh.addEventListener("click", function () {
    post("api/reviews/refresh", {}).then(function (r) {
      return r.text().then(function (t) {
        status.textContent = r.ok ? "Scanning; reload in a minute." : t;
      });
    }).catch(function () { status.textContent = "Could not reach warte."; });
  });
"#;

pub fn urlencode(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                (b as char).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}
