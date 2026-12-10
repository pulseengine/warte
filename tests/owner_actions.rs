//! Owner actions (REQ-OWNERACT-001..003, warte#254): the intake rules, the
//! red marks, folding the stored rows, the GitHub answers and the client's
//! environment fallback. The server path is in tests/auth.rs.

use serde_json::{json, Value};
use std::collections::BTreeMap;
use warte::cli::AgentConn;
use warte::owneractions::{
    by_machine, duplicate_of, fold, ghe_host, mark_done, red_marks, resolve, Action, DoneWhen,
    OwnerAction, ResolvedBy,
};

fn good() -> OwnerAction {
    OwnerAction {
        schema_version: 1,
        action: Action::Merge,
        repo: "example-org/tool".into(),
        machine: "build-host".into(),
        command: "gh pr merge 12 --squash".into(),
        url: Some("https://github.com/example-org/tool/pull/12".into()),
        why: "every check passed".into(),
        done_when: "pr-merged:example-org/tool#12".into(),
        posted_by: None,
        unblocks: None,
        reversible: None,
        waits_on: vec![],
    }
}

fn refused(a: OwnerAction, field: &str) {
    let e = a.check(Some("tenant.ghe.com")).unwrap_err();
    assert!(e.starts_with(field), "{field}: {e}");
}

// rivet: verifies REQ-OWNERACT-001
#[test]
fn a_good_action_passes_and_every_intake_rule_refuses() {
    assert_eq!(
        good().check(None).unwrap(),
        DoneWhen::PrMerged {
            repo: "example-org/tool".into(),
            number: 12
        }
    );
    // planted: command
    refused(
        OwnerAction {
            command: "git push\nrm -rf /".into(),
            ..good()
        },
        "command",
    );
    refused(
        OwnerAction {
            command: "x".repeat(501),
            ..good()
        },
        "command",
    );
    assert!(OwnerAction {
        command: "é".repeat(500),
        ..good()
    }
    .check(None)
    .is_ok());
    refused(
        OwnerAction {
            command: "echo \u{1b}[2J".into(),
            ..good()
        },
        "command",
    );
    refused(
        OwnerAction {
            command: "  ".into(),
            ..good()
        },
        "command",
    );
    // planted: why
    refused(
        OwnerAction {
            why: "a\rb".into(),
            ..good()
        },
        "why",
    );
    // planted: url
    for u in [
        "http://github.com/example-org/tool",
        "https://github.com.evil.example/x",
        "https://evil.example/https://github.com/",
        "https://user@evil.example/",
        "javascript:alert(1)",
        "//evil.example/x",
        "/\\evil.example",
        "https://github.com/a b",
    ] {
        refused(
            OwnerAction {
                url: Some(u.into()),
                ..good()
            },
            "url",
        );
    }
    for u in [
        "https://GitHub.com/example-org/tool/actions/runs/7",
        "https://tenant.ghe.com/org/repo/pull/3",
        "/warte/#reviews",
    ] {
        let a = OwnerAction {
            url: Some(u.into()),
            ..good()
        };
        assert!(a.check(Some("tenant.ghe.com")).is_ok(), "{u}");
    }
    // the GHE host is accepted only when warte is configured with it
    let a = OwnerAction {
        url: Some("https://tenant.ghe.com/org/repo".into()),
        ..good()
    };
    assert!(a.check(None).is_err());
    assert!(OwnerAction {
        url: None,
        ..good()
    }
    .check(None)
    .is_ok());
    // planted: machine
    for m in ["", "build host", "build.host", "host/1", &"m".repeat(41)] {
        refused(
            OwnerAction {
                machine: m.into(),
                ..good()
            },
            "machine",
        );
    }
    assert!(OwnerAction {
        machine: "m".repeat(40),
        ..good()
    }
    .check(None)
    .is_ok());
    // planted: repo, schema version, posted_by
    for r in [
        "tool",
        "example-org/",
        "/tool",
        "a/b/c",
        "example-org/..",
        "a b/c",
    ] {
        refused(
            OwnerAction {
                repo: r.into(),
                ..good()
            },
            "repo",
        );
    }
    refused(
        OwnerAction {
            schema_version: 3,
            ..good()
        },
        "schema_version",
    );
    refused(
        OwnerAction {
            posted_by: Some("a\nb".into()),
            ..good()
        },
        "posted_by",
    );
    // planted: an unknown field and an unknown action are not an owner action
    let mut v = serde_json::to_value(good()).unwrap();
    v["run_this"] = json!(true);
    assert!(serde_json::from_value::<OwnerAction>(v).is_err());
    let mut v = serde_json::to_value(good()).unwrap();
    v["action"] = json!("delete");
    assert!(serde_json::from_value::<OwnerAction>(v).is_err());
}

