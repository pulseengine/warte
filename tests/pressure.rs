//! Disk pressure (REQ-PRESSURE-001, REQ-PRESSURE-002, DD-PRESSURE-001).

use std::net::Ipv4Addr;
use std::path::{Path, PathBuf};
use std::time::Duration;
use warte::probe::pressure::{
    candidates, git_check, held, is_session_id, judge, measure, process_cwds, size_bytes, slug,
    worst, Agent, Kind, Live, Thresholds, Use, Verdict,
};
use warte::probe::{Cpu, Disk, Memory, Os, Report};

const SID: &str = "1fda52ce-6246-43d4-abfc-83ffee08f158";
const SID2: &str = "0b7f3e2a-1111-4222-8333-944455556666";

// rivet: verifies REQ-PRESSURE-001
#[test]
fn verdicts_follow_the_thresholds_and_the_worst_volume_wins() {
    let t = Thresholds::default();
    assert_eq!(t.verdict(9.9), Verdict::Critical);
    assert_eq!(t.verdict(14.0), Verdict::Low);
    // negative control: plenty free
    assert_eq!(t.verdict(25.0), Verdict::Ok);
    assert_eq!(t.verdict(20.0), Verdict::Ok);
    // changeable
    let t = Thresholds {
        low_gb: 30.0,
        critical_gb: 5.0,
    };
    assert_eq!(t.verdict(25.0), Verdict::Low);
    assert_eq!(t.verdict(6.0), Verdict::Low);
    assert_eq!(
        worst([Verdict::Ok, Verdict::Critical, Verdict::Low]),
        Verdict::Critical
    );
    assert_eq!(worst([]), Verdict::Unknown);
    // a missing key keeps its default
    let t: Thresholds = toml::from_str("low_gb = 50").unwrap();
    assert_eq!(t.low_gb, 50.0);
    assert_eq!(t.critical_gb, 10.0);
}

fn mkdirs(p: &Path, bytes: usize) {
    std::fs::create_dir_all(p).unwrap();
    std::fs::write(p.join("f"), vec![7u8; bytes]).unwrap();
}

fn git(dir: &Path, args: &[&str]) {
    let ok = std::process::Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .env("GIT_AUTHOR_NAME", "t")
        .env("GIT_AUTHOR_EMAIL", "t@t")
        .env("GIT_COMMITTER_NAME", "t")
        .env("GIT_COMMITTER_EMAIL", "t@t")
        .output()
        .unwrap()
        .status
        .success();
    assert!(ok, "git {args:?}");
}

