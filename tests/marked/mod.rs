//! Private fields are shown to the owner only (REQ-AUTH-008): every private
//! field holds a marked word of its own, every route is called as everybody
//! who can call it, and a marked word that comes back to anyone but the owner
//! is on the list of wanted exceptions, with the reason. What tokens and wall
//! displays read is a table of its own, which a change of the pages' rule
//! leaves as it is.

mod plant;

use super::{claims, idp, routes, rs256, sign, sign_in, Server};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Mutex;

static PLANTED: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());

/// The marked word of one field, unique and plain.
fn w(field: &str) -> String {
    PLANTED.lock().unwrap().insert(field.to_string());
    format!("zq7-{field}-zz")
}

/// A repository whose name is marked; it is not on the public list.
fn repo(field: &str) -> String {
    format!("example-org/{}", w(field))
}

/// The marked fields in `text`, less those the reader named itself. A word cut
/// short by a view counts under what is left of it.
fn found(text: &str, asked: &str) -> BTreeSet<String> {
    let planted = PLANTED.lock().unwrap();
    let mut out = BTreeSet::new();
    for (i, _) in text.match_indices("zq7-") {
        let rest = &text[i + 4..];
        let end = rest
            .find(|c: char| !(c.is_ascii_alphanumeric() || c == '-'))
            .unwrap_or(rest.len());
        let rest = &rest[..end];
        let name = match rest.find("-zz") {
            Some(e) => rest[..e].to_string(),
            None => planted
                .iter()
                .find(|p| !rest.is_empty() && p.starts_with(rest))
                .cloned()
                .unwrap_or_else(|| format!("cut short: {rest}")),
        };
        if !asked.contains(&format!("zq7-{name}-zz")) {
            out.insert(name);
        }
    }
    out
}

#[derive(Clone, Default)]
struct Reader {
    /// What the exceptions call it.
    who: String,
    /// The agent of its token.
    agent: String,
    cookie: String,
    bearer: String,
    csrf: String,
}

/// A wanted answer: who, the route, the fields (`*` at the end: all that begin
/// so) and why. Tokens and wall displays only: a page is opened to a login in
/// src/login, by name.
type Wanted = (&'static str, &'static str, &'static str, &'static str);

const ANY: &str = "agents:read+agents:any";