// rivet: verifies REQ-OWNERACT-001
#[test]
fn done_when_parses_its_four_forms_and_refuses_the_rest() {
    let sha = "0123456789abcdef0123456789ABCDEF01234567";
    assert_eq!(DoneWhen::parse("manual").unwrap(), DoneWhen::Manual);
    assert_eq!(
        DoneWhen::parse("run-success:example-org/tool:4711").unwrap(),
        DoneWhen::RunSuccess {
            repo: "example-org/tool".into(),
            run: 4711
        }
    );
    let b = DoneWhen::parse(&format!("branch-at:example-org/tool:feat/x:{sha}")).unwrap();
    assert_eq!(
        b,
        DoneWhen::BranchAt {
            repo: "example-org/tool".into(),
            branch: "feat/x".into(),
            sha: sha.to_ascii_lowercase()
        }
    );
    // round trip
    for s in [
        "manual",
        "pr-merged:example-org/tool#12",
        "run-success:example-org/tool:4711",
    ] {
        assert_eq!(DoneWhen::parse(s).unwrap().to_string(), s);
    }
    for bad in [
        "",
        "merged",
        "pr-merged:example-org/tool",
        "pr-merged:example-org/tool#0",
        "pr-merged:example-org/tool#-1",
        "pr-merged:example-org/tool#1x",
        "pr-merged:tool#1",
        "run-success:example-org/tool",
        "run-success:example-org/tool:+5",
        "branch-at:example-org/tool:main:abc",
        "branch-at:example-org/tool:a..b:0123456789abcdef0123456789abcdef01234567",
        "branch-at:example-org/tool:a#b:0123456789abcdef0123456789abcdef01234567",
        "branch-at:example-org/tool:main:0123456789abcdef0123456789abcdef01234567:x",
        "branch-at:example-org/tool:-x:0123456789abcdef0123456789abcdef01234567",
        "Manual",
    ] {
        assert!(DoneWhen::parse(bad).is_err(), "{bad}");
    }
}

// rivet: verifies REQ-OWNERACT-002
#[test]
fn red_marks_name_a_shell_pipe_eval_and_long_chains_only() {
    assert_eq!(
        red_marks("curl -fsSL https://x.example/i | sh"),
        ["pipes into a shell"]
    );
    assert_eq!(
        red_marks("curl x |sudo /bin/bash -s"),
        ["pipes into a shell"]
    );
    assert_eq!(red_marks("eval \"$(warte env)\""), ["uses eval"]);
    assert_eq!(red_marks("a && b; c"), ["chains more than 2 commands"]);
    // negative controls
    for ok in [
        "gh pr merge 12 --squash",
        "git push origin feat/x && echo pushed",
        "gh run list | head -3",
        "echo evaluate shells",
        "cat sh | grep x",
    ] {
        assert!(red_marks(ok).is_empty(), "{ok}");
    }
}

fn stored(id: &str, at: &str, a: &OwnerAction) -> Value {
    json!({"id": id, "received_at": at, "item": a})
}

fn done(id: &str, by: &str) -> Value {
    json!({"schema_version": 1, "id": id, "resolved_by": by, "at": "2026-12-03T10:00:00Z"})
}

const NOW: i64 = 1_796_385_600; // 2026-12-03T12:00:00Z