// rivet: verifies REQ-PRESSURE-002
#[test]
fn scratchpads_map_to_their_session_and_checkouts_give_target_and_worktrees() {
    let tmp = tempfile::tempdir().unwrap();
    let tmp = std::fs::canonicalize(tmp.path()).unwrap();
    // a checkout with target/ and a worktree
    let repo = tmp.join("src/repo-a");
    std::fs::create_dir_all(&repo).unwrap();
    git(&repo, &["init", "-q"]);
    git(&repo, &["commit", "-q", "--allow-empty", "-m", "x"]);
    mkdirs(&repo.join("target/debug"), 4096);
    let wt = tmp.join("src/repo-a-wt");
    git(
        &repo,
        &["worktree", "add", "-q", wt.to_str().unwrap(), "-b", "w"],
    );
    let live = vec![
        Live {
            agent: "claude".into(),
            pid: 41,
            cwd: repo.clone(),
        },
        Live {
            agent: "claude".into(),
            pid: 42,
            cwd: wt.clone(),
        },
    ];
    // Claude Code's per-session directories
    let root = tmp.join("claude-501");
    mkdirs(&root.join(slug(&repo)).join(SID).join("scratchpad"), 8192);
    // a session that ended in a directory nobody works in
    mkdirs(&root.join("-gone-dir").join(SID2).join("scratchpad"), 10);
    // not sessions
    mkdirs(&root.join("bash-edit-diff").join(SID2), 10);
    mkdirs(&root.join(slug(&repo)).join("notes"), 10);

    let c = candidates(&live, std::slice::from_ref(&root));
    let pads: Vec<_> = c.iter().filter(|x| x.kind == Kind::Scratchpad).collect();
    assert_eq!(pads.len(), 2, "{c:#?}");
    let mine = pads
        .iter()
        .find(|x| x.session_id.as_deref() == Some(SID))
        .unwrap();
    assert_eq!(mine.agents.len(), 1);
    assert_eq!(mine.agents[0].pid, 41, "the scratchpad maps to its session");
    assert_eq!(mine.repo.as_deref(), Some("repo-a"));
    let gone = pads
        .iter()
        .find(|x| x.session_id.as_deref() == Some(SID2))
        .unwrap();
    assert!(gone.agents.is_empty());

    let targets: Vec<_> = c.iter().filter(|x| x.kind == Kind::Target).collect();
    assert_eq!(targets.len(), 1, "{c:#?}");
    assert_eq!(targets[0].path, repo.join("target"));
    assert_eq!(
        targets[0].agents.iter().map(|a| a.pid).collect::<Vec<_>>(),
        vec![41],
        "the worktree's session is not counted for the main checkout"
    );
    let wts: Vec<_> = c.iter().filter(|x| x.kind == Kind::Worktree).collect();
    assert_eq!(wts.len(), 1, "{c:#?}");
    assert_eq!(wts[0].path, wt);
    assert_eq!(wts[0].agents[0].pid, 42);

    // sized, on the volume of the temp dir; elsewhere skipped
    let mounts = vec!["/".to_string(), tmp.to_string_lossy().into_owned()];
    let here = warte::probe::pressure::mount_of(&tmp, &mounts).unwrap();
    let s = measure(
        c.clone(),
        &[],
        &mounts,
        std::slice::from_ref(&here),
        Duration::from_secs(30),
        7,
    );
    assert_eq!(s.measured_at, 7);
    assert!(s.holders.iter().all(|h| h.mount == here && h.complete));
    let pad = s
        .holders
        .iter()
        .find(|h| h.session_id.as_deref() == Some(SID))
        .unwrap();
    assert!(pad.live);
    assert_eq!(pad.pid, Some(41));
    let gone = s
        .holders
        .iter()
        .find(|h| h.session_id.as_deref() == Some(SID2))
        .unwrap();
    assert!(!gone.live);
    assert_eq!(gone.pid, None);
    let none = measure(
        c,
        &[],
        &mounts,
        &["/elsewhere".into()],
        Duration::from_secs(30),
        7,
    );
    assert!(none.holders.is_empty(), "only holders on a wanted volume");

    // what leaves the machine: totals per kind per volume, no path or id
    let h = held(&s);
    let j = serde_json::to_string(&h).unwrap();
    for secret in [SID, "repo-a", "claude-501", "scratchpad\"", "\"41"] {
        assert!(!j.contains(secret), "{secret} in {j}");
    }
    assert_eq!(h.volumes.len(), 1);
    assert_eq!(h.volumes[0].mount, here);
}

// rivet: verifies REQ-PRESSURE-002
#[test]
fn sizing_follows_no_symlink_and_says_when_it_ran_out_of_time() {
    let tmp = tempfile::tempdir().unwrap();
    let big = tmp.path().join("big");
    mkdirs(&big, 1 << 20);
    let d = tmp.path().join("d");
    mkdirs(&d, 10);
    std::os::unix::fs::symlink(&big, d.join("link")).unwrap();
    let (b, complete) = size_bytes(&d, std::time::Instant::now() + Duration::from_secs(10));
    assert!(complete);
    assert!(b < 1 << 20, "the symlinked 1 MiB is not counted: {b}");
    let (bb, _) = size_bytes(&big, std::time::Instant::now() + Duration::from_secs(10));
    assert!(bb >= 1 << 20, "{bb}");
    assert!(is_session_id(SID));
    assert!(!is_session_id("bash-edit-diff"));
    assert!(!is_session_id("1fda52ce-6246-43d4-abfc-83ffee08f15g"));
    assert_eq!(
        slug(&PathBuf::from("/Volumes/Home/git/a.b")),
        "-Volumes-Home-git-a-b"
    );
}

