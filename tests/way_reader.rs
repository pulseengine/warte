//! The way page reads each project's records from its default branch
//! (DD-WAY-001): what the files say, and only that, gives a step its colour.
//! GitHub is a small server here, with invented projects.

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use warte::way::fetch::{pass, Seen};
use warte::way::report::{read, Report, WayConfig};
use warte::way::{state, Place, Record, Stage};

const PK8: &[u8] = include_bytes!("fixtures/oidc-test-rsa.pk8");
const HEAD: &str = "00112233445566778899aabbccddeeff00112233";
const PNG: &[u8] = b"\x89PNG recorded";

#[derive(Default)]
struct Hub {
    /// Project -> path -> content.
    files: BTreeMap<String, BTreeMap<String, Vec<u8>>>,
    /// Every request after the token, and what the token was asked for.
    asked: Vec<String>,
    perms: Vec<Value>,
    /// Paths answered with this status instead.
    broken: BTreeMap<String, u16>,
    /// CI runs: id -> (commit, conclusion).
    runs: BTreeMap<u64, (String, &'static str)>,
    /// Commits that contain the newest release.
    contain: Vec<String>,
    /// Commits the default branch does not have.
    off_main: Vec<String>,
    truncated: bool,
}
type Shared = Arc<Mutex<Hub>>;

fn git_name(b: &[u8]) -> String {
    let mut c = ring::digest::Context::new(&ring::digest::SHA1_FOR_LEGACY_USE_ONLY);
    c.update(format!("blob {}\0", b.len()).as_bytes());
    c.update(b);
    hex::encode(c.finish())
}

fn sha256(b: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    hex::encode(Sha256::digest(b))
}

async fn token(State(h): State<Shared>, Json(body): Json<Value>) -> Response {
    if let Some(s) = h.lock().unwrap().broken.get("token") {
        return StatusCode::from_u16(*s).unwrap().into_response();
    }
    h.lock().unwrap().perms.push(body["permissions"].clone());
    let answer = json!({"token": "t", "expires_at": "2099-01-01T00:00:00Z",
                        "permissions": body["permissions"]});
    (StatusCode::CREATED, Json(answer)).into_response()
}

async fn repo(
    State(h): State<Shared>,
    Path((org, name, rest)): Path<(String, String, String)>,
) -> Response {
    let mut h = h.lock().unwrap();
    assert_eq!(org, "example-org");
    h.asked.push(format!("{name}/{rest}"));
    if let Some(s) = h.broken.get(&format!("{name}/{rest}")) {
        return StatusCode::from_u16(*s).unwrap().into_response();
    }
    let Some(files) = h.files.get(&name) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let part: Vec<&str> = rest.split('/').collect();
    let body = match part[..] {
        ["commits", "HEAD"] => json!({"sha": HEAD,
            "html_url": format!("https://github.example/{org}/{name}/commit/{HEAD}")}),
        ["git", "trees", HEAD] => {
            let all = files.iter().map(|(p, b)| {
                json!({"path": p, "type": "blob", "mode": "100644",
                       "sha": git_name(b), "size": b.len()})
            });
            json!({"truncated": h.truncated, "tree": all.collect::<Vec<_>>()})
        }
        ["git", "blobs", sha] => {
            return match files.values().find(|b| git_name(b) == sha) {
                Some(b) => b.clone().into_response(),
                None => StatusCode::NOT_FOUND.into_response(),
            }
        }
        ["releases", "latest"] => json!({"tag_name": "v1.0.0"}),
        ["compare", range] => {
            let has = match range.strip_prefix("v1.0.0...") {
                Some(c) => h.contain.iter().any(|x| x == c),
                None => {
                    let c = range.strip_suffix(&format!("...{HEAD}")).unwrap();
                    !h.off_main.iter().any(|x| x == c)
                }
            };
            json!({"status": if has { "ahead" } else { "diverged" }})
        }
        ["actions", "runs", id] => match h.runs.get(&id.parse().unwrap()) {
            Some((sha, "")) => json!({"status": "in_progress", "head_sha": sha}),
            Some((sha, end)) => json!({"status": "completed", "conclusion": end, "head_sha": sha}),
            None => return StatusCode::NOT_FOUND.into_response(),
        },
        _ => return StatusCode::NOT_FOUND.into_response(),
    };
    Json(body).into_response()
}

struct T {
    hub: Shared,
    cfg: WayConfig,
    app: warte::ghtoken::GithubAppConfig,
    dir: tempfile::TempDir,
    seen: Seen,
}

impl T {
    async fn pass(&mut self) -> Vec<String> {
        pass(&self.cfg, &self.app, &mut self.seen).await
    }
    fn report(&self, name: &str) -> Report {
        let (good, bad) = read(&self.cfg.dir);
        assert!(bad.is_empty(), "{bad:?}");
        good.into_iter().find(|r| r.project == name).unwrap()
    }
    fn put(&self, project: &str, path: &str, content: impl AsRef<[u8]>) {
        let mut h = self.hub.lock().unwrap();
        let p = h.files.entry(project.into()).or_default();
        p.insert(path.into(), content.as_ref().to_vec());
    }
}

const WAY: &str = r#"
artifacts:
  - {id: REQ-G, type: requirement, title: Someone else builds on it, status: approved,
     tags: ["way:goal", "way:to:the robot"], description: It crosses the room.}
  - {id: REQ-10, type: requirement, title: Ten, status: approved, tags: ["way:step:10"]}
  - {id: REQ-5B, type: requirement, title: Five b, status: approved, tags: ["way:step:5b"]}
  - {id: REQ-5A, type: requirement, title: Five a, status: verified, tags: ["way:step:5a"],
     description: What the step asks for.}
  - {id: REQ-2, type: requirement, title: Two, status: approved, tags: ["way:step:2"]}
  - {id: REQ-L, type: requirement, title: Across the yard, status: draft, tags: ["way:later:1"]}
  - id: DD-H
    type: design-decision
    title: The parts do not fit
    status: approved
    tags: ["way:hold:REQ-2", "said-by:app", "said-by:tool", "said-at:2026-03-19T18:46:00+01:00"]
    description: "Why it waits:\n- one\n- two"
  - {id: TEST-OWN, type: verification, title: Own test, status: approved, description: One run only.,
     links: [{type: verifies, target: REQ-2}]}
  - {id: REQ-OLD, type: requirement, title: Is out and not closed in rivet, status: approved, release: v1.0.0, tags: [release-goal]}
  - {id: REQ-NOW, type: requirement, title: Splits the work, status: approved, release: v1.9.0,
     tags: [release-goal, "step:app:REQ-2"]}
  - {id: REQ-NEXT, type: requirement, title: Later release, status: approved, release: v1.10.0, tags: [release-goal]}
"#;

fn run(id: &str, artifact: &str, place: &str, commit: &str, status: &str, more: &str) -> String {
    format!(
        "run: {{id: {id}, timestamp: \"2026-03-12T10:00:00Z\", environment: \"{place}\", commit: \"{commit}\"{more}}}\n\
         results: [{{artifact: {artifact}, status: {status}, message: short}}]\n"
    )
}

const RIVET: &str =
    "project: {name: x}\nsources: [{path: artifacts, format: generic-yaml}]\nresults: results\n";

async fn start() -> T {
    let hub = Shared::default();
    let app = Router::new()
        .route("/app/installations/{id}/access_tokens", post(token))
        .route("/repos/{org}/{name}/{*rest}", get(repo))
        .with_state(hub.clone());
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let api = format!("http://127.0.0.1:{}", l.local_addr().unwrap().port());
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    let dir = tempfile::tempdir().unwrap();
    let key = dir.path().join("app.pem");
    let pem = format!(
        "-----BEGIN PRIVATE KEY-----\n{}\n-----END PRIVATE KEY-----\n",
        STANDARD.encode(PK8)
    );
    std::fs::write(&key, pem).unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&key, std::fs::Permissions::from_mode(0o600)).unwrap();
    let app = toml::from_str(&format!(
        "app_id = 9\ninstallation_id = 4\naccount = \"example-org\"\nkey_path = {:?}\napi_base = {api:?}\n",
        key.display().to_string()
    ))
    .unwrap();
    let cfg: WayConfig = toml::from_str(&format!(
        "dir = {:?}\norg = \"example-org\"\nprojects = [\"app\", \"tool\"]\nsteps_from = \"app\"\n",
        dir.path().join("way").display().to_string()
    ))
    .unwrap();
    cfg.check(true).unwrap();
    let t = T {
        hub,
        cfg,
        app,
        dir,
        seen: Seen::default(),
    };
    for p in ["app", "tool"] {
        t.put(p, "rivet.yaml", RIVET);
        t.put(p, "artifacts/none.yaml", "artifacts: []");
    }
    t.put("app", "artifacts/way.yaml", WAY);
    t
}

