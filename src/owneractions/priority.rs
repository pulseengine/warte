//! What waits on the owner, ranked (REQ-OWNERACT-005, owner 2026-12-03:
//! "with a priority and an explanation why"). Posted owner actions and what
//! warte collects itself (red main, critical findings, review requests, green
//! pull requests waiting for the owner's merge) become one list of chores,
//! each with a rank warte computes and one line naming the rule that gave it.
//! A poster cannot raise its own rank: only what warte verifies does.
//!
//! - P1: red main (a red default-branch run warte sees), a critical security
//!   finding, and a decision of an always-open kind.
//! - P2: an irreversible step (merge; setting or confirm not marked
//!   reversible), every decision.
//! - P3: an item other open items wait on, by how many.
//! - P4: the rest (mechanical), oldest first.

use super::{DoneWhen, Item};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};

/// A rank and the one line saying why.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Prio {
    pub rank: u8,
    pub reason: String,
    /// Within P3: how many open items wait on it.
    #[serde(skip)]
    pub waiting: usize,
}

/// One thing on the owner, posted or collected.
#[derive(Debug, Clone, Serialize)]
pub struct Chore {
    /// The posted item's id (it has a Done button); none when collected.
    pub id: Option<String>,
    pub machine: String,
    /// What to do, e.g. `merge example-org/tool#12`.
    pub title: String,
    pub why: String,
    /// None for a v1 post: shown as "not said".
    pub unblocks: Option<String>,
    pub reversible: bool,
    /// What the page says about undoing (REQ-DECIDE-012): `true` only when the
    /// agent stated it, `false` when the agent stated it or warte's own rule
    /// counts the step as irreversible, none when neither is known.
    #[serde(skip)]
    pub undo_said: Option<bool>,
    pub command: Option<String>,
    pub url: Option<String>,
    /// The posting agent, or `warte` when collected.
    pub from: String,
    pub posted_by: Option<String>,
    pub at: String,
    pub prio: Prio,
    pub red: Vec<&'static str>,
    pub stale: bool,
    pub done_when: Option<String>,
    /// A posted step GitHub's web pages can't do (a push, or nothing names
    /// the page): it waits for the owner's computer (REQ-OWNERACT-018).
    #[serde(default)]
    pub computer: bool,
    /// The key a posted item and a collected one share: `pr:<repo>#<n>`,
    /// `run:<name>:<id>`.
    #[serde(skip)]
    pub key: Option<String>,
    /// Set on an adversarial finding's chore: its buttons.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lane: Option<LaneChore>,
}

/// An adversarial finding's chore: the finding and the owner's buttons for
/// it, each posting to `/api/lanes/findings/{action}` (REQ-LANE-006).
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct LaneChore {
    pub finding: i64,
    pub actions: Vec<&'static str>,
}

/// What warte verified, for ranking posted items.
#[derive(Debug, Clone, Default)]
pub struct Ctx {
    /// Red default-branch runs: (repository name without owner, lowercase; run id).
    pub red_runs: BTreeSet<(String, u64)>,
    pub now: i64,
    /// The GitHub web host links go to: the GHE host, or empty for
    /// github.com (REQ-OWNERACT-018).
    pub web_host: String,
}

fn epoch(t: &str) -> Option<i64> {
    chrono::DateTime::parse_from_rfc3339(t)
        .ok()
        .map(|t| t.timestamp())
}

/// "3 h", "2 days": how long since `at`.
pub fn age(at: &str, now: i64) -> String {
    let Some(t) = epoch(at) else {
        return "age unknown".into();
    };
    let s = (now - t).max(0);
    if s < 3600 {
        format!("{} min", s / 60)
    } else if s < 2 * 86_400 {
        format!("{} h", s / 3600)
    } else {
        format!("{} days", s / 86_400)
    }
}

/// How many open items wait on each id (only ids of open items count).
pub fn waiting(open: &[Item]) -> BTreeMap<String, usize> {
    let ids: BTreeSet<&str> = open.iter().map(|i| i.id.as_str()).collect();
    let mut out = BTreeMap::new();
    for i in open {
        for w in &i.action.waits_on {
            if ids.contains(w.as_str()) && *w != i.id {
                *out.entry(w.clone()).or_insert(0) += 1;
            }
        }
    }
    out
}

fn name_of(repo: &str) -> String {
    repo.rsplit('/').next().unwrap_or(repo).to_ascii_lowercase()
}