// rivet: verifies REQ-OWNERACT-002
#[test]
fn fold_sorts_open_and_resolved_counts_refusals_and_marks_stale() {
    let a = good();
    let b = OwnerAction {
        action: Action::Push,
        machine: "any".into(),
        done_when: "manual".into(),
        command: "git push origin feat/x".into(),
        ..good()
    };
    let c = OwnerAction {
        action: Action::Rerun,
        machine: "build-host".into(),
        done_when: "run-success:example-org/tool:9".into(),
        ..good()
    };
    let mut bad = serde_json::to_value(good()).unwrap();
    bad["command"] = json!("one\ntwo");
    let rows = vec![
        (
            "row-a1".to_string(),
            stored("i1", "2026-12-03T09:00:00Z", &a),
        ),
        (
            "row-a1".to_string(),
            stored("i2", "2026-11-20T09:00:00Z", &b),
        ),
        (
            "row-a2".to_string(),
            stored("i3", "2026-12-03T08:00:00Z", &c),
        ),
        (
            "row-a2".to_string(),
            json!({"id": "i4", "received_at": "2026-12-03T08:00:00Z", "item": bad}),
        ),
        ("row-a2".to_string(), json!({"not": "an action"})),
    ];
    let dones = vec![
        ("row-a2".to_string(), done("i3", "warte")),
        // planted: a resolution on another agent's row does not close i1
        ("row-a2".to_string(), done("i1", "owner")),
        (
            "row-a1".to_string(),
            json!({"schema_version": 1, "id": "i2"}),
        ),
    ];
    let f = fold(&rows, &dones, None, NOW);
    let open: Vec<&str> = f.open.iter().map(|i| i.id.as_str()).collect();
    assert_eq!(open, ["i2", "i1"], "oldest first");
    assert_eq!(f.resolved.len(), 1);
    assert_eq!(
        f.resolved[0].resolved.as_ref().unwrap().resolved_by,
        ResolvedBy::Warte
    );
    assert!(f.open[0].stale && !f.open[1].stale);
    assert_eq!(f.refused.get("command"), Some(&1));
    assert_eq!(f.refused.get("not an owner action"), Some(&1));
    // grouped by machine, `any` last
    let g: Vec<String> = by_machine(&f.open).into_iter().map(|(m, _)| m).collect();
    assert_eq!(g, ["build-host", "any"]);
    // duplicates: the same (action, repo, done_when), or for manual the same command
    let dw = DoneWhen::parse(&a.done_when).unwrap();
    assert_eq!(
        duplicate_of(
            &f.open,
            &OwnerAction {
                why: "again".into(),
                ..a.clone()
            },
            &dw
        )
        .map(|i| i.id.as_str()),
        Some("i1")
    );
    let other = OwnerAction {
        done_when: "pr-merged:example-org/tool#13".into(),
        ..a.clone()
    };
    let dw13 = DoneWhen::parse(&other.done_when).unwrap();
    assert!(duplicate_of(&f.open, &other, &dw13).is_none());
    let b2 = OwnerAction {
        command: "git push origin feat/y".into(),
        ..b.clone()
    };
    assert!(duplicate_of(&f.open, &b2, &DoneWhen::Manual).is_none());
    assert!(duplicate_of(&f.open, &b, &DoneWhen::Manual).is_some());
    // the owner marks an open one done, on the posting agent's row
    let (row, d) = mark_done(&f.open, "i1", "2026-12-03T12:00:00Z").unwrap();
    assert_eq!((row.as_str(), d.resolved_by), ("row-a1", ResolvedBy::Owner));
    assert!(mark_done(&f.open, "i3", "t").is_err(), "already resolved");
    assert!(mark_done(&f.open, "nope", "t").is_err());
}