fn records(r: &Report, step: &str) -> Vec<Record> {
    let of = r.results.iter().filter(|e| e.step == step);
    of.map(|e| e.record.clone()).collect()
}

// rivet: verifies REQ-WAY-001
#[tokio::test]
async fn the_way_and_the_release_come_from_the_tags_on_the_default_branch() {
    let mut t = start().await;
    t.put(
        "tool",
        "artifacts/a.yaml",
        "artifacts: [{id: REQ-T, title: Other goal, status: approved, tags: [\"way:goal\"]}]",
    );
    assert_eq!(t.pass().await, Vec::<String>::new());
    let r = t.report("app");
    assert_eq!(r.commit, HEAD);
    let w = r.way.unwrap();
    assert_eq!(
        (w.goal.as_str(), w.to.as_str()),
        ("Someone else builds on it", "the robot")
    );
    assert_eq!(w.first_proof, "It crosses the room.");
    let nos: Vec<&str> = w.steps.iter().map(|s| s.no.as_str()).collect();
    assert_eq!(nos, ["2", "5a", "5b", "10"], "in the order of the numbers");
    assert_eq!(w.later, ["Across the yard"]);
    let h = w.hold.unwrap();
    assert_eq!(
        (h.step.as_str(), h.said_by.as_str()),
        ("REQ-2", "app, tool")
    );
    // the time of a statement counts, in its own time zone
    assert_eq!(h.said_at.to_rfc3339(), "2026-03-19T17:46:00+00:00");
    assert!(!h.day_only);
    assert_eq!(h.points, ["one", "two"]);
    // the lowest release after the newest that is out (v1.0.0)
    let rel = r.release.unwrap();
    assert_eq!(
        (rel.version.as_str(), rel.steps),
        ("v1.9.0", vec!["REQ-2".to_string()])
    );
    // a second project cannot define the way
    assert!(t.report("tool").way.is_none());
    // warte only reads
    let h = t.hub.lock().unwrap();
    assert_eq!(h.perms, [json!({"actions": "read", "contents": "read"})]);
}