/// The shared key of a `done_when`.
pub fn key_of(dw: &DoneWhen) -> Option<String> {
    match dw {
        DoneWhen::PrMerged { repo, number } => {
            Some(format!("pr:{}#{number}", repo.to_ascii_lowercase()))
        }
        DoneWhen::RunSuccess { repo, run } => Some(format!("run:{}:{run}", name_of(repo))),
        _ => None,
    }
}

/// A posted item's rank: the first rule that holds.
pub fn rank(i: &Item, waits: &BTreeMap<String, usize>, ctx: &Ctx) -> Prio {
    let p = |rank, reason: String, waiting| Prio {
        rank,
        reason,
        waiting,
    };
    if let DoneWhen::RunSuccess { repo, run } = &i.done_when {
        if ctx.red_runs.contains(&(name_of(repo), *run)) {
            return p(1, format!("P1: red main: run {run} on {repo}"), 0);
        }
    }
    let a = &i.action;
    if !a.is_reversible() {
        return p(
            2,
            format!("P2: cannot be undone ({})", a.action.as_str()),
            0,
        );
    }
    let n = waits.get(&i.id).copied().unwrap_or(0);
    if n > 0 {
        let items = if n == 1 { "item waits" } else { "items wait" };
        return p(3, format!("P3: {n} {items} on this"), n);
    }
    p(
        4,
        format!(
            "P4: mechanical ({}), {} old",
            a.action.as_str(),
            age(&i.received_at, ctx.now)
        ),
        0,
    )
}

/// A posted item as a chore.
pub fn chore(i: &Item, agent: &str, waits: &BTreeMap<String, usize>, ctx: &Ctx) -> Chore {
    let a = &i.action;
    Chore {
        id: Some(i.id.clone()),
        machine: a.machine.clone(),
        title: format!("{} {}", a.action.as_str(), a.repo),
        why: a.why.clone(),
        unblocks: a.unblocks.clone(),
        reversible: a.is_reversible(),
        // "can" only when the agent said it; "cannot" also when warte ranks it so
        undo_said: a.reversible.or((!a.is_reversible()).then_some(false)),
        command: Some(a.command.clone()),
        url: a.web_link(&ctx.web_host),
        computer: a.needs_computer(&ctx.web_host),
        from: agent.to_string(),
        posted_by: a.posted_by.clone(),
        at: i.received_at.clone(),
        prio: rank(i, waits, ctx),
        red: i.red.clone(),
        stale: i.stale,
        done_when: Some(a.done_when.clone()),
        key: key_of(&i.done_when),
        lane: None,
    }
}

/// Merge the collected chores into the posted ones: a collected chore with the
/// key of a posted one is shown once, as the posted one with the better rank;
/// then everything sorted by rank (P3 by how many wait), then oldest first.
pub fn merge(mut posted: Vec<Chore>, collected: Vec<Chore>) -> Vec<Chore> {
    for c in collected {
        let same = c
            .key
            .as_ref()
            .and_then(|k| posted.iter_mut().find(|p| p.key.as_ref() == Some(k)));
        match same {
            Some(p) => {
                if c.prio.rank < p.prio.rank {
                    p.prio = c.prio;
                }
            }
            None => posted.push(c),
        }
    }
    posted.sort_by(|a, b| {
        (a.prio.rank, std::cmp::Reverse(a.prio.waiting), epoch(&a.at)).cmp(&(
            b.prio.rank,
            std::cmp::Reverse(b.prio.waiting),
            epoch(&b.at),
        ))
    });
    posted
}

/// Chores by machine, `any` last, each group in the merged order.
pub fn by_machine(chores: &[Chore]) -> Vec<(String, Vec<&Chore>)> {
    let mut g: BTreeMap<(bool, String), Vec<&Chore>> = BTreeMap::new();
    for c in chores {
        g.entry((c.machine == "any", c.machine.clone()))
            .or_default()
            .push(c);
    }
    let mut out: Vec<(String, Vec<&Chore>)> = g.into_iter().map(|((_, m), v)| (m, v)).collect();
    // the group holding the most urgent chore first, `any` last among equals
    out.sort_by_key(|(m, v)| (v.first().map(|c| c.prio.rank).unwrap_or(9), m == "any"));
    out
}

// ---------- collected ----------