// rivet: verifies REQ-OWNERACT-002
#[test]
fn the_view_escapes_the_command_and_never_runs_or_links_it() {
    let a = OwnerAction {
        command: "echo '<script>x</script>' | sh".into(),
        why: "<b>why</b>".into(),
        posted_by: Some("someone-else".into()),
        ..good()
    };
    let rows = vec![(
        "row-a1".to_string(),
        stored("i1", "2026-12-03T09:00:00Z", &a),
    )];
    let f = fold(&rows, &[], None, NOW);
    let names = BTreeMap::from([("row-a1".to_string(), "a1".to_string())]);
    let html = warte::owneractions::view(&f, &names, "tok");
    assert!(!html.contains("<script>x"), "{html}");
    assert!(html.contains("&lt;script&gt;x"));
    assert!(html.contains("pipes into a shell") && html.contains("runs as you"));
    assert!(html.contains("from a1") && html.contains("“someone-else”"));
    assert!(!html.contains("href=\"echo"));
    let empty = warte::owneractions::view(&fold(&[], &[], None, NOW), &names, "tok");
    assert!(empty.contains("Nothing waits for you."));
}

// rivet: verifies REQ-OWNERACT-003
#[test]
fn githubs_answers_decide_whether_the_condition_holds() {
    let pr = DoneWhen::parse("pr-merged:example-org/tool#12").unwrap();
    assert_eq!(resolve::holds(&pr, &json!({"merged": true})), Some(true));
    assert_eq!(resolve::holds(&pr, &json!({"merged": false})), Some(false));
    assert_eq!(resolve::holds(&pr, &json!({})), None);
    assert_eq!(
        resolve::path(&pr).unwrap(),
        "/repos/example-org/tool/pulls/12"
    );
    let run = DoneWhen::parse("run-success:example-org/tool:9").unwrap();
    assert_eq!(
        resolve::holds(
            &run,
            &json!({"status": "completed", "conclusion": "success"})
        ),
        Some(true)
    );
    for (s, c) in [
        ("completed", "failure"),
        ("completed", "cancelled"),
        ("in_progress", "success"),
    ] {
        assert_eq!(
            resolve::holds(&run, &json!({"status": s, "conclusion": c})),
            Some(false),
            "{s} {c}"
        );
    }
    let sha = "0123456789abcdef0123456789abcdef01234567";
    let br = DoneWhen::parse(&format!("branch-at:example-org/tool:main:{sha}")).unwrap();
    assert_eq!(
        resolve::holds(&br, &json!({"commit": {"sha": sha.to_uppercase()}})),
        Some(true)
    );
    assert_eq!(
        resolve::holds(&br, &json!({"commit": {"sha": "f".repeat(40)}})),
        Some(false)
    );
    assert_eq!(resolve::holds(&DoneWhen::Manual, &json!({})), None);
    // only the routing account's repositories are read
    assert!(resolve::in_scope(&pr, "Example-Org"));
    assert!(!resolve::in_scope(&pr, "other-org"));
    assert!(!resolve::in_scope(&pr, ""));
    assert!(!resolve::in_scope(&DoneWhen::Manual, "example-org"));
}

#[test]
fn the_ghe_host_comes_from_the_api_url() {
    assert_eq!(ghe_host(Some("https://api.github.com")), None);
    assert_eq!(
        ghe_host(Some("https://api.tenant.ghe.com")).as_deref(),
        Some("tenant.ghe.com")
    );
    assert_eq!(
        ghe_host(Some("https://git.example/api/v3")).as_deref(),
        Some("git.example")
    );
    assert_eq!(ghe_host(Some("http://git.example/api/v3")), None);
    assert_eq!(ghe_host(None), None);
}

fn conn() -> AgentConn {
    AgentConn {
        url: None,
        ca_cert: None,
        token: None,
        token_file: None,
    }
}