const WANTED: &[Wanted] = &[
    (
        "display",
        "/api/airport",
        "hub-runner-job hub-runner-repo machine-instance machine-restarting machine-session",
        "the wall shows the jobs and the machines; the owner signed it in",
    ),
    (
        ANY,
        "/api/admission/trace",
        "trace-branch trace-repo",
        "the coordinator follows up branches without a trace",
    ),
    (
        ANY,
        "/api/agents",
        "agents-name agents-repo agents-right",
        "the coordinator sees which agents there are",
    ),
    (
        ANY,
        "/api/agents/{id}",
        "agents-name agents-repo agents-right",
        "the coordinator sees which agents there are",
    ),
    (
        ANY,
        "/api/agents/{id}/data",
        "action-* agents-name answer-note cired-* flake-ack-repo flake-job flake-repo \
         friction-text hardware-board hardware-claim note-text notice-* pickup-id recorded-* \
         rerun-* schedule-text stuck-*",
        "the coordinator reads what every agent stored",
    ),
    (
        ANY,
        "/api/agents/{id}/data",
        "attached-note attached-page attached-step attached-title",
        "the steps and the page of a decision, read where the decision is read",
    ),
    (
        "alerts:triage",
        "/api/alerts/triage/pending",
        "alert-new-context alert-new-key alert-new-text",
        "the triage run judges these alerts",
    ),
    (
        "architecture:read",
        "/api/architecture",
        "architecture-component architecture-model architecture-purpose architecture-zone",
        "a script checks the operator's own architecture file",
    ),
    (
        "briefing:write",
        "/api/briefing",
        "briefing-branch briefing-branch-repo briefing-bullet briefing-closed briefing-known \
         briefing-label briefing-line briefing-marker briefing-merged briefing-missing \
         briefing-model briefing-open briefing-open-repo briefing-red-repo \
         briefing-red-workflow briefing-rejected briefing-release briefing-repo",
        "the briefing run reads what it wrote",
    ),
    (
        "briefing:write",
        "/api/briefing/facts",
        "briefing-branch briefing-branch-repo briefing-closed briefing-known briefing-label \
         briefing-marker briefing-merged briefing-missing briefing-open briefing-open-repo \
         briefing-red-repo briefing-red-workflow briefing-release briefing-repo",
        "the briefing run writes its text from these facts",
    ),
    (
        "lanes:run",
        "/api/lanes/pending",
        "lane-queued-base lane-queued-head lane-repo recheck-class recheck-repro \
         recheck-summary recheck-test",
        "the runner reviews this candidate and checks these fixes",
    ),
    (
        "news:write",
        "/api/news",
        "news-excerpt news-link news-note news-source news-title",
        "the news run decides on these entries",
    ),
    (
        "news:write",
        "/api/news/sources",
        "news-result news-source news-url",
        "the news run sees which feed did not answer",
    ),
    (
        "triage:write",
        "/api/triage",
        "triage-done-author triage-done-outcome triage-done-repo triage-done-title \
         triage-done-url triage-error triage-new-author triage-new-repo triage-new-title \
         triage-new-url",
        "the triage run answers these issues",
    ),
    (
        "agents:data",
        "POST /api/agents/{id}/day-note/read",
        "goal-text-now note-line-now",
        "the owner's briefing goes to every agent",
    ),
    (
        "week_answers:read",
        "POST /api/agents/{id}/week-answers/read",
        "agents-name release-goal release-name week-asked week-closer week-next week-stop \
         week-wrong",
        "the coordinator reads the week's answers",
    ),
    (
        "push:claim",
        "POST /api/agents/{id}/workflow-push/bundle",
        "change-yes-bundle",
        "the helper pushes the approved commit",
    ),
];

/// Fields the owner finds on no page and no route, and why.
const SHOWN_NOWHERE: &[(&str, &str)] = &[
    (
        "alert-old-context",
        "goes with an alert that waits for its verdict",
    ),
    (
        "alert-old-by alert-old-model",
        "kept beside a verdict; the page shows the verdict",
    ),
    (
        "attention-other-doc attention-subject",
        "somebody else's hours",
    ),
    ("star-login star-other-project", "somebody else's stars"),
    (
        "change-new-bundle change-no-bundle change-yes-bundle",
        "for the push helper; the page shows the diff",
    ),
    (
        "change-new-path change-no-path change-yes-path",
        "the page shows the files of the diff",
    ),
    (
        "change-new-with change-no-with change-yes-with change-claim-by change-log",
        "the record of who approved and pushed; no page shows it",
    ),
    (
        "display-one-by display-two-by",
        "who signed a display in: the owner",
    ),
    ("enrol-host", "compared when a probe enrols"),
    (
        "finding-event-by",
        "the record of a finding's states; no page shows it",
    ),
    (
        "flaky-infra flaky-job flaky-repo flaky-workflow",
        "counted anew from the ledger for each view",
    ),
    (
        "flaky-reported-job flaky-reported-repo",
        "shown only beside a counted job of that name",
    ),
    (
        "github-account github-actions github-repo",
        "what a token may be made for; the command line lists it",
    ),
    (
        "held-note",
        "kept until it is written for the agent; then the agent reads it",
    ),
    (
        "hub-dispatcher hub-hosted-job hub-hosted-runner hub-queued-branch hub-runner-actor \
         hub-runner-base hub-runner-branch",
        "in the snapshot; the pages show the repository and the pull request",
    ),
    (
        "lane-done-result lane-done-target lane-queued-result lane-queued-target",
        "a lane's evidence; no page shows it",
    ),
    ("lane-head-repo", "the last candidate looked at"),
    (
        "ledger-branch",
        "tells main from other branches; no page shows it",
    ),
    ("news-key", "the feed's own id of an entry"),
    (
        "policy-action policy-resource",
        "a right that was taken back",
    ),
    (
        "policy-by policy-live-by tombstone-action tombstone-by tombstone-resource",
        "the record of who gave and took a right; no page shows it",
    ),
    ("push-label push-owner", "in the configuration only"),
    (
        "queue-done queue-done-by",
        "a pull request marked done that left the queue",
    ),
    ("revoked-host", "compared when a probe reports"),
    (
        "routing-foreign-cause routing-red-cause",
        "groups red runs of one cause; no page shows it",
    ),
    (
        "seam-bare seam-bare-title",
        "the Seams page lists seams only",
    ),
    (
        "security-accepted-by security-accepted-host security-accepted-rule \
         security-accepted-source security-accepted-subject",
        "an accepted finding leaves the page",
    ),
    ("telemetry-host", "whose key it is; no page shows it"),
    ("week-by", "who asked the week's questions"),
    (
        "withdrawn-agent withdrawn-by",
        "compared when a token is used",
    ),
];