fn report(
    host: &str,
    free: &[(&str, f64, f64)],
    held: Option<warte::probe::pressure::Held>,
) -> Report {
    Report {
        probe_version: "t".into(),
        host: host.into(),
        taken_at: warte::hub::now(),
        collected_at: None,
        os: Os {
            name: "L".into(),
            kernel: "6".into(),
            arch: "a".into(),
        },
        uptime_s: 1,
        cpu: Cpu {
            ncpu: 1,
            load: [0.0; 3],
        },
        memory: Memory {
            total_mb: 1,
            avail_mb: 1,
            swap_total_mb: 0,
            swap_used_mb: 0,
        },
        disks: free
            .iter()
            .map(|(m, size, free)| Disk {
                mount: m.to_string(),
                fs: "apfs".into(),
                size_gb: *size,
                used_gb: size - free,
                used_pct: 0.0,
                removable: false,
            })
            .collect(),
        tools: vec![],
        sessions: vec![],
        io: None,
        inventory: None,
        health: None,
        hardware: None,
        pressure: held,
        bench: None,
    }
}

async fn serve(reports: Vec<(Report, i64)>, t: Option<Thresholds>) -> (tempfile::TempDir, String) {
    let dir = tempfile::tempdir().unwrap();
    let hub_dir = dir.path().join("hub");
    std::fs::create_dir_all(&hub_dir).unwrap();
    let m = warte::probe::Machines::open(hub_dir.to_str().unwrap());
    for (r, at) in reports {
        m.record(r, "probe", at);
    }
    drop(m);
    let config = warte::config::Config {
        db_path: dir.path().join("state.db"),
        ca_cert_path: dir.path().join("ca.pem"),
        ca_key_path: dir.path().join("ca-key.pem"),
        hub: Some(warte::config::HubConfig {
            udp: "127.0.0.1:0".into(),
            allow: vec![Ipv4Addr::LOCALHOST.into()],
            data_dir: hub_dir.to_str().unwrap().into(),
            org: "pulseengine".into(),
            probe_self: false,
            costs_file: None,
            skill_usage_file: None,
            quic: None,
            quic_names: vec![],
            require_quic: false,
        }),
        pressure: t.unwrap_or_default(),
        ..Default::default()
    };
    let db = warte::db::Database::connect(&config.db_path).await.unwrap();
    let app = warte::server::build_router(warte::server::build_state(config, db).unwrap());
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", l.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    (dir, base)
}

async fn get(url: String) -> (u16, serde_json::Value) {
    let r = warte::tls::get(url).await.unwrap();
    (r.status().as_u16(), r.json().await.unwrap())
}

// rivet: verifies REQ-PRESSURE-001
#[tokio::test]
async fn api_pressure_answers_per_volume_with_totals_and_no_names() {
    let now = warte::hub::now();
    let held = warte::probe::pressure::Held {
        measured_at: now - 60,
        volumes: vec![warte::probe::pressure::HeldOn {
            mount: "/data".into(),
            scratchpad_gb: 3.5,
            target_gb: 0.0,
            worktree_gb: 1.0,
        }],
    };
    let (_d, base) = serve(
        vec![
            (
                report(
                    "tight",
                    &[("/data", 245.0, 8.0), ("/ext", 2000.0, 700.0)],
                    Some(held),
                ),
                now,
            ),
            (report("roomy", &[("/data", 245.0, 25.0)], None), now),
            (report("silent", &[("/data", 245.0, 2.0)], None), now - 3600),
        ],
        None,
    )
    .await;

    let (code, v) = get(format!("{base}/api/pressure?host=tight")).await;
    assert_eq!(code, 200, "{v}");
    assert_eq!(v["verdict"], "critical", "{v}");
    assert_eq!(v["recheck_s"], 60);
    assert!(v["reason"].as_str().unwrap().contains("/data"), "{v}");
    let vols = v["volumes"].as_array().unwrap();
    assert_eq!(vols.len(), 2);
    assert_eq!(vols[0]["mount"], "/data");
    assert_eq!(vols[0]["free_gb"], 8.0);
    assert_eq!(vols[0]["verdict"], "critical");
    assert_eq!(vols[0]["held_gb"]["scratchpad"], 3.5);
    assert_eq!(vols[0]["held_gb"]["worktree"], 1.0);
    assert_eq!(vols[1]["verdict"], "ok");
    assert!(vols[1]["held_gb"].is_null());

    // negative control: 25 GB free is ok
    let (_, v) = get(format!("{base}/api/pressure?host=roomy")).await;
    assert_eq!(v["verdict"], "ok", "{v}");
    // no fresh report: unknown, not ok
    let (_, v) = get(format!("{base}/api/pressure?host=silent")).await;
    assert_eq!(v["verdict"], "unknown", "{v}");
    assert_eq!(v["volumes"][0]["verdict"], "unknown");

    // without host: 400 and the hosts to choose from
    let (code, v) = get(format!("{base}/api/pressure")).await;
    assert_eq!(code, 400);
    assert_eq!(v["error"], "host is required");
    assert!(v["hosts"].as_array().unwrap().iter().any(|h| h == "tight"));
    let (code, _) = get(format!("{base}/api/pressure?host=nope")).await;
    assert_eq!(code, 404);

    // /api/machines publishes the same totals and nothing more
    let (_, m) = get(format!("{base}/api/machines")).await;
    let t = m["machines"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["host"] == "tight")
        .unwrap();
    assert_eq!(t["report"]["pressure"]["volumes"][0]["scratchpad_gb"], 3.5);
}