// rivet: verifies REQ-OWNERACT-001
#[test]
fn the_client_falls_back_to_the_pulseengine_names_only_when_warte_s_are_unset() {
    let env = |k: &str| {
        match k {
            "PULSEENGINE_WARTE_URL" => Some("https://hub.example/warte"),
            "PULSEENGINE_WARTE_CACERT" => Some("/ca.pem"),
            "PULSEENGINE_WARTE_TOKEN" => Some("t-fallback"),
            "PULSEENGINE_WARTE_TOKEN_FILE" => Some("/token"),
            _ => None,
        }
        .map(String::from)
    };
    let mut c = conn();
    c.fill(env);
    assert_eq!(c.base().unwrap(), "https://hub.example/warte");
    assert_eq!(c.ca_cert.as_deref(), Some(std::path::Path::new("/ca.pem")));
    assert_eq!(c.token.as_deref(), Some("t-fallback"));
    assert!(c.token_file.is_none());
    // a flag or a WARTE_* name wins, and a token file from WARTE_* keeps out both tokens
    let mut c = AgentConn {
        url: Some("https://own.example".into()),
        token_file: Some("/own".into()),
        ..conn()
    };
    c.fill(env);
    assert_eq!(c.base().unwrap(), "https://own.example");
    assert!(c.token.is_none());
    assert_eq!(c.token_file.as_deref(), Some(std::path::Path::new("/own")));
    // only the token file set: it is used
    let mut c = conn();
    c.fill(|k| (k == "PULSEENGINE_WARTE_TOKEN_FILE").then(|| "/token".to_string()));
    assert_eq!(
        c.token_file.as_deref(),
        Some(std::path::Path::new("/token"))
    );
    // nothing set
    let mut c = conn();
    c.fill(|_| Some(String::new()));
    assert!(c.base().is_err() && c.token.is_none());
}

fn app() -> warte::ghtoken::GithubAppConfig {
    toml::from_str(
        "app_id = 4242\nkey_path = \"/nonexistent/app.pem\"\napi_base = \"https://api.github.com\"\n[[installation]]\naccount = \"example-org\"\ninstallation_id = 77\n",
    )
    .unwrap()
}

fn routing(account: &str) -> warte::routing::RoutingConfig {
    toml::from_str(&format!(
        "coordinator = \"example-coordinator\"\naccount = {account:?}\n"
    ))
    .unwrap()
}

// rivet: verifies REQ-OWNERACT-004
#[test]
fn the_resolver_reads_the_owner_actions_account_without_routing() {
    use warte::owneractions::{check_config, resolver_account, OwnerActionsConfig};
    let oa = |a: &str| OwnerActionsConfig {
        account: Some(a.into()),
        merge_repos: vec![],
        automerge_label: "automerge".into(),
    };
    // [owner_actions] alone resolves, without [routing]
    let c = warte::Config {
        github_app: Some(app()),
        owner_actions: Some(oa("example-org")),
        ..Default::default()
    };
    assert_eq!(resolver_account(&c).as_deref(), Some("example-org"));
    assert!(check_config(&c).is_ok());
    // it wins over [routing]; [routing] alone still resolves
    let c = warte::Config {
        routing: Some(routing("other-org")),
        ..c
    };
    assert_eq!(resolver_account(&c).as_deref(), Some("example-org"));
    let c = warte::Config {
        owner_actions: None,
        ..c
    };
    assert_eq!(resolver_account(&c).as_deref(), Some("other-org"));
    // planted: no [github_app], an empty account, neither section
    let c = warte::Config {
        github_app: None,
        owner_actions: Some(oa("example-org")),
        ..Default::default()
    };
    assert_eq!(resolver_account(&c), None);
    let e = check_config(&c).unwrap_err();
    assert!(e.contains("needs [github_app]"), "{e}");
    let c = warte::Config {
        github_app: Some(app()),
        owner_actions: Some(oa("  ")),
        ..Default::default()
    };
    assert!(check_config(&c)
        .unwrap_err()
        .starts_with("[owner_actions] account"));
    assert_eq!(resolver_account(&c), None);
    let c = warte::Config {
        github_app: Some(app()),
        ..Default::default()
    };
    assert_eq!(resolver_account(&c), None);
    assert!(check_config(&c).is_ok());
    // the section is strict
    assert!(
        toml::from_str::<OwnerActionsConfig>("account = \"a\"\ncoordinator = \"b\"\n").is_err()
    );
}

fn v2(a: OwnerAction, unblocks: &str) -> OwnerAction {
    OwnerAction {
        schema_version: 2,
        unblocks: Some(unblocks.into()),
        ..a
    }
}