/// A red default-branch workflow as a chore (P1).
pub fn red_main(org: &str, r: &crate::briefing::RedRun, now: i64) -> Chore {
    let at = chrono::DateTime::from_timestamp(r.at, 0)
        .map(|t| t.to_rfc3339_opts(chrono::SecondsFormat::Secs, true))
        .unwrap_or_default();
    let repo = if org.is_empty() {
        r.repo.clone()
    } else {
        format!("{org}/{}", r.repo)
    };
    Chore {
        id: None,
        machine: "any".into(),
        title: format!("fix or rerun {} on {repo}", r.workflow),
        why: format!("{} is red on the default branch ({})", r.workflow, r.kind),
        unblocks: Some(format!(
            "a green {} again; until then every merge on {} lands on red",
            r.workflow, r.repo
        )),
        reversible: true,
        undo_said: None,
        command: None,
        url: (!org.is_empty())
            .then(|| format!("https://github.com/{org}/{}/actions/runs/{}", r.repo, r.run)),
        from: "warte".into(),
        posted_by: None,
        prio: Prio {
            rank: 1,
            reason: format!(
                "P1: red main: {} on {} for {}",
                r.workflow,
                r.repo,
                age(&at, now)
            ),
            waiting: 0,
        },
        at,
        red: vec![],
        stale: false,
        done_when: None,
        computer: false,
        key: Some(format!("run:{}:{}", r.repo.to_ascii_lowercase(), r.run)),
        lane: None,
    }
}

/// Red scheduled runs folded into one P3 chore (REQ-OWNERACT-014): a red
/// scheduled run blocks no merge, and routing already sends each to its
/// repository's agent and, unclaimed, to the coordinator. `None` when none.
pub fn red_scheduled(reds: &[&crate::briefing::RedRun], now: i64) -> Option<Chore> {
    let first = reds.iter().min_by_key(|r| r.at)?;
    let at = chrono::DateTime::from_timestamp(first.at, 0)
        .map(|t| t.to_rfc3339_opts(chrono::SecondsFormat::Secs, true))
        .unwrap_or_default();
    let mut repos: Vec<&str> = reds.iter().map(|r| r.repo.as_str()).collect();
    repos.sort_unstable();
    repos.dedup();
    let n = repos.len();
    let list = reds
        .iter()
        .map(|r| {
            let t = chrono::DateTime::from_timestamp(r.at, 0)
                .map(|t| t.to_rfc3339_opts(chrono::SecondsFormat::Secs, true))
                .unwrap_or_default();
            format!("{} on {} ({})", r.workflow, r.repo, age(&t, now))
        })
        .collect::<Vec<_>>()
        .join("; ");
    Some(Chore {
        id: None,
        machine: "any".into(),
        title: format!(
            "scheduled runs red on {n} {}",
            if n == 1 { "repo" } else { "repos" }
        ),
        why: list,
        unblocks: Some(
            "nothing waits on these; each repo's agent has them, and the coordinator gets the ones nobody claims".into(),
        ),
        reversible: true,
        undo_said: None,
        command: None,
        url: None,
        from: "warte".into(),
        posted_by: None,
        prio: Prio {
            rank: 3,
            reason: format!(
                "P3: {} scheduled {} red, oldest {}",
                reds.len(),
                if reds.len() == 1 { "run" } else { "runs" },
                age(&at, now)
            ),
            waiting: 0,
        },
        at,
        red: vec![],
        stale: false,
        done_when: None,
        computer: false,
        key: Some("red-scheduled".into()),
        lane: None,
    })
}

/// Jobs waiting for a runner past the threshold, folded into one P3 chore
/// across repositories (REQ-ROUTE-007): repository, workflow, runner
/// labels and age of each. Each repository's agent has its own in its
/// inbox. `None` when none.
pub fn stuck_queue(s: &[crate::routing::stuck::Stuck], hours: u32, now: i64) -> Option<Chore> {
    let first = s.iter().min_by_key(|x| x.since)?;
    let rfc = |t: i64| {
        chrono::DateTime::from_timestamp(t, 0)
            .map(|t| t.to_rfc3339_opts(chrono::SecondsFormat::Secs, true))
            .unwrap_or_default()
    };
    let at = rfc(first.since);
    let mut repos: Vec<&str> = s.iter().map(|x| x.repo.as_str()).collect();
    repos.sort_unstable();
    repos.dedup();
    let n = repos.len();
    let jobs: u32 = s.iter().map(|x| x.jobs).sum();
    let list = s
        .iter()
        .map(|x| {
            format!(
                "{} {} of {} on {} waiting for {} ({})",
                x.jobs,
                if x.jobs == 1 { "job" } else { "jobs" },
                x.workflow,
                x.repo,
                if x.pool.is_empty() {
                    "a runner"
                } else {
                    x.pool.as_str()
                },
                age(&rfc(x.since), now)
            )
        })
        .collect::<Vec<_>>()
        .join("; ");
    Some(Chore {
        id: None,
        machine: "any".into(),
        title: format!(
            "jobs waiting for a runner over {hours} h on {n} {}",
            if n == 1 { "repo" } else { "repos" }
        ),
        why: list,
        unblocks: Some(
            "whatever those runs gate; a runner that never comes shows as a long queue, not a failure, and each repo's agent has its own".into(),
        ),
        reversible: true,
        undo_said: None,
        command: None,
        url: None,
        from: "warte".into(),
        posted_by: None,
        prio: Prio {
            rank: 3,
            reason: format!(
                "P3: {jobs} {} queued over {hours} h, oldest {}",
                if jobs == 1 { "job" } else { "jobs" },
                age(&at, now)
            ),
            waiting: 0,
        },
        at,
        red: vec![],
        stale: false,
        done_when: None,
        key: Some("stuck-queue".into()),
        lane: None,
        computer: false,
    })
}