/// Routes behind a login where the owner finds no private field, and why.
const NO_PRIVATE_FIELD: &[(&str, &str)] = &[
    ("/api/lanes/pending", "for the runner's token only"),
    ("/api/operator", "the duties' fixed names and times"),
    ("/workflow-changes/enrol", "a form; it stores nothing"),
];

/// Every (entry, field pattern) of a list whose entries hold several fields.
fn patterns<'a>(lists: impl Iterator<Item = &'a str>) -> Vec<(usize, &'a str)> {
    let one = |(n, l): (usize, &'a str)| l.split_whitespace().map(move |p| (n, p));
    lists.enumerate().flat_map(one).collect()
}

fn covers(pattern: &str, x: &str) -> bool {
    match pattern.strip_suffix('*') {
        Some(p) => x.starts_with(p),
        None => pattern == x,
    }
}

/// The addresses to call for one route: ids that exist and belong to the
/// marked agent, and the reader's own.
fn addresses(route: &str, own: &str) -> Vec<String> {
    let v = plant::victim();
    let one = |ids: &[&str]| ids.iter().map(|i| route.replace("{id}", i)).collect();
    let mut out: Vec<String> = match route {
        "/api/lanes/{id}/start" | "/api/lanes/{id}/report" => one(&["2", "1"]),
        "/api/agents/{id}" | "/api/agents/{id}/heartbeat" => one(&[plant::VICTIM, own]),
        "/api/agents/{id}/data" => vec![
            format!("/api/agents/{}/data?limit=500", plant::VICTIM),
            format!("/api/agents/{}/data?limit=500", plant::ALERTS),
        ],
        "/api/way/files/{sha256}" => vec![route.replace("{sha256}", &plant::way_file().0)],
        r if r.contains("{id}") => one(&[&v, own]),
        r => vec![r
            .replace("{agent_id}", plant::VICTIM)
            .replace("{host}", "ci-test")],
    };
    let asks: &[&str] = match route {
        "/workflow-changes" => &["id=1", "id=2", "id=3"],
        "/api/dashboard/ci-history-partial" => &["range=7d"],
        "/api/dashboard/machine-history-partial" => &["host=ci-test"],
        "/api/dashboard/machines-partial" => &["open=ci-test"],
        "/api/pressure" => &["host=ci-test"],
        "/api/admission" => &[
            "repo=open-app&kind=feature",
            "repo=HUB&kind=feature",
            "repo=TRACE&kind=fix&trace=missing",
            "repo=FINDING&kind=release",
        ],
        "/api/eta" | "/api/status.md" => &["repo=HUB&pr=3"],
        "/api/queue" => &["repo=open-app", "repo=HUB"],
        "/api/requeue" => &["repo=OFFER"],
        "/api/watch" => &["repo=HUB&pr=3&timeout=0"],
        "/api/runner-usage" => &["repo=LEDGER&from=2026-12-01&until=2026-12-02"],
        "/api/agents/{id}/workflow-changes" => {
            &["repo=example-org/open-app&base=0123456789abcdef0123456789abcdef01234567"]
        }
        _ => &[],
    };
    let first = out[0].clone();
    for q in asks {
        let q = q
            .replace("HUB", &w("hub-queued-repo"))
            .replace("TRACE", &w("trace-repo"))
            .replace("FINDING", &w("finding-repo"))
            .replace("OFFER", &w("requeue-offer-repo"))
            .replace("LEDGER", &w("ledger-repo"));
        out.push(format!("{first}?{q}"));
    }
    out
}

/// A body the route accepts, where one makes sense.
fn body(path: &str, agent: &str) -> Value {
    let route = path.split('?').next().unwrap();
    let last = |n: &str| route.ends_with(n);
    match route {
        "/api/agents/register" => {
            json!({"name": agent, "identity_type": "notice", "public_key": ""})
        }
        "/api/access/grant" => json!({"agent_id": plant::VICTIM, "rights": [], "granted_by": "x"}),
        "/api/access/revoke" => json!({"agent_id": plant::VICTIM, "rights": [], "revoked_by": "x"}),
        "/api/triage/done" => json!({"repo": "open-app", "number": 3, "outcome": "replied"}),
        "/api/news/state" => json!({"id": 1, "state": "read", "note": "x"}),
        "/api/alerts/triage/verdict" => {
            json!({"id": "alert-old", "verdict": "noise", "reason": "x", "model": "m"})
        }
        "/api/alerts/owner-verdict" => json!({"id": "alert-old", "verdict": "noise"}),
        "/api/requeue/clear" => json!({"repo": "open-app"}),
        "/api/security/accept" => {
            json!({"host": "ci-test", "source": "x", "rule": "x", "subject": "x"})
        }
        "/api/decisions/answer" => json!({"notice_id": "n-open", "revision": 1, "option_id": "a"}),
        "/api/owner-actions/done" | "/api/owner-actions/undo" | "/api/owner-actions/reopen" => {
            json!({"id": "action-open"})
        }
        "/api/reviews/done" => json!({"url": "https://github.com/example-org/open-app/pull/1",
            "updated_at": "2026-12-01T00:00:00Z"}),
        "/api/workflow-changes/challenge" => json!({"item": 1}),
        "/api/workflow-changes/refuse" => json!({"item": 1, "reason": "x"}),
        r if r.starts_with("/api/lanes/findings/") => json!({"id": 1}),
        _ if last("/data") => json!({"data_type": "note", "content": "x"}),
        _ if last("/inbox/ack") => json!({"id": "ci-red-7", "action": "claimed"}),
        _ if last("/answers/wait") => json!({"wait": 0}),
        _ if last("/owner-actions/withdraw") => json!({"id": "action-open", "reason": "x"}),
        _ if last("/rerun") => {
            json!({"repo": "example-org/open-app", "run": 7, "reason": "try again"})
        }
        _ if last("/next-release") => json!({"release": "v1", "ready": 1, "total": 2, "goal": "g",
            "goal_reached": false}),
        _ if last("/workflow-push/bundle") => json!({"item": 2}),
        _ if last("/workflow-push/report") => {
            json!({"item": 2, "ok": false, "revoked": true, "error": "x", "log": []})
        }
        _ if last("/findings/accept") => json!({"id": 1}),
        _ if last("/findings/fixed") => json!({"id": 3, "test": "x", "red_run": 7, "green_run": 8,
            "commit": "0123456789abcdef0123456789abcdef01234567"}),
        r if r.starts_with("/api/lanes/") && last("/report") => {
            json!({"model": "m", "tokens": 1, "minutes": 1,
            "executions": [{"kind": "probe", "target": "t", "exit_code": 0, "result": "r"}],
            "findings": [], "rechecks": [{"finding_id": 6, "red_then_green": true}]})
        }
        _ => json!({}),
    }
}

/// The answer to one request: its status and the marked fields in it.
async fn ask(
    http: &reqwest::Client,
    s: &Server,
    r: &Reader,
    method: &str,
    path: &str,
) -> (u16, BTreeSet<String>) {
    let url = format!("{}{path}", s.base);
    let mut q = match method {
        "GET" => http.get(url),
        "PUT" => http.put(url).json(&body(path, &r.agent)),
        _ => http.post(url).json(&body(path, &r.agent)),
    };
    if method != "GET" {
        q = q.header("Origin", &s.base).header("X-Warte-CSRF", &r.csrf);
    }
    if !r.cookie.is_empty() {
        q = q.header("Cookie", &r.cookie);
    }
    if !r.bearer.is_empty() {
        q = q.bearer_auth(&r.bearer);
    }
    // no answer at all counts as status 0
    let Ok(a) = q.send().await else {
        return (0, BTreeSet::new());
    };
    let code = a.status().as_u16();
    // what the answer says beside its text counts too
    let mut text = format!("{:?}\n", a.headers());
    text += &String::from_utf8_lossy(&a.bytes().await.unwrap_or_default());
    // a page the owner reads escapes nothing in a marked word
    (code, found(&text, path))
}

/// Signing out would end a session that is still needed.
fn callable(route: &str) -> bool {
    !route.starts_with("/auth/") && !route.starts_with("/ci")
}

/// Every route as every reader. What came back to whom, by reader and route,
/// and what the owner saw, by route.
type Seen = BTreeMap<(String, String), BTreeSet<String>>;

/// Every answer to everybody but the owner, by route and reader: the status of
/// each address and the marked fields.
type Answers = BTreeMap<(String, String), (Vec<u16>, BTreeSet<String>)>;

/// The third part: answers that say the request did not reach its route.
async fn everybody_reads(
    owner_only: bool,
) -> (
    Seen,
    BTreeMap<String, BTreeSet<String>>,
    Vec<String>,
    Answers,
) {
    let (i, iss) = idp().await;
    let mut rights: Vec<Vec<String>> = vec![];
    if !owner_only {
        let known: BTreeSet<&str> = warte::auth::known_rights().into_iter().collect();
        rights = known.iter().map(|r| vec![r.to_string()]).collect();
        // the one pair that is meant to be held together
        rights.push(vec!["agents:read".into(), "agents:any".into()]);
    }
    let agents: Vec<(String, Vec<String>)> = rights
        .into_iter()
        .enumerate()
        .map(|(n, r)| (format!("reader-{n}"), r))
        .collect();
    let helper = agents
        .iter()
        .find(|(_, r)| r[0] == warte::auth::RIGHT_PUSH_CLAIM)
        .map_or("push-helper", |(n, _)| n);
    let (s, tokens, pool) = plant::serve(&iss, owner_only, &agents, helper).await;
    plant::complete(&pool).await;

    let owner = Reader {
        who: "owner".into(),
        cookie: sign_in(&s, &i, "u1", "c1").await,
        ..Default::default()
    };
    *i.role.lock().unwrap() = "member".into();
    let cookie = sign_in(&s, &i, "u2", "c2").await;
    let mut c = claims(&iss, Some("member"));
    c["sub"] = "u2".into();
    let mut readers = vec![
        Reader {
            who: "nobody".into(),
            ..Default::default()
        },
        Reader {
            who: "member".into(),
            // from the server's own key: with owner_only on, no page tells a
            // member its token
            csrf: s.csrf_token(cookie.trim_start_matches("warte_session=")),
            cookie,
            ..Default::default()
        },
        Reader {
            who: "member's provider token".into(),
            bearer: sign(rs256(), c),
            ..Default::default()
        },
        Reader {
            who: "display".into(),
            cookie: format!("warte_display={}", plant::DISPLAY_KEY),
            ..Default::default()
        },
    ];
    for ((agent, r), t) in agents.iter().zip(tokens) {
        readers.push(Reader {
            who: r.join("+"),
            agent: agent.clone(),
            bearer: t,
            ..Default::default()
        });
    }
    let http = warte::tls::http()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(std::time::Duration::from_secs(60))
        .build()
        .unwrap();
    let all = routes();
    let (mut got, mut owners): (Seen, BTreeMap<_, BTreeSet<_>>) = Default::default();
    let mut asked = 0;
    let mut odd = vec![];
    let mut answers = Answers::new();
    let mut note = |route: String, who: &str, code: u16, f: &BTreeSet<String>| {
        let a = answers.entry((route, who.to_string())).or_default();
        a.0.push(code);
        a.1.extend(f.iter().cloned());
    };
    // reads first, the owner's among them: a write could change a marked field
    for (method, route) in all.iter().filter(|(m, r)| *m == "GET" && callable(r)) {
        for r in readers.iter().chain([&owner]) {
            for path in addresses(route, &r.agent) {
                asked += 1;
                let (code, f) = ask(&http, &s, r, method, &path).await;
                if code == 0 || code == 405 || (code >= 500 && code != 503) {
                    odd.push(format!("{} GET {path}: {code}", r.who));
                }
                if r.who != "owner" {
                    note(format!("GET {route}"), &r.who, code, &f);
                }
                let to = match r.who.as_str() {
                    "owner" => owners.entry(route.clone()).or_default(),
                    who => got.entry((who.into(), route.clone())).or_default(),
                };
                to.extend(f);
            }
        }
    }
    for (method, route) in all.iter().filter(|(m, r)| *m != "GET" && callable(r)) {
        for r in &readers {
            for path in addresses(route, &r.agent) {
                asked += 1;
                let (code, f) = ask(&http, &s, r, method, &path).await;
                if code == 0 || code == 405 {
                    odd.push(format!("{} {method} {path}: {code}", r.who));
                }
                note(format!("{method} {route}"), &r.who, code, &f);
                got.entry((r.who.clone(), format!("{method} {route}")))
                    .or_default()
                    .extend(f);
            }
        }
    }
    println!(
        "{asked} requests, {} routes, {} readers",
        all.len(),
        readers.len() + 1
    );
    got.retain(|_, f| !f.is_empty());
    (got, owners, odd, answers)
}

const TOKENS_AND_DISPLAYS: &str = "tests/fixtures/tokens_and_displays.txt";

/// What a request without a login, a wall display and a token of each right
/// get from every route: readers | statuses | marked fields.
fn recorded(answers: &Answers) -> String {
    let mut by: BTreeMap<_, Vec<&str>> = BTreeMap::new();
    for ((route, who), a) in answers {
        if !who.starts_with("member") {
            by.entry((route, a)).or_default().push(who);
        }
    }
    let mut out = String::from(
        "# What tokens and displays read. Rewrite: UPDATE_FIXTURES=1 cargo test --test auth tokens_and_displays\n",
    );
    for ((route, (codes, fields)), who) in by {
        let codes: Vec<String> = codes.iter().map(u16::to_string).collect();
        let fields: Vec<&str> = fields.iter().map(String::as_str).collect();
        let row = format!(
            "{route} | {} | {} | {}",
            who.join(", "),
            codes.join(" "),
            fields.join(" ")
        );
        out += row.trim_end();
        out.push('\n');
    }
    out
}

// rivet: verifies REQ-AUTH-008
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn tokens_and_displays_read_what_the_table_says() {
    let (_, _, odd, answers) = everybody_reads(false).await;
    assert!(odd.is_empty(), "{odd:#?}");
    let now = recorded(&answers);
    let file = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(TOKENS_AND_DISPLAYS);
    if std::env::var_os("UPDATE_FIXTURES").is_some() {
        std::fs::write(&file, &now).unwrap();
        return;
    }
    let before = std::fs::read_to_string(&file).unwrap_or_else(|_| {
        panic!("no {TOKENS_AND_DISPLAYS}: UPDATE_FIXTURES=1 cargo test --test auth tokens_and_displays")
    });
    let (a, b): (BTreeSet<&str>, BTreeSet<&str>) =
        (before.lines().collect(), now.lines().collect());
    let (gone, new): (Vec<_>, Vec<_>) = (a.difference(&b).collect(), b.difference(&a).collect());
    assert!(
        before == now,
        "{TOKENS_AND_DISPLAYS} says otherwise\nin the table only: {gone:#?}\nanswered now: {new:#?}"
    );
}

/// The findings as a table, readers with the same answer on one line.
fn table(got: &Seen) -> String {
    let mut by: BTreeMap<(&String, &BTreeSet<String>), Vec<&str>> = BTreeMap::new();
    for ((who, route), fields) in got {
        by.entry((route, fields)).or_default().push(who);
    }
    by.iter()
        .map(|((route, f), who)| {
            let f: Vec<&str> = f.iter().map(String::as_str).collect();
            format!("{route} | {} | {}\n", who.join(", "), f.join(" "))
        })
        .collect()
}

// rivet: verifies REQ-AUTH-008
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_private_field_is_shown_to_the_owner_only() {
    let (mut got, owners, odd, _) = everybody_reads(false).await;
    let wanted = patterns(WANTED.iter().map(|w| w.2));
    let mut used = BTreeSet::new();
    for ((who, route), fields) in &mut got {
        fields.retain(|f| {
            let hit = wanted.iter().find(|(n, x)| {
                let (r, p, ..) = WANTED[*n];
                r == who && p == route && covers(x, f)
            });
            if let Some(w) = hit {
                used.insert(w);
            }
            hit.is_none()
        });
    }
    got.retain(|_, f| !f.is_empty());
    let mut wrong = vec![];
    for (who, route, ..) in WANTED {
        if who.starts_with("member") {
            wrong.push(format!("a page is opened to a login in src/login: {route}"));
        }
    }
    if !got.is_empty() {
        wrong.push(format!("shown to others than the owner:\n{}", table(&got)));
    }
    if !odd.is_empty() {
        wrong.push(format!("requests that did not reach their route: {odd:#?}"));
    }
    for w in &wanted {
        if !used.contains(w) {
            let (who, route, ..) = WANTED[w.0];
            wrong.push(format!(
                "a wanted exception that does not happen: {who} {route} {}",
                w.1
            ));
        }
    }
    // each marked word reaches the owner, or a list says why it reaches nobody
    let seen: BTreeSet<&String> = owners.values().flatten().collect();
    let planted = PLANTED.lock().unwrap().clone();
    let nowhere = patterns(SHOWN_NOWHERE.iter().map(|x| x.0));
    let never: Vec<&String> = planted
        .iter()
        .filter(|p| !seen.contains(p) && !nowhere.iter().any(|(_, x)| covers(x, p)))
        .collect();
    if !never.is_empty() {
        wrong.push(format!("the owner sees these nowhere: {never:?}"));
    }
    for (_, x) in &nowhere {
        let hit = planted.iter().any(|p| covers(x, p));
        if !hit || seen.iter().any(|p| covers(x, p)) {
            wrong.push(format!("not a field shown nowhere: {x}"));
        }
    }
    // a closed route without a marked word was not tested
    for (route, fields) in &owners {
        let open = warte::login::class_of(route) == warte::login::Class::Public;
        let listed = NO_PRIVATE_FIELD.iter().any(|(r, _)| r == route);
        if !open && fields.is_empty() != listed {
            wrong.push(format!(
                "{route} has no test data: {}, listed: {listed}",
                fields.is_empty()
            ));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

// rivet: verifies REQ-AUTH-008
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn with_owner_only_no_login_but_the_owner_reads_a_private_field() {
    let (got, _, odd, _) = everybody_reads(true).await;
    // the wall display is signed in by the owner and shows what it is for
    let got: Seen = got
        .into_iter()
        .filter(|((w, _), _)| w != "display")
        .collect();
    assert!(
        got.is_empty() && odd.is_empty(),
        "\n{}{odd:#?}",
        table(&got)
    );
}