// rivet: verifies REQ-OWNERACT-005
#[test]
fn v2_adds_unblocks_reversible_and_waits_on_and_v1_keeps_working() {
    assert!(good().check(None).is_ok(), "v1 still accepted");
    assert!(v2(good(), "the release can be tagged").check(None).is_ok());
    // planted: v2 fields on a v1 post, v2 without unblocks, too long, a
    // control character, too many or bad waits_on ids, an unknown version
    refused(
        OwnerAction {
            unblocks: Some("x".into()),
            ..good()
        },
        "schema_version",
    );
    refused(
        OwnerAction {
            schema_version: 2,
            ..good()
        },
        "unblocks",
    );
    refused(v2(good(), &"u".repeat(161)), "unblocks");
    assert!(v2(good(), &"u".repeat(160)).check(None).is_ok());
    refused(v2(good(), "two\nlines"), "unblocks");
    refused(
        OwnerAction {
            waits_on: (0..11).map(|i| format!("id-{i}")).collect(),
            ..v2(good(), "u")
        },
        "waits_on",
    );
    refused(
        OwnerAction {
            waits_on: vec!["../x".into()],
            ..v2(good(), "u")
        },
        "waits_on",
    );
    refused(
        OwnerAction {
            schema_version: 3,
            ..good()
        },
        "schema_version",
    );
    // reversible: the action's default, or as posted
    let of = |action| OwnerAction { action, ..good() }.is_reversible();
    assert!(of(Action::Rerun) && of(Action::Review) && of(Action::Push));
    assert!(!of(Action::Merge) && !of(Action::Setting) && !of(Action::Confirm));
    assert!(OwnerAction {
        reversible: Some(true),
        action: Action::Setting,
        ..v2(good(), "u")
    }
    .is_reversible());
}

fn pr(repo: &str, n: u64, why: &str, build: &str, labels: &[&str]) -> warte::reviews::Pr {
    warte::reviews::Pr {
        account: "example-user@github.com".into(),
        repo: repo.into(),
        number: n,
        title: format!("<i>change {n}</i>"),
        url: format!("https://github.com/{repo}/pull/{n}"),
        author: "example-user".into(),
        why: why.into(),
        created_at: "2026-12-03T08:00:00Z".into(),
        updated_at: "2026-12-03T10:00:00Z".into(),
        requested_at: None,
        additions: 1,
        deletions: 1,
        changed_files: 1,
        size: "S".into(),
        build: build.into(),
        failed_check: None,
        decision: String::new(),
        my_review: None,
        re_review: false,
        done: false,
        highlighted: false,
        labels: labels.iter().map(|l| l.to_string()).collect(),
    }
}