// rivet: verifies REQ-PRESSURE-001
#[tokio::test]
async fn the_thresholds_come_from_the_config() {
    let now = warte::hub::now();
    let (_d, base) = serve(
        vec![(report("roomy", &[("/data", 245.0, 25.0)], None), now)],
        Some(Thresholds {
            low_gb: 30.0,
            critical_gb: 10.0,
        }),
    )
    .await;
    let (_, v) = get(format!("{base}/api/pressure?host=roomy")).await;
    assert_eq!(v["verdict"], "low", "{v}");
    assert!(v["reason"].as_str().unwrap().contains("30"), "{v}");
}

/// A checkout with a remote it has pushed to, and a clean worktree of it.
fn pushed_repo_with_worktree(tmp: &Path) -> (PathBuf, PathBuf) {
    let remote = tmp.join("remote.git");
    std::fs::create_dir_all(&remote).unwrap();
    git(&remote, &["init", "-q", "--bare"]);
    let repo = tmp.join("src/repo-b");
    std::fs::create_dir_all(&repo).unwrap();
    git(&repo, &["init", "-q", "-b", "main"]);
    git(&repo, &["commit", "-q", "--allow-empty", "-m", "x"]);
    git(
        &repo,
        &["remote", "add", "origin", remote.to_str().unwrap()],
    );
    git(&repo, &["push", "-q", "origin", "main"]);
    let wt = tmp.join("src/repo-b-wt");
    git(
        &repo,
        &["worktree", "add", "-q", wt.to_str().unwrap(), "-b", "w"],
    );
    (repo, wt)
}

// rivet: verifies REQ-PRESSURE-003
#[test]
fn a_worktree_is_idle_only_when_nothing_runs_there_and_nothing_is_unsaved() {
    let tmp = tempfile::tempdir().unwrap();
    let tmp = std::fs::canonicalize(tmp.path()).unwrap();
    let (repo, wt) = pushed_repo_with_worktree(&tmp);
    let g = |p: &Path| git_check(p, Duration::from_secs(20));
    let none: Vec<PathBuf> = vec![];
    assert_eq!(judge(Kind::Worktree, &wt, &[], &none, g), (Use::Idle, None));

    // planted: the session works in the main checkout and runs something in
    // the worktree (the case live:false missed)
    let sub = wt.join("crates");
    std::fs::create_dir_all(&sub).unwrap();
    let (v, why) = judge(Kind::Worktree, &wt, &[], std::slice::from_ref(&sub), g);
    assert_eq!(v, Use::InUse);
    assert_eq!(why.as_deref(), Some("a process works there"));
    // the same with a real process, found through the process table
    let mut child = std::process::Command::new("sleep")
        .arg("30")
        .current_dir(&sub)
        .spawn()
        .unwrap();
    std::thread::sleep(Duration::from_millis(300));
    let cwds = process_cwds();
    assert_eq!(
        judge(Kind::Worktree, &wt, &[], &cwds, g).0,
        Use::InUse,
        "{cwds:?}"
    );
    child.kill().unwrap();
    child.wait().unwrap();
    // a sibling directory sharing the prefix is not inside
    let sibling = tmp.join("src/repo-b-wt2");
    std::fs::create_dir_all(&sibling).unwrap();
    assert_eq!(judge(Kind::Worktree, &wt, &[], &[sibling], g).0, Use::Idle);
    // a live session there
    let a = [Agent {
        agent: "claude".into(),
        pid: 9,
    }];
    assert_eq!(judge(Kind::Worktree, &wt, &a, &none, g).0, Use::InUse);

    // planted: an uncommitted file
    std::fs::write(wt.join("notes.txt"), "x").unwrap();
    let (v, why) = judge(Kind::Worktree, &wt, &[], &none, g);
    assert_eq!(v, Use::Dirty);
    assert_eq!(why.as_deref(), Some("1 uncommitted change(s)"));
    // planted: a commit no remote has
    git(&wt, &["add", "notes.txt"]);
    git(&wt, &["commit", "-q", "-m", "unpushed"]);
    let (v, why) = judge(Kind::Worktree, &wt, &[], &none, g);
    assert_eq!(v, Use::Dirty);
    assert_eq!(why.as_deref(), Some("1 commit(s) on no remote"));

    // planted: git cannot tell (not a repository, too slow, a failing check)
    let plain = tmp.join("not-a-repo");
    std::fs::create_dir_all(&plain).unwrap();
    assert_eq!(judge(Kind::Worktree, &plain, &[], &none, g).0, Use::Unknown);
    let slow = |p: &Path| git_check(p, Duration::ZERO);
    let (v, why) = judge(Kind::Worktree, &repo, &[], &none, slow);
    assert_eq!(v, Use::Unknown);
    assert!(why.unwrap().contains("took too long"));
    let failing = |_: &Path| Err("git status failed".to_string());
    assert_eq!(
        judge(Kind::Worktree, &wt, &[], &none, failing).0,
        Use::Unknown
    );

    // target/ and scratchpads have no unsaved work: idle unless used
    let t = repo.join("target");
    std::fs::create_dir_all(&t).unwrap();
    assert_eq!(judge(Kind::Target, &t, &[], &none, failing).0, Use::Idle);
    assert_eq!(
        judge(Kind::Target, &t, &[], &[t.join("debug")], failing).0,
        Use::InUse
    );

    // what an older probe stored has no verdict: unknown, never idle
    let old = r#"{"kind":"worktree","mount":"/","gb":1.0,"path":"/w","agents":[],"live":false,"complete":true}"#;
    let h: warte::probe::pressure::Holder = serde_json::from_str(old).unwrap();
    assert_eq!(h.verdict, Use::Unknown);
}