// rivet: verifies REQ-WAY-002
#[tokio::test]
async fn a_colour_comes_only_from_a_run_file_of_the_branch() {
    let mut t = start().await;
    t.put("tool", "artifacts/a.yaml", r#"
artifacts:
  - {id: TEST-A, title: A, status: approved, tags: ["step:app:REQ-10"], description: Not shown much.}
  - {id: TEST-B, title: B, status: approved, tags: ["step:other:REQ-10"]}
  - {id: TEST-S, title: S, status: approved, tags: ["step:app:REQ-10", "way:not-evidence"]}
"#);
    let c = "abcdef0123";
    t.hub.lock().unwrap().contain.push(c.into());
    t.put(
        "app",
        "results/own.yaml",
        run("r1", "TEST-OWN", "emulator", c, "pass", ""),
    );
    t.put(
        "app",
        "results/step.yaml",
        run("r2", "REQ-5A", "drone board: X1", "abcdef9999", "pass", ""),
    );
    t.put(
        "app",
        "results/lost.yaml",
        run("r3", "TEST-GONE", "drone board: X1", c, "pass", ""),
    );
    t.put(
        "app",
        "results/word.yaml",
        run("r4", "TEST-OWN", "drone board: X1", c, "fine", ""),
    );
    t.put(
        "app",
        "results/when.yaml",
        "run: {id: r5}\nresults: [{artifact: TEST-OWN, status: pass}]",
    );
    t.put("app", "results/bad.yaml", "run: [");
    t.put(
        "app",
        "elsewhere/x.yaml",
        run("r6", "TEST-OWN", "drone board: X1", c, "pass", ""),
    );
    t.put(
        "tool",
        "results/a.yaml",
        run("r1", "TEST-A", "computer", c, "fail", ""),
    );
    t.put(
        "tool",
        "results/b.yaml",
        run("r2", "TEST-B", "drone board: X1", c, "pass", ""),
    );
    t.put(
        "tool",
        "results/s.yaml",
        run("r3", "TEST-S", "drone board: X1", c, "pass", ""),
    );
    assert_eq!(t.pass().await, Vec::<String>::new());

    let r = t.report("app");
    let two = records(&r, "REQ-2");
    let s = state(&two);
    assert_eq!((s.stage, s.place), (Stage::Begun, Some(Place::Emulator)));
    assert_eq!(two.len(), 1, "a file outside results/ is no result");
    let five = records(&r, "REQ-5A");
    assert!(state(&five).all_green);
    let of = |id: &str| r.results.iter().find(|e| e.record.artifact == id).unwrap();
    assert_eq!(of("TEST-OWN").in_newest, Some(true));
    assert_eq!(of("REQ-5A").in_newest, Some(false));
    assert_eq!(of("TEST-OWN").limits, "One run only.");
    assert_eq!(of("REQ-5A").limits, "", "what a step asks for is no limit");
    assert_eq!(
        of("TEST-OWN").link,
        format!("https://github.example/example-org/app/blob/{HEAD}/results/own.yaml")
    );
    let p = r.problems.join("\n");
    for part in [
        "results/lost.yaml: one result",
        "\"fine\" is no result",
        "results/when.yaml names no time",
        "results/bad.yaml is not valid",
    ] {
        assert!(p.contains(part), "{part} in {p}");
    }
    assert_eq!(r.problems.len(), 4, "{p}");

    let r = t.report("tool");
    let ten = records(&r, "REQ-10");
    let s = state(&ten);
    assert_eq!(
        (s.stage, s.place),
        (Stage::Failing, Some(Place::Computer)),
        "a result that does not count yet lends no colour"
    );
    assert_eq!(r.elsewhere, 1, "a step of another way");
    assert!(r.problems.is_empty(), "{:?}", r.problems);
}

// rivet: verifies REQ-WAY-002
#[tokio::test]
async fn a_ci_run_that_does_not_confirm_a_result_takes_its_colour() {
    let mut t = start().await;
    let c = "abcdef0123";
    let full = format!("{c}{}", "0".repeat(30));
    {
        let mut h = t.hub.lock().unwrap();
        h.runs.insert(1, (full.clone(), "success"));
        h.runs.insert(2, ("f".repeat(40), "success"));
        h.runs.insert(3, (full.clone(), "failure"));
        h.runs.insert(5, (full, ""));
    }
    let url = |repo: &str, id: u32| {
        format!(", source: \"https://github.example/{repo}/actions/runs/{id}\"")
    };
    let cases = [
        ("a", "pass", url("example-org/app", 1), "", true),
        (
            "b",
            "pass",
            url("example-org/app", 2),
            "does not confirm",
            false,
        ),
        (
            "c",
            "pass",
            url("example-org/app", 3),
            "does not confirm",
            false,
        ),
        // a red run confirms a failure
        ("d", "fail", url("example-org/app", 3), "", true),
        // a run GitHub forgot, one of another repository, and none
        ("e", "pass", url("example-org/app", 4), "", false),
        ("f", "pass", url("other/app", 2), "", false),
        ("g", "pass", String::new(), "", false),
        (
            "h",
            "pass",
            url("example-org/app", 5),
            "has not finished",
            false,
        ),
    ];
    for (id, status, source, _, _) in &cases {
        t.put(
            "app",
            &format!("results/{id}.yaml"),
            run(id, "TEST-OWN", "drone board: X1", c, status, source),
        );
    }
    assert_eq!(t.pass().await, Vec::<String>::new());
    let r = t.report("app");
    for (id, _, _, doubt, seen) in &cases {
        let e = r.results.iter().find(|e| e.record.run == *id).unwrap();
        assert_eq!(
            e.record.doubt.is_empty(),
            doubt.is_empty(),
            "{id}: {}",
            e.record.doubt
        );
        assert!(e.record.doubt.contains(doubt), "{id}");
        assert_eq!(e.seen_run.is_some(), *seen, "{id}");
        assert_eq!(e.record.proven_place().is_some(), doubt.is_empty(), "{id}");
        assert_eq!(e.run_unknown, matches!(*id, "e" | "f"), "{id}");
    }
    // a run started again that ends red takes the colour back
    let full = format!("{c}{}", "0".repeat(30));
    t.hub.lock().unwrap().runs.insert(1, (full, "failure"));
    assert_eq!(t.pass().await, Vec::<String>::new());
    let r = t.report("app");
    let a = r.results.iter().find(|e| e.record.run == "a").unwrap();
    assert!(a.record.doubt.contains("does not confirm"));
}

// rivet: verifies REQ-WAY-003
#[tokio::test]
async fn a_private_or_changed_file_is_not_shown_and_gives_no_colour() {
    let mut t = start().await;
    let cite = |id: &str, uri: &str, sha: &str| {
        format!(
            "  - {{id: {id}, title: {id}, status: approved, tags: [\"step:app:REQ-2\"], \
                 fields: {{cited-source: {{uri: {uri}, kind: file, sha256: {sha}}}}}}}\n"
        )
    };
    let is = sha256(PNG);
    let y = format!(
        "artifacts:\n{}{}{}",
        cite("T-HERE", "evidence/a.png", &is.to_uppercase()),
        cite("T-PRIVATE", "evidence/private.mp4", &"1".repeat(64)),
        cite("T-CHANGED", "evidence/b.png", &is)
    );
    t.put("app", "artifacts/files.yaml", y);
    t.put("app", "evidence/a.png", PNG);
    t.put("app", "evidence/b.png", b"\x89PNG another");
    for id in ["T-HERE", "T-PRIVATE", "T-CHANGED"] {
        t.put(
            "app",
            &format!("results/{id}.yaml"),
            run(id, id, "drone board: X1", "abcdef0123", "pass", ""),
        );
    }
    assert_eq!(t.pass().await, Vec::<String>::new());
    let r = t.report("app");
    let of = |id: &str| r.results.iter().find(|e| e.record.artifact == id).unwrap();
    assert!(of("T-HERE").record.proven_place().is_some());
    assert!(of("T-PRIVATE").record.doubt.contains("private"));
    assert!(of("T-CHANGED").record.doubt.contains("not the one"));
    for id in ["T-PRIVATE", "T-CHANGED"] {
        assert!(of(id).record.proven_place().is_none(), "{id}");
    }
    let kept = std::fs::read_dir(t.cfg.dir.join("files")).unwrap().count();
    assert_eq!(kept, 1, "only the file with its checksum");
    let (bytes, kind) = warte::way::report::file(&t.cfg.dir, &is).unwrap();
    assert_eq!((bytes.as_slice(), kind), (PNG, "image/png"));
    let html = warte::way::view::page(
        std::slice::from_ref(&r),
        &[],
        "",
        chrono::Utc::now(),
        &|s| s == is,
    );
    assert!(
        html.contains("Not shown: its file is private or missing, not checked."),
        "{html}"
    );
    assert!(
        html.contains("No colour: its file is private or missing, not checked."),
        "{html}"
    );
    // the file changes in the repository: warte's own copy is not shown or kept
    t.put("app", "evidence/a.png", b"\x89PNG a later one");
    assert_eq!(t.pass().await, Vec::<String>::new());
    let r = t.report("app");
    let html = warte::way::view::page(&[r], &[], "", chrono::Utc::now(), &|s| s == is);
    assert!(!html.contains("<img"), "{html}");
    assert!(warte::way::report::file(&t.cfg.dir, &is).is_none());
}

// rivet: verifies REQ-WAY-002
#[tokio::test]
async fn what_rivet_reads_another_way_never_looks_better_here() {
    let mut t = start().await;
    let c = "abcdef0123";
    t.put(
        "app",
        "artifacts/more.yaml",
        r#"
artifacts:
  - {id: T-BESIDE, title: B, status: approved, tags: ["step:app:REQ-2"],
     cited-source: {uri: evidence/gone.txt, kind: file, sha256: "11"}}
  - {id: T-NOPATH, title: N, status: approved, tags: ["step:app:REQ-2"], fields: {cited-source: somewhere}}
  - {id: T-TWICE, title: One, status: approved, tags: ["step:app:REQ-10"]}
  - {id: REQ-5A, type: requirement, title: Five a, status: approved}
"#,
    );
    t.put(
        "app",
        "artifacts/z.yaml",
        "artifacts: [{id: T-TWICE, title: Two, status: approved}]",
    );
    for (id, status) in [
        ("T-BESIDE", "pass"),
        ("T-NOPATH", "pass"),
        ("T-TWICE", "fail"),
        ("REQ-5A", "pass"),
    ] {
        t.put(
            "app",
            &format!("results/{id}.yaml"),
            run(id, id, "drone board: X1", c, status, ""),
        );
    }
    // rivet reads only what lies directly in the folder
    t.put(
        "app",
        "results/draft/x.yaml",
        run("draft", "TEST-OWN", "drone board: X1", c, "pass", ""),
    );
    assert_eq!(t.pass().await, Vec::<String>::new());
    let r = t.report("app");
    let two = records(&r, "REQ-2");
    assert_eq!(two.len(), 2, "{two:?}");
    assert!(two.iter().all(|x| x.proven_place().is_none()), "{two:?}");
    let ten = records(&r, "REQ-10");
    assert_eq!(state(&ten).stage, Stage::Failing, "of either entry");
    let w = r.way.as_ref().unwrap();
    let five = w.steps.iter().find(|s| s.id == "REQ-5A").unwrap();
    assert!(!five.verified, "only one of the two says so");
    assert_eq!(r.unread, 0);

    // a run file that says nothing readable is named, and counted
    t.put(
        "app",
        "results/odd.yaml",
        "run: {id: o, timestamp: \"2026-03-12T10:00:00Z\"}\nresult: [x]\n",
    );
    assert_eq!(t.pass().await, Vec::<String>::new());
    let r = t.report("app");
    assert_eq!(r.unread, 1);
    assert!(r.problems.join("\n").contains("odd.yaml has no list"));
    // it can only belong to a step that the project's entries name
    let feeds = r.feeds.expect("every entry was read");
    assert!(feeds.contains(&"REQ-2".to_string()), "{feeds:?}");
    assert!(!feeds.contains(&"REQ-NOWHERE".to_string()), "{feeds:?}");
    // with an entry file unread as well it may be any step
    t.put("app", "artifacts/broken.yaml", "artifacts: [{id: ");
    assert_eq!(t.pass().await, Vec::<String>::new());
    assert_eq!(t.report("app").feeds, None);
}

// rivet: verifies REQ-WAY-002
#[tokio::test]
async fn many_runs_do_not_freeze_a_project_and_a_late_result_is_new() {
    let mut t = start().await;
    let c = "abcdef0123";
    let long = "x".repeat(4000);
    let y = format!("artifacts: [{{id: T-MANY, title: M, status: approved, tags: [\"step:app:REQ-2\"], description: {long}}}]");
    t.put("app", "artifacts/many.yaml", y);
    let one = |n: u32, status: &str| {
        let at = format!(
            "2026-02-{:02}T{:02}:{:02}:00Z",
            1 + n / 1000,
            n % 1000 / 60,
            n % 1000 % 60
        );
        format!("run: {{id: r{n}, timestamp: \"{at}\", environment: \"drone board: X1\", commit: \"{c}\"}}\nresults: [{{artifact: T-MANY, status: {status}}}]\n")
    };
    for n in 0..1300 {
        t.put("app", &format!("results/{n}.yaml"), one(n, "pass"));
    }
    assert_eq!(t.pass().await, Vec::<String>::new());
    let r = t.report("app");
    assert_eq!((r.results.len(), r.older), (5, 1295));
    assert!(r.results.iter().all(|e| e.came.is_none()), "the first look");
    // results dated in the future push out none of the real ones
    for n in 0..9 {
        let later = one(n, "pass")
            .replace("2026-02", "2199-02")
            .replace("id: r", "id: f");
        t.put("app", &format!("results/f{n}.yaml"), later);
    }
    // as the page shows it: it leaves out what is dated in the future
    let failing = |r: &Report| {
        let now = chrono::Utc::now();
        let html = warte::way::view::page(std::slice::from_ref(r), &[], "", now, &|_| false);
        html.matches("wy-dot begun failing").count()
    };
    assert_eq!(t.pass().await, Vec::<String>::new());
    let before = failing(&t.report("app"));
    t.put("app", "results/1300.yaml", one(1300, "fail"));
    // a commit GitHub cannot compare does not stop the reading
    let odd = one(1299, "pass")
        .replace(c, "abcdef7777")
        .replace("r1299", "odd");
    t.put("app", "results/odd.yaml", odd);
    let compare = "app/compare/v1.0.0...abcdef7777".to_string();
    t.hub.lock().unwrap().broken.insert(compare, 422);
    assert_eq!(t.pass().await, Vec::<String>::new());
    let r = t.report("app");
    assert!(
        failing(&r) > before,
        "{before}: a later pass repairs nothing"
    );
    let of = |run: &str| r.results.iter().find(|e| e.record.run == run).unwrap();
    assert_eq!(of("r1299").record.commit, c, "still there");
    assert_eq!(of("r1300").came, Some(r.sent_at));
    assert_eq!(of("odd").in_newest, None);
}

// rivet: verifies REQ-WAY-002
#[tokio::test]
async fn a_project_that_cannot_be_read_keeps_its_last_report_and_is_named() {
    let mut t = start().await;
    let c = "abcdef0123";
    t.put(
        "app",
        "results/own.yaml",
        run("r1", "TEST-OWN", "emulator", c, "pass", ""),
    );
    t.hub
        .lock()
        .unwrap()
        .broken
        .insert("tool/commits/HEAD".into(), 500);
    let e = t.pass().await;
    assert_eq!(e, ["tool: GitHub answered 500"]);
    let first = t.report("app");
    let (good, _) = read(&t.cfg.dir);
    assert_eq!(good.len(), 1, "nothing is made up for the other one");

    // an incomplete list would look like results that are gone
    t.hub.lock().unwrap().broken.clear();
    t.hub.lock().unwrap().truncated = true;
    let e = t.pass().await;
    assert!(
        e.iter().all(|e| e.contains("incomplete")) && e.len() == 2,
        "{e:?}"
    );
    let mut now = t.report("app");
    assert!(now.trouble.contains("incomplete"), "{}", now.trouble);
    now.trouble.clear();
    assert_eq!(now, first);

    // no access at all: each last reading says so at once, not after a day
    t.hub.lock().unwrap().truncated = false;
    t.hub.lock().unwrap().broken.insert("token".into(), 401);
    assert_eq!(t.pass().await.len(), 1);
    let mut now = t.report("app");
    assert_eq!(now.trouble, "GitHub gave warte no access");
    now.trouble.clear();
    assert_eq!(now, first);
    t.hub.lock().unwrap().broken.clear();

    // the second full pass asks for no file again
    t.hub.lock().unwrap().truncated = false;
    t.hub.lock().unwrap().asked.clear();
    assert_eq!(t.pass().await, Vec::<String>::new());
    let h = t.hub.lock().unwrap();
    let blobs = h
        .asked
        .iter()
        .filter(|a| a.starts_with("app/git/blobs"))
        .count();
    assert_eq!(blobs, 0, "{:?}", h.asked);
    assert!(
        !h.asked.iter().any(|a| a.starts_with("app/compare")),
        "{:?}",
        h.asked
    );
    drop(h);
    assert_eq!(t.report("app").results, first.results);
    assert_eq!(t.report("app").trouble, "");
    assert!(t.dir.path().join("way/reports/tool.json").exists());
}

// rivet: verifies REQ-WAY-002
#[tokio::test]
async fn a_source_that_matches_no_file_is_said_and_not_taken_for_an_empty_project() {
    for (path, says) in [("gone", "gone, named"), ("./", "., named")] {
        let mut t = start().await;
        t.put("tool", "rivet.yaml", RIVET.replace("artifacts", path));
        assert_eq!(t.pass().await, Vec::<String>::new());
        let r = t.report("tool");
        assert_eq!(r.unread, 1, "{path}");
        assert!(r.problems[0].contains(says), "{:?}", r.problems);
        assert_eq!(t.report("app").unread, 0);
    }
}

// rivet: verifies REQ-WAY-002
#[test]
fn the_section_is_refused_when_a_name_could_leave_its_folder() {
    let cfg = |org: &str, projects: &[&str], from: &str| WayConfig {
        dir: "/nowhere".into(),
        note: String::new(),
        org: org.into(),
        projects: projects.iter().map(|p| p.to_string()).collect(),
        steps_from: from.into(),
        interval_s: 600,
        open: false,
        releases_open: false,
    };
    assert!(cfg("example-org", &["app"], "app").check(true).is_ok());
    assert!(cfg("", &[], "").check(false).is_ok(), "nothing is read");
    assert!(cfg("example-org", &["app"], "app").check(false).is_err());
    assert!(cfg("example-org", &["app"], "tool").check(true).is_err());
    for bad in ["", "..", "a/b", "../x", ".hidden", "a b", "a?b"] {
        assert!(
            cfg("example-org", &[bad], bad).check(true).is_err(),
            "{bad}"
        );
        assert!(cfg(bad, &["app"], "app").check(true).is_err(), "{bad}");
    }
}

// rivet: verifies REQ-WAY-005
#[tokio::test]
async fn a_version_outside_the_main_branch_is_found_until_it_is_merged() {
    let mut t = start().await;
    let (on, off, gone) = ("aaaaaaa1", "bbbbbbb2", "ccccccc3");
    for (n, c) in [(1, on), (2, off), (3, gone)] {
        let id = format!("r{n}");
        let day = run(&id, "TEST-OWN", "emulator", c, "pass", "");
        t.put("app", &format!("results/{id}.yaml"), day);
    }
    // a note in brackets behind the commit does not hide it
    let noted = run(
        "r2",
        "TEST-OWN",
        "emulator",
        "bbbbbbb2 (not public)",
        "pass",
        "",
    );
    t.put("app", "results/r2.yaml", noted);
    let word = run("r4", "TEST-OWN", "emulator", "unknown", "pass", "");
    t.put("app", "results/r4.yaml", word);
    let path = |c: &str| format!("app/compare/{c}...{HEAD}");
    {
        let mut h = t.hub.lock().unwrap();
        h.off_main.push(off.into());
        h.broken.insert(path(gone), 404);
    }
    let marks = |t: &T| -> Vec<Option<bool>> {
        let r = t.report("app");
        let of = |id: &str| r.results.iter().find(|e| e.record.run == id).unwrap();
        ["r1", "r2", "r3", "r4"].map(|id| of(id).on_main).to_vec()
    };
    assert_eq!(t.pass().await, Vec::<String>::new());
    assert_eq!(marks(&t), [Some(true), Some(false), Some(false), None]);
    let r = t.report("app");
    let two = r.results.iter().find(|e| e.record.run == "r2").unwrap();
    assert_eq!(two.record.commit, off);
    assert!(two.record.proven_place().is_some(), "it keeps its colour");
    // GitHub is asked once for each while the branch stays where it is
    assert_eq!(t.pass().await, Vec::<String>::new());
    let asked = |t: &T, c: &str| {
        let h = t.hub.lock().unwrap();
        h.asked.iter().filter(|a| **a == path(c)).count()
    };
    assert_eq!([on, off, gone].map(|c| asked(&t, c)), [1, 1, 1]);
    // no answer is no verdict, and the other results are read all the same
    t.seen = Seen::default();
    t.hub.lock().unwrap().broken.insert(path(off), 502);
    assert_eq!(t.pass().await, Vec::<String>::new());
    assert_eq!(marks(&t), [Some(true), None, Some(false), None]);
    // merged meanwhile: the mark goes away by itself
    t.hub.lock().unwrap().broken.remove(&path(off));
    t.hub.lock().unwrap().off_main.clear();
    assert_eq!(t.pass().await, Vec::<String>::new());
    assert_eq!(marks(&t)[1], Some(true));
}

// rivet: verifies REQ-WAY-006
#[tokio::test]
async fn the_way_is_shown_only_when_it_is_open() {
    use axum::Extension;
    use warte::login::{Identity, Role};
    use warte::way::routes;
    let sha = |b: &[u8]| {
        use sha2::{Digest, Sha256};
        hex::encode(Sha256::digest(b))
    };
    let png: &[u8] = b"\x89PNG one";
    let page_of = |r: Response| async move {
        let code = r.status().as_u16();
        let b = axum::body::to_bytes(r.into_body(), 1 << 20).await.unwrap();
        (code, String::from_utf8_lossy(&b).into_owned())
    };
    // each page has a switch of its own
    for (open, next_open) in [(false, false), (true, false), (false, true)] {
        let d = tempfile::tempdir().unwrap();
        let way = d.path().join("way");
        for f in ["reports", "files"] {
            std::fs::create_dir_all(way.join(f)).unwrap();
        }
        std::fs::write(way.join("files").join(sha(png)), png).unwrap();
        let report = json!({"schema_version": 1, "project": "app",
            "sent_at": "2026-12-23T10:00:00Z",
            "plan": {"newest": "", "behind": 0, "unplanned": 0, "ahead": [{"version": "v1.0.0",
                "goal": "the-next-goal", "goals": 1, "ready": 0, "total": 0}]},
            "way": {"goal": "the-far-goal", "to": "the robot", "steps": []}});
        std::fs::write(way.join("reports/app.json"), report.to_string()).unwrap();
        let config = warte::config::Config {
            way: Some(WayConfig {
                dir: way,
                open,
                releases_open: next_open,
                ..Default::default()
            }),
            db_path: d.path().join("state.db"),
            ca_cert_path: d.path().join("ca.pem"),
            ca_key_path: d.path().join("ca-key.pem"),
            ..Default::default()
        };
        let db = warte::db::Database::connect(&config.db_path).await.unwrap();
        let s = warte::server::build_state(config, db).unwrap();
        let owner = || {
            Some(Extension(Identity {
                sub: "u1".into(),
                name: "owner".into(),
                role: Role::Owner,
            }))
        };
        let way = page_of(routes::partial(State(s.clone()), owner()).await).await;
        let next = page_of(routes::releases(State(s.clone()), owner()).await).await;
        assert_eq!(way.1.contains("the-far-goal"), open, "{}", way.1);
        assert_eq!(next.1.contains("the-next-goal"), next_open, "{}", next.1);
        for (p, open) in [(&way.1, open), (&next.1, next_open)] {
            assert_eq!(p.contains("not open yet"), !open, "{p}");
        }
        let file = routes::file(
            State(s.clone()),
            Path(sha(png)),
            owner(),
            axum::http::HeaderMap::new(),
        );
        assert_eq!(page_of(file.await).await.0, if open { 200 } else { 404 });
        let menu = warte::dashboard::nav_state(State(s), warte::names::Names::All).await;
        let menu: Value = serde_json::from_str(&page_of(menu).await.1).unwrap();
        let closed = menu["closed"].as_array().unwrap();
        for (v, open) in [("the-way", open), ("releases", next_open)] {
            assert_eq!(closed.contains(&json!(v)), !open, "{v}: {menu}");
        }
    }
}