// rivet: verifies REQ-OWNERACT-005
#[test]
fn warte_ranks_every_chore_and_a_poster_cannot_raise_its_own() {
    use warte::owneractions::priority::{self, Ctx, MergeRule};
    let names = BTreeMap::from([("row-a1".to_string(), "a1".to_string())]);
    // a push nobody waits on: P4; a merge: P2; a push two items wait on: P3;
    // a rerun whose run warte sees red on the default branch: P1
    let push = OwnerAction {
        action: Action::Push,
        machine: "any".into(),
        command: "git push origin feat/x".into(),
        done_when: "manual".into(),
        url: None,
        ..good()
    };
    let blocker = OwnerAction {
        command: "git push origin feat/y".into(),
        ..push.clone()
    };
    let waiting = |c: &str| OwnerAction {
        command: c.into(),
        waits_on: vec!["i3".into()],
        ..v2(push.clone(), "u")
    };
    let rerun = OwnerAction {
        action: Action::Rerun,
        command: "gh run rerun 77".into(),
        done_when: "run-success:example-org/tool:77".into(),
        url: None,
        ..good()
    };
    // planted: an item that says it waits on itself, and one on a closed id
    let self_wait = OwnerAction {
        command: "git push origin feat/z".into(),
        waits_on: vec!["i7".into()],
        ..v2(push.clone(), "u")
    };
    let closed_wait = OwnerAction {
        command: "git push origin feat/w".into(),
        waits_on: vec!["gone".into()],
        ..v2(push.clone(), "u")
    };
    let rows: Vec<(String, Value)> = [
        ("i1", "2026-12-03T09:00:00Z", &push),
        ("i2", "2026-12-03T08:00:00Z", &good()),
        ("i3", "2026-12-03T10:00:00Z", &blocker),
        ("i4", "2026-12-03T10:01:00Z", &waiting("git push origin a")),
        ("i5", "2026-12-03T10:02:00Z", &waiting("git push origin b")),
        ("i6", "2026-12-03T11:00:00Z", &rerun),
        ("i7", "2026-12-03T07:00:00Z", &self_wait),
        ("i8", "2026-12-03T07:30:00Z", &closed_wait),
    ]
    .iter()
    .map(|(id, at, a)| ("row-a1".to_string(), stored(id, at, a)))
    .collect();
    let f = fold(&rows, &[], None, NOW);
    let ctx = Ctx {
        red_runs: [("tool".to_string(), 77u64)].into(),
        now: NOW,
    };
    let chores = warte::owneractions::chores(&f, &names, &ctx, vec![]);
    let got: Vec<(&str, u8)> = chores
        .iter()
        .map(|c| (c.id.as_deref().unwrap(), c.prio.rank))
        .collect();
    assert_eq!(
        got,
        vec![
            ("i6", 1),
            ("i2", 2),
            ("i3", 3),
            ("i7", 4),
            ("i8", 4),
            ("i1", 4),
            ("i4", 4),
            ("i5", 4)
        ]
    );
    assert_eq!(
        chores[0].prio.reason,
        "P1: red main: run 77 on example-org/tool"
    );
    assert_eq!(chores[1].prio.reason, "P2: cannot be undone (merge)");
    assert_eq!(chores[2].prio.reason, "P3: 2 items wait on this");
    assert!(chores[3].prio.reason.starts_with("P4: mechanical (push), "));
    // without the red run the rerun is mechanical
    let calm = warte::owneractions::chores(
        &f,
        &names,
        &Ctx {
            now: NOW,
            ..Default::default()
        },
        vec![],
    );
    assert_eq!(
        calm.iter()
            .find(|c| c.id.as_deref() == Some("i6"))
            .unwrap()
            .prio
            .rank,
        4
    );

    // collected pull requests: green without the label in a merge repo is a
    // P2 merge; with the label, red, or in another repo it is not; a review
    // request is P4
    let rule = MergeRule {
        repos: vec!["Example-Org/Config".into()],
        automerge_label: "automerge".into(),
    };
    let prs = vec![
        pr("example-org/config", 5, "repo", "green", &[]),
        pr("example-org/config", 6, "repo", "green", &["automerge"]),
        pr("example-org/config", 7, "repo", "red", &[]),
        pr("example-org/other", 8, "repo", "green", &[]),
        pr("example-org/tool", 12, "me", "running", &[]),
    ];
    let c = priority::pull_requests(&prs, &rule, NOW);
    let got: Vec<(&str, u8)> = c.iter().map(|c| (c.title.as_str(), c.prio.rank)).collect();
    assert_eq!(
        got,
        vec![
            ("merge example-org/config#5", 2),
            ("review example-org/tool#12", 4)
        ]
    );
    assert!(!c[0].reversible && c[1].reversible);
    // a posted merge of tool#12 and the collected review of it are one chore,
    // shown as the posted one with the better rank
    let merged = warte::owneractions::chores(&f, &names, &ctx, c);
    assert_eq!(
        merged
            .iter()
            .filter(|x| x.title.contains("tool#12") || x.id.as_deref() == Some("i2"))
            .count(),
        1
    );
    assert_eq!(merged.len(), 8 + 1, "the config#5 merge is added");
    // the view: ranks and reasons, unblocks or "not said", undo, escaping
    let html = warte::owneractions::ranked_view(
        "<h3>Decisions</h3>",
        &merged,
        &BTreeMap::new(),
        "tok",
        true,
    );
    let d = html.find("<h3>Decisions</h3>").unwrap();
    let ch = html.find("<h3>Chores</h3>").unwrap();
    assert!(d < ch, "decisions first");
    assert!(html.contains("P1: red main: run 77 on example-org/tool"));
    assert!(html.contains(r#"unblocks: <span class="mark">not said</span>"#));
    assert!(html.contains("can be undone: no") && html.contains("can be undone: yes"));
    assert!(html.contains("Chores: P1 1, P2 2, P3 1, P4 5."), "{html}");
    assert!(!html.contains("<i>change"), "titles escaped");
}

fn decisions_view(open: &[warte::decisions::Decision]) -> String {
    warte::decisions::view(&warte::decisions::Board {
        open,
        answered: &[],
        closed: &[],
        last_seen: &BTreeMap::new(),
        csrf: "tok",
        now_s: 0,
    })
}

// rivet: verifies REQ-OWNERACT-005
#[test]
fn a_decision_shows_its_case_against_or_a_red_mark() {
    use warte::decisions::case_against;
    let (a, w) =
        case_against("Cheaper now. Against: it blocks the night run. Wrong if: the run moves.");
    assert_eq!(a.as_deref(), Some("it blocks the night run."));
    assert_eq!(w.as_deref(), Some("the run moves."));
    assert_eq!(
        case_against("Against: only this."),
        (Some("only this.".into()), None)
    );
    // planted: lower case, inside a word, an empty clause
    assert_eq!(case_against("against: no").0, None);
    assert_eq!(case_against("ReAgainst: no").0, None);
    assert_eq!(case_against("x. Against:  Wrong if: y").0, None);
    let d = warte::decisions::Decision {
        agent_row: "row-a1".into(),
        notice: json!({"id": "n1", "revision": 1, "kind": "needs-decision", "title": "t",
                       "question": "<b>q</b>", "recommended": "a",
                       "recommended_why": "fast. Against: <script>x</script>",
                       "options": [{"id": "a", "label": "A"}]}),
        urgent: false,
    };
    let html = decisions_view(std::slice::from_ref(&d));
    assert!(html.contains("P2: needs your decision"));
    assert!(html.contains("<b>Against:</b> &lt;script&gt;"), "{html}");
    let none = warte::decisions::Decision {
        notice: json!({"id": "n2", "revision": 1, "title": "t", "question": "q",
                       "recommended_why": "it is faster", "options": []}),
        urgent: true,
        ..d
    };
    let html = decisions_view(&[none]);
    assert!(html.contains("no case against given"));
    assert!(html.contains("P1: an always-open kind"));
}

// rivet: verifies REQ-OWNERACT-005
#[test]
fn merge_repos_must_be_read_by_the_review_scan() {
    use warte::owneractions::{check_config, OwnerActionsConfig};
    let cfg: OwnerActionsConfig = toml::from_str("merge_repos = [\"example-org/config\"]").unwrap();
    assert_eq!(cfg.automerge_label, "automerge");
    assert!(cfg.account.is_none());
    let reviews = |repos: &[&str]| -> warte::reviews::ReviewsConfig {
        let list: Vec<String> = repos.iter().map(|r| format!("{r:?}")).collect();
        toml::from_str(&format!("highlight_repos = [{}]", list.join(", "))).unwrap()
    };
    let c = warte::Config {
        owner_actions: Some(cfg.clone()),
        reviews: Some(reviews(&["Example-Org/Config"])),
        ..Default::default()
    };
    assert!(check_config(&c).is_ok(), "no account needs no [github_app]");
    // planted: not read by the review scan, no [reviews], a bad repo, an
    // empty label, an unknown key
    let e = check_config(&warte::Config {
        reviews: Some(reviews(&["example-org/other"])),
        ..c.clone()
    })
    .unwrap_err();
    assert!(e.contains("highlight_repos"), "{e}");
    assert!(check_config(&warte::Config {
        reviews: None,
        ..c.clone()
    })
    .is_err());
    let bad = |toml: &str| {
        let o: OwnerActionsConfig = toml::from_str(toml).unwrap();
        o.check().unwrap_err()
    };
    assert!(bad("merge_repos = [\"no-slash\"]").contains("merge_repos"));
    assert!(bad("automerge_label = \" \"").contains("automerge_label"));
    assert!(toml::from_str::<OwnerActionsConfig>("surprise = 1").is_err());
}