// rivet: verifies REQ-PRESSURE-003
#[test]
fn a_spent_limit_is_too_long_however_fast_git_answers() {
    // git on a clean repository answers in milliseconds; a zero limit must
    // still say "too long" every time, not when the scheduler happens to be
    // slow (PR #255's CI run saw Idle)
    let tmp = tempfile::tempdir().unwrap();
    let tmp = std::fs::canonicalize(tmp.path()).unwrap();
    let (repo, _) = pushed_repo_with_worktree(&tmp);
    for _ in 0..50 {
        let why = git_check(&repo, Duration::ZERO).unwrap_err();
        assert!(why.contains("took too long"), "{why}");
    }
    // negative control: the same repository within a real limit is clean
    assert_eq!(git_check(&repo, Duration::from_secs(20)), Ok(None));
}

// rivet: verifies REQ-PRESSURE-003
#[test]
fn measure_marks_a_worktree_in_use_by_a_process_though_no_session_is_live_there() {
    let tmp = tempfile::tempdir().unwrap();
    let tmp = std::fs::canonicalize(tmp.path()).unwrap();
    let (repo, wt) = pushed_repo_with_worktree(&tmp);
    // the session's cwd is the main checkout only
    let live = vec![Live {
        agent: "claude".into(),
        pid: 41,
        cwd: repo.clone(),
    }];
    let c = candidates(&live, &[]);
    let w = c
        .iter()
        .find(|x| x.kind == Kind::Worktree)
        .expect("worktree listed");
    assert!(w.agents.is_empty());
    let mounts = vec!["/".to_string(), tmp.to_string_lossy().into_owned()];
    let here = warte::probe::pressure::mount_of(&tmp, &mounts).unwrap();
    let s = measure(
        c,
        &[wt.join("src")],
        &mounts,
        std::slice::from_ref(&here),
        Duration::from_secs(30),
        7,
    );
    let h = s.holders.iter().find(|h| h.kind == Kind::Worktree).unwrap();
    assert!(!h.live, "no session is live there");
    assert_eq!(h.verdict, Use::InUse, "but a process is, so it is not idle");
    let text = serde_json::to_string(&h).unwrap();
    assert!(text.contains("\"verdict\":\"in-use\""), "{text}");
}