/// A critical security finding as a chore (P1), grouped under its host.
pub fn finding(o: &crate::findings::Open, now: i64) -> Chore {
    let f = &o.finding;
    Chore {
        id: None,
        machine: o.host.clone(),
        title: format!("look at {} {} on {}", f.source, f.rule, o.host),
        why: format!(
            "critical finding about {}, seen {} times",
            f.subject, f.count
        ),
        unblocks: Some("the host is trusted again; until then treat it as suspect".into()),
        reversible: true,
        undo_said: None,
        command: None,
        url: Some("#security".into()),
        from: "warte".into(),
        posted_by: None,
        prio: Prio {
            rank: 1,
            reason: format!(
                "P1: critical security finding for {}",
                age(&f.first_seen, now)
            ),
            waiting: 0,
        },
        at: f.first_seen.clone(),
        red: vec![],
        stale: false,
        done_when: None,
        computer: false,
        key: None,
        lane: None,
    }
}

/// What the collection of pull requests needs from `[owner_actions]`.
#[derive(Debug, Clone, Default)]
pub struct MergeRule {
    /// Repositories where only the owner merges (owner/name, any case).
    pub repos: Vec<String>,
    /// A pull request with this label is merged by a gate, not the owner.
    pub automerge_label: String,
}

/// Pull requests from the review scan: green ones waiting for the owner's
/// merge (P2) in the rule's repositories, and those whose review is
/// requested from the owner (P4).
pub fn pull_requests(prs: &[crate::reviews::Pr], rule: &MergeRule, now: i64) -> Vec<Chore> {
    let mut out: Vec<Chore> = vec![];
    let mut seen = BTreeSet::new();
    for p in prs {
        let key = format!("pr:{}#{}", p.repo.to_ascii_lowercase(), p.number);
        let only_owner = rule.repos.iter().any(|r| r.eq_ignore_ascii_case(&p.repo));
        let labelled = p
            .labels
            .iter()
            .any(|l| l.eq_ignore_ascii_case(&rule.automerge_label));
        let base = |title: String, why: String, unblocks: String, reversible, prio| Chore {
            id: None,
            machine: "any".into(),
            title,
            why,
            unblocks: Some(unblocks),
            reversible,
            undo_said: (!reversible).then_some(false),
            command: None,
            url: Some(p.url.clone()),
            from: "warte".into(),
            posted_by: None,
            at: p
                .requested_at
                .clone()
                .unwrap_or_else(|| p.created_at.clone()),
            prio,
            red: vec![],
            stale: false,
            done_when: None,
            computer: false,
            key: Some(key.clone()),
            lane: None,
        };
        if only_owner && p.build == "green" && !labelled && p.decision != "CHANGES_REQUESTED" {
            if seen.insert(key.clone()) {
                out.push(base(
                    format!("merge {}#{}", p.repo, p.number),
                    format!("“{}” is green and waits for your merge", p.title),
                    "the change lands; until then it waits, and later work stacks on it".into(),
                    false,
                    Prio {
                        rank: 2,
                        reason: format!(
                            "P2: merge cannot be undone; green for {}",
                            age(&p.updated_at, now)
                        ),
                        waiting: 0,
                    },
                ));
            }
        } else if (p.why == "me" || p.why.starts_with("team:"))
            && (p.my_review.is_none() || p.re_review)
            && seen.insert(key.clone())
        {
            out.push(base(
                format!("review {}#{}", p.repo, p.number),
                format!("your review is requested on “{}” ({})", p.title, p.size),
                "the author can merge; until then the change waits on you".into(),
                true,
                Prio {
                    rank: 4,
                    reason: format!(
                        "P4: review requested {} ago",
                        age(p.requested_at.as_deref().unwrap_or(&p.created_at), now)
                    ),
                    waiting: 0,
                },
            ));
        }
    }
    out
}