// rivet: verifies REQ-PROBE-021
#[test]
fn slow_git_checks_share_the_budget_and_an_unchecked_worktree_is_never_idle() {
    use warte::probe::pressure::{measure_with, Candidate, NOT_CHECKED};
    let tmp = tempfile::tempdir().unwrap();
    let tmp = std::fs::canonicalize(tmp.path()).unwrap();
    let cands: Vec<Candidate> = (0..8)
        .map(|i| {
            let p = tmp.join(format!("wt{i}"));
            std::fs::create_dir_all(&p).unwrap();
            Candidate {
                kind: Kind::Worktree,
                path: p,
                session_id: None,
                repo: None,
                agents: vec![],
            }
        })
        .collect();
    let mounts = vec!["/".to_string(), tmp.to_string_lossy().into_owned()];
    let here = warte::probe::pressure::mount_of(&tmp, &mounts).unwrap();
    let limits = std::sync::Mutex::new(Vec::new());
    // a git that takes a full second per worktree and sees no work
    let slow = |_: &Path, limit: Duration| {
        limits.lock().unwrap().push(limit);
        std::thread::sleep(Duration::from_secs(1).min(limit));
        Ok(None)
    };
    let start = std::time::Instant::now();
    let s = measure_with(
        cands,
        &[],
        &mounts,
        std::slice::from_ref(&here),
        Duration::from_millis(2500),
        7,
        slow,
    );
    let took = start.elapsed();
    // 8 x 1 s would be 8 s; the budget ends the run near 2.5 s
    assert!(took < Duration::from_millis(4000), "took {took:?}");
    assert_eq!(s.holders.len(), 8, "every worktree is listed");
    let unchecked: Vec<_> = s
        .holders
        .iter()
        .filter(|h| h.why.as_deref() == Some(NOT_CHECKED))
        .collect();
    assert!(unchecked.len() >= 4, "{:?}", s.holders);
    assert!(unchecked.iter().all(|h| h.verdict == Use::Unknown));
    let idle = s.holders.iter().filter(|h| h.verdict == Use::Idle).count();
    assert_eq!(idle + unchecked.len(), 8);
    // no check was given more than the per-worktree limit or the time left
    let limits = limits.lock().unwrap();
    assert!(
        limits.iter().all(|l| *l <= Duration::from_millis(2500)),
        "{limits:?}"
    );
}

// rivet: verifies REQ-PROBE-021
#[test]
fn a_git_check_past_its_limit_ends_git_and_what_git_started() {
    use std::os::unix::fs::PermissionsExt;
    let tmp = tempfile::tempdir().unwrap();
    let tmp = std::fs::canonicalize(tmp.path()).unwrap();
    let repo = tmp.join("repo");
    let git = |args: &[&str]| {
        let ok = std::process::Command::new("git")
            .arg("-C")
            .arg(&repo)
            .args(args)
            .output()
            .unwrap()
            .status
            .success();
        assert!(ok, "git {args:?}");
    };
    std::fs::create_dir_all(&repo).unwrap();
    git(&["init", "-q"]);
    git(&[
        "-c",
        "user.name=t",
        "-c",
        "user.email=t@example.com",
        "commit",
        "-q",
        "--allow-empty",
        "-m",
        "0",
    ]);
    // a hook git runs during `status` that records its pid and outlives
    // any reasonable limit
    let pidfile = tmp.join("hook.pid");
    let hook = tmp.join("slow-fsmonitor");
    std::fs::write(
        &hook,
        format!(
            "#!/bin/sh\necho $$ > '{}'\nexec sleep 30\n",
            pidfile.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
    git(&["config", "core.fsmonitor", hook.to_str().unwrap()]);

    let start = std::time::Instant::now();
    let r = git_check(&repo, Duration::from_secs(2));
    let took = start.elapsed();
    assert!(
        r.as_ref().is_err_and(|e| e.contains("took too long")),
        "{r:?}"
    );
    assert!(took < Duration::from_secs(5), "took {took:?}");
    // the hook ran, and nothing it started is left running
    let pid = std::fs::read_to_string(&pidfile).expect("the hook ran");
    let pid = pid.trim();
    let alive = || {
        std::process::Command::new("kill")
            .args(["-0", pid])
            .stderr(std::process::Stdio::null())
            .status()
            .unwrap()
            .success()
    };
    let gone_by = std::time::Instant::now() + Duration::from_secs(3);
    while alive() && std::time::Instant::now() < gone_by {
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(!alive(), "the hook {pid} outlived the check");
}
