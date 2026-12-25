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
        after: vec![],
        expect_sha: None,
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
            schema_version: 4,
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
    assert!(empty.contains("No chore on this list."));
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
        owner: None,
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
            schema_version: 4,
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
// rivet: verifies REQ-OWNERACT-013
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
        ..Default::default()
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
        "",
        &BTreeMap::new(),
        "",
        "tok",
        true,
        "",
    );
    // the sublevel: one tab per section, in order, each section in its panel
    let tabs: Vec<usize> = ["decisions", "chores", "blocked", "closed"]
        .iter()
        .map(|k| {
            html.find(&format!(r#"class="oa-tab" data-tab="{k}""#))
                .unwrap_or_else(|| panic!("tab {k}"))
        })
        .collect();
    assert!(tabs.windows(2).all(|w| w[0] < w[1]), "tabs in order");
    for k in ["decisions", "chores", "blocked", "closed"] {
        assert!(html.contains(&format!(
            r#"<section class="oa-panel" data-tab="{k}" role="tabpanel">"#
        )));
    }
    assert!(html.contains("Nothing is blocked.") && !html.contains("Re-runs"));
    assert!(
        html.contains(r#"li.owner-action.p1:not(.done)"#),
        "a P1 chore marks its tab"
    );
    assert!(
        html.contains("var first = p1 ||"),
        "with nothing remembered, a tab holding a P1 item opens first"
    );
    assert!(html.contains(r#"localStorage.setItem("warte.myactions.tab", k)"#));
    let d = html.find("<h3>Decisions</h3>").unwrap();
    let ch = html.find("<h3>Chores</h3>").unwrap();
    assert!(d < ch, "decisions first");
    assert!(html.contains("P1: red main: run 77 on example-org/tool"));
    assert!(html.contains(r#"unblocks: <span class="mark">not said</span>"#));
    assert!(html.contains("can be undone: not said") && !html.contains("can be undone: yes"));
    assert!(
        html.contains("9 open: 1 urgent, 3 soon, 5 not urgent."),
        "{html}"
    );
    assert!(!html.contains("<i>change"), "titles escaped");
}

fn decisions_view(open: &[warte::decisions::Decision]) -> String {
    warte::decisions::view(&warte::decisions::Board {
        open,
        answered: &[],
        closed: &[],
        last_seen: &BTreeMap::new(),
        picked: &Default::default(),
        csrf: "tok",
        now_s: 0,
        overview: &Default::default(),
        attached: &Default::default(),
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
    assert!(
        html.contains("against the recommendation</b> &lt;script&gt;"),
        "{html}"
    );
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

// ---------- owner-action.v3 (REQ-OWNERACT-006..009) ----------

fn v3(a: OwnerAction) -> OwnerAction {
    OwnerAction {
        schema_version: 3,
        unblocks: Some("the release can go on".into()),
        ..a
    }
}

const SHA_A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const SHA_B: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const SHA_C: &str = "cccccccccccccccccccccccccccccccccccccccc";
const SHA_D: &str = "dddddddddddddddddddddddddddddddddddddddd";

// rivet: verifies REQ-OWNERACT-006
#[test]
fn conditions_v1_accept_each_new_kind_and_refuse_the_edges() {
    let p = |s: &str| DoneWhen::parse_cond("after", s, false);
    let upper = SHA_A.to_uppercase();
    assert_eq!(
        p(&format!("workflow-green:example-org/tool:ci.yml:{upper}")).unwrap(),
        DoneWhen::WorkflowGreen {
            repo: "example-org/tool".into(),
            workflow: "ci.yml".into(),
            at: SHA_A.into()
        }
    );
    assert_eq!(
        p("workflow-green:example-org/tool:release.yaml:feat/x").unwrap(),
        DoneWhen::WorkflowGreen {
            repo: "example-org/tool".into(),
            workflow: "release.yaml".into(),
            at: "feat/x".into()
        }
    );
    assert_eq!(
        p("tag:example-org/tool:v1.6.77").unwrap(),
        DoneWhen::Tag {
            repo: "example-org/tool".into(),
            tag: "v1.6.77".into()
        }
    );
    assert_eq!(
        p("rule:example-org/tool:main:merge_queue").unwrap(),
        DoneWhen::RuleMergeQueue {
            repo: "example-org/tool".into(),
            branch: "main".into()
        }
    );
    // a context name may hold spaces, slashes and colons
    assert_eq!(
        p("rule:example-org/tool:main:context=ci / build (ubuntu): x").unwrap(),
        DoneWhen::RuleContext {
            repo: "example-org/tool".into(),
            branch: "main".into(),
            context: "ci / build (ubuntu): x".into()
        }
    );
    let id = "0193a0b2-7c1d-7e2f-8a9b-0c1d2e3f4a5b";
    assert_eq!(
        p(&format!("item:{id}")).unwrap(),
        DoneWhen::Item { id: id.into() }
    );
    // the old forms are conditions too
    assert!(p("pr-merged:example-org/tool#12").is_ok());
    assert!(p("run-success:example-org/tool:9").is_ok());
    assert!(p(&format!("branch-at:example-org/tool:main:{SHA_A}")).is_ok());
    // each round-trips
    for s in [
        format!("workflow-green:example-org/tool:ci.yml:{SHA_A}"),
        "workflow-green:example-org/tool:ci.yml:main".into(),
        "tag:example-org/tool:v1.6.77".into(),
        "rule:example-org/tool:release/1.x:merge_queue".into(),
        "rule:example-org/tool:main:context=build".into(),
        format!("item:{id}"),
    ] {
        assert_eq!(p(&s).unwrap().to_string(), s);
    }
    let ctx101 = format!("rule:example-org/tool:main:context={}", "c".repeat(101));
    let ctx100 = format!("rule:example-org/tool:main:context={}", "c".repeat(100));
    assert!(p(&ctx100).is_ok());
    let item81 = format!("item:{}", "a".repeat(81));
    for bad in [
        // manual is for done_when only
        "manual",
        "workflow-green:example-org/tool:ci.yml",
        "workflow-green:example-org/tool:ci.txt:main",
        "workflow-green:example-org/tool:.yml:main",
        "workflow-green:example-org/tool:dir/ci.yml:main",
        "workflow-green:example-org/tool:ci.yml:a..b",
        "workflow-green:example-org/tool:ci.yml:main:x",
        "workflow-green:tool:ci.yml:main",
        "tag:example-org/tool:",
        "tag:example-org/tool:v1..2",
        "tag:example-org/tool:v1:2",
        "tag:example-org/tool:-v1",
        "tag:tool:v1",
        "rule:example-org/tool:main:merge-queue",
        "rule:example-org/tool:main",
        "rule:example-org/tool:main:context=",
        "rule:example-org/tool:main:context= x",
        "rule:example-org/tool:main:context=a\u{7}b",
        &ctx101,
        "rule:example-org/tool:a#b:merge_queue",
        "item:",
        "item:../x",
        &item81,
        "tags:example-org/tool:v1",
        "Item:abc",
    ] {
        let e = p(bad).unwrap_err();
        assert!(e.starts_with("after:"), "{bad}: {e}");
    }
    // done_when takes manual and the new kinds in v3 only
    assert_eq!(
        DoneWhen::parse_cond("done_when", "manual", true).unwrap(),
        DoneWhen::Manual
    );
    assert!(DoneWhen::parse("tag:example-org/tool:v1").is_err());
}

// rivet: verifies REQ-OWNERACT-006
#[test]
fn v3_adds_after_expect_sha_label_and_tag_go_and_v1_v2_stay_as_they_were() {
    let ok = v3(OwnerAction {
        after: (0..10)
            .map(|n| format!("tag:example-org/tool:v{n}"))
            .collect(),
        ..good()
    });
    assert!(ok.check(None).is_ok());
    assert_eq!(ok.after_conds().unwrap().len(), 10);
    refused(
        OwnerAction {
            after: (0..11)
                .map(|n| format!("tag:example-org/tool:v{n}"))
                .collect(),
            ..ok.clone()
        },
        "after",
    );
    refused(
        OwnerAction {
            after: vec!["manual".into()],
            ..ok.clone()
        },
        "after",
    );
    // v3 needs unblocks like v2
    refused(
        OwnerAction {
            unblocks: None,
            ..ok.clone()
        },
        "unblocks",
    );
    // the new done_when kinds in v3
    assert!(v3(OwnerAction {
        done_when: "rule:example-org/tool:main:merge_queue".into(),
        ..good()
    })
    .check(None)
    .is_ok());
    // planted: v3 fields on v1 and v2
    for a in [
        OwnerAction {
            after: vec!["tag:example-org/tool:v1".into()],
            ..good()
        },
        OwnerAction {
            action: Action::Label,
            ..v2(good(), "u")
        },
        OwnerAction {
            action: Action::TagGo,
            ..good()
        },
        OwnerAction {
            done_when: "tag:example-org/tool:v1".into(),
            ..v2(good(), "u")
        },
    ] {
        assert!(a.check(None).is_err(), "{a:?}");
    }
    // expect_sha: push only, 40 hex, with branch-at on the item's repo
    let push = v3(OwnerAction {
        action: Action::Push,
        command: "git push origin HEAD:main".into(),
        done_when: format!("branch-at:example-org/tool:main:{SHA_B}"),
        expect_sha: Some(SHA_A.into()),
        ..good()
    });
    assert!(push.check(None).is_ok());
    assert_eq!(
        push.push_branch(),
        Some(("example-org/tool".into(), "main".into(), SHA_A.into()))
    );
    refused(
        OwnerAction {
            action: Action::Merge,
            ..push.clone()
        },
        "expect_sha",
    );
    refused(
        OwnerAction {
            expect_sha: Some(SHA_A[..39].into()),
            ..push.clone()
        },
        "expect_sha",
    );
    refused(
        OwnerAction {
            done_when: "manual".into(),
            ..push.clone()
        },
        "expect_sha",
    );
    refused(
        OwnerAction {
            done_when: format!("branch-at:example-org/other:main:{SHA_B}"),
            ..push.clone()
        },
        "expect_sha",
    );
    refused(
        OwnerAction {
            expect_sha: Some(SHA_A.into()),
            ..v2(good(), "u")
        },
        "schema_version",
    );
    // label and tag-go: the wire names, and their undo defaults
    let mut v = serde_json::to_value(v3(good())).unwrap();
    v["action"] = json!("tag-go");
    let tg: OwnerAction = serde_json::from_value(v).unwrap();
    assert_eq!(tg.action, Action::TagGo);
    assert!(tg.check(None).is_ok() && !tg.is_reversible());
    assert!(OwnerAction {
        action: Action::Label,
        ..v3(good())
    }
    .is_reversible());
    assert_eq!(Action::parse("tag-go"), Some(Action::TagGo));
    // planted: an unknown field in v3, and version 4
    let mut v = serde_json::to_value(&ok).unwrap();
    v["run_after"] = json!(true);
    assert!(serde_json::from_value::<OwnerAction>(v).is_err());
    refused(
        OwnerAction {
            schema_version: 4,
            ..ok
        },
        "schema_version",
    );
    // v1 and v2 serialize as before: no v3 keys
    let keys = |a: &OwnerAction| -> Vec<String> {
        let mut k: Vec<String> = serde_json::to_value(a)
            .unwrap()
            .as_object()
            .unwrap()
            .keys()
            .cloned()
            .collect();
        k.sort();
        k
    };
    assert_eq!(
        keys(&good()),
        [
            "action",
            "command",
            "done_when",
            "machine",
            "repo",
            "schema_version",
            "url",
            "why"
        ]
    );
    assert!(!keys(&v2(good(), "u"))
        .iter()
        .any(|k| k == "after" || k == "expect_sha"));
    // the client keeps v1 and v2 posts at their version
    use warte::owneractions::client::version;
    assert_eq!(version(Action::Merge, false, false), 1);
    assert_eq!(version(Action::Merge, true, false), 2);
    assert_eq!(version(Action::Merge, true, true), 3);
    assert_eq!(version(Action::Label, false, false), 3);
}

// rivet: verifies REQ-OWNERACT-006
#[test]
fn github_answers_decide_the_new_conditions() {
    use resolve::Check;
    let c = |s: &str| Check::Cond(DoneWhen::parse_cond("after", s, false).unwrap());
    let wf = c("workflow-green:example-org/tool:ci.yml:feat/a&b");
    let (perm, path) = wf.request().unwrap();
    assert_eq!(perm, resolve::Perm::ActionsPulls);
    assert_eq!(
        path,
        "/repos/example-org/tool/actions/workflows/ci.yml/runs?branch=feat%2Fa%26b&per_page=1"
    );
    let wf_sha = c(&format!("workflow-green:example-org/tool:ci.yml:{SHA_A}"));
    assert!(wf_sha
        .request()
        .unwrap()
        .1
        .contains(&format!("head_sha={SHA_A}")));
    let run = |s: &str, c: &str| json!({"workflow_runs": [{"status": s, "conclusion": c}, {"status": "completed", "conclusion": "success"}]});
    assert_eq!(wf.answer(200, &run("completed", "success")), Some(true));
    // the latest run counts, not an older green one
    assert_eq!(wf.answer(200, &run("completed", "failure")), Some(false));
    assert_eq!(wf.answer(200, &run("in_progress", "")), Some(false));
    assert_eq!(wf.answer(200, &json!({"workflow_runs": []})), Some(false));
    assert_eq!(wf.answer(500, &run("completed", "success")), None);
    let tag = c("tag:example-org/tool:v1.6.77");
    assert_eq!(
        tag.request().unwrap(),
        (
            resolve::Perm::Contents,
            "/repos/example-org/tool/git/ref/tags/v1.6.77".to_string()
        )
    );
    assert_eq!(
        tag.answer(200, &json!({"ref": "refs/tags/v1.6.77"})),
        Some(true)
    );
    // a missing tag is an answer; a refusal is not
    assert_eq!(tag.answer(404, &json!({})), Some(false));
    assert_eq!(tag.answer(403, &json!({})), None);
    let rules = json!([
        {"type": "merge_queue", "parameters": {}},
        {"type": "required_status_checks", "parameters": {"required_status_checks": [{"context": "build"}]}}
    ]);
    let mq = c("rule:example-org/tool:main:merge_queue");
    assert_eq!(
        mq.request().unwrap(),
        (
            resolve::Perm::Metadata,
            "/repos/example-org/tool/rules/branches/main?per_page=100".to_string()
        )
    );
    assert_eq!(mq.answer(200, &rules), Some(true));
    assert_eq!(mq.answer(200, &json!([])), Some(false));
    assert_eq!(mq.answer(404, &json!({})), None);
    let ctx = c("rule:example-org/tool:main:context=build");
    assert_eq!(ctx.answer(200, &rules), Some(true));
    assert_eq!(
        c("rule:example-org/tool:main:context=lint").answer(200, &rules),
        Some(false)
    );
    let contains = Check::Contains {
        repo: "example-org/tool".into(),
        branch: "main".into(),
        sha: SHA_A.into(),
    };
    assert_eq!(
        contains.request().unwrap().1,
        format!("/repos/example-org/tool/compare/{SHA_A}...main")
    );
    for (s, want) in [
        ("identical", Some(true)),
        ("ahead", Some(true)),
        ("behind", Some(false)),
        ("diverged", Some(false)),
        ("other", None),
    ] {
        assert_eq!(contains.answer(200, &json!({"status": s})), want, "{s}");
    }
    assert_eq!(contains.answer(404, &json!({})), None);
    // item conditions read nothing on GitHub
    assert!(c("item:abc").request().is_none());
}

/// A GitHub that answers from a table and counts the reads.
#[derive(Default)]
struct FakeGh {
    answers: BTreeMap<String, (u16, Value)>,
    calls: Vec<String>,
}

#[async_trait::async_trait]
impl resolve::GithubRead for FakeGh {
    async fn get(&mut self, _perm: resolve::Perm, path: &str) -> Option<(u16, Value)> {
        self.calls.push(path.to_string());
        self.answers.get(path).cloned()
    }
}

async fn pass_with(
    gh: &mut FakeGh,
    budget: &resolve::Budget,
    cached: BTreeMap<String, Option<bool>>,
    open: &[warte::owneractions::Item],
    resolved: &[warte::owneractions::Item],
) -> (resolve::Outcome, Vec<(String, Option<bool>)>) {
    let mut p = resolve::Pass::new(gh, "example-org", NOW, budget.clone(), cached);
    let out = resolve::evaluate(&mut p, open, resolved, |_| true).await;
    (out, p.checked)
}

fn state(out: &resolve::Outcome, id: &str) -> (String, Option<String>) {
    out.states[id].clone()
}

const WF_PATH: &str =
    "/repos/example-org/tool/actions/workflows/ci.yml/runs?branch=main&per_page=1";

// rivet: verifies REQ-OWNERACT-007
#[tokio::test]
async fn an_item_is_blocked_until_its_after_conditions_hold_then_ready() {
    let wf = "workflow-green:example-org/tool:ci.yml:main";
    let a = v3(OwnerAction {
        done_when: "manual".into(),
        after: vec![wf.into(), "item:i0".into()],
        ..good()
    });
    let rows = vec![(
        "row-a1".to_string(),
        stored("i1", "2026-12-03T09:00:00Z", &a),
    )];
    let f = fold(&rows, &[], None, NOW);
    // before any pass: blocked on its first condition
    assert_eq!(f.open[0].state, "blocked");
    assert_eq!(f.open[0].waiting_on.as_deref(), Some(wf));
    let budget = resolve::Budget::new(120);
    let mut gh = FakeGh::default();
    gh.answers.insert(
        WF_PATH.into(),
        (
            200,
            json!({"workflow_runs": [{"status": "in_progress", "conclusion": null}]}),
        ),
    );
    let (out, _) = pass_with(&mut gh, &budget, BTreeMap::new(), &f.open, &[]).await;
    assert_eq!(state(&out, "i1"), ("blocked".into(), Some(wf.into())));
    // the workflow turns green: now it waits on the other item
    gh.answers.insert(
        WF_PATH.into(),
        (
            200,
            json!({"workflow_runs": [{"status": "completed", "conclusion": "success"}]}),
        ),
    );
    let (out, _) = pass_with(&mut gh, &budget, BTreeMap::new(), &f.open, &[]).await;
    assert_eq!(
        state(&out, "i1"),
        ("blocked".into(), Some("item:i0".into()))
    );
    // that item is resolved: ready
    let i0 = fold(
        &[(
            "row-a1".to_string(),
            stored("i0", "2026-12-03T08:00:00Z", &good()),
        )],
        &[("row-a1".to_string(), done("i0", "owner"))],
        None,
        NOW,
    )
    .resolved;
    let (out, _) = pass_with(&mut gh, &budget, BTreeMap::new(), &f.open, &i0).await;
    assert_eq!(state(&out, "i1"), ("ready".into(), None));
    // unknown (GitHub does not answer) is blocked, never ready
    gh.answers.clear();
    let (out, _) = pass_with(&mut gh, &budget, BTreeMap::new(), &f.open, &i0).await;
    assert_eq!(state(&out, "i1").0, "blocked");
    // a repository outside the account is not read, and stays blocked
    let other = v3(OwnerAction {
        done_when: "manual".into(),
        after: vec!["tag:other-org/tool:v1".into()],
        ..good()
    });
    let rows = vec![(
        "row-a1".to_string(),
        stored("i2", "2026-12-03T09:00:00Z", &other),
    )];
    let f = fold(&rows, &[], None, NOW);
    let mut gh = FakeGh::default();
    let (out, _) = pass_with(&mut gh, &budget, BTreeMap::new(), &f.open, &[]).await;
    assert!(gh.calls.is_empty());
    assert_eq!(state(&out, "i2").0, "blocked");
    // a v1 item has no conditions: ready
    let rows = vec![(
        "row-a1".to_string(),
        stored("i3", "2026-12-03T09:00:00Z", &good()),
    )];
    let f = fold(&rows, &[], None, NOW);
    assert_eq!(f.open[0].state, "ready");
}

fn push(expect: &str, new: &str, cmd: &str) -> OwnerAction {
    v3(OwnerAction {
        action: Action::Push,
        command: format!("git push origin {cmd}:main"),
        url: None,
        done_when: format!("branch-at:example-org/tool:main:{new}"),
        expect_sha: Some(expect.into()),
        ..good()
    })
}

fn compare_path(sha: &str) -> String {
    format!("/repos/example-org/tool/compare/{sha}...main")
}

// rivet: verifies REQ-OWNERACT-007
#[tokio::test]
async fn a_newer_push_for_the_same_branch_from_any_agent_makes_the_older_stale() {
    let rows = vec![
        (
            "row-a1".to_string(),
            stored("p1", "2026-12-03T09:00:00Z", &push(SHA_A, SHA_B, "one")),
        ),
        // another agent, later, another expect_sha
        (
            "row-a2".to_string(),
            stored("p2", "2026-12-03T10:00:00Z", &push(SHA_C, SHA_D, "two")),
        ),
        // the same expect_sha later does not supersede p2
        (
            "row-a2".to_string(),
            stored("p3", "2026-12-03T11:00:00Z", &push(SHA_C, SHA_B, "three")),
        ),
    ];
    let f = fold(&rows, &[], None, NOW);
    let mut gh = FakeGh::default();
    gh.answers
        .insert(compare_path(SHA_C), (200, json!({"status": "identical"})));
    let budget = resolve::Budget::new(120);
    let (out, _) = pass_with(&mut gh, &budget, BTreeMap::new(), &f.open, &[]).await;
    assert_eq!(
        state(&out, "p1"),
        ("stale".into(), Some("superseded by p2".into()))
    );
    assert_eq!(state(&out, "p2"), ("ready".into(), None));
    assert_eq!(state(&out, "p3"), ("ready".into(), None));
    // the branch check is read once for p2 and p3 together
    assert_eq!(
        gh.calls
            .iter()
            .filter(|c| **c == compare_path(SHA_C))
            .count(),
        1
    );
    // a newer push already done still supersedes an older open one
    let rows = vec![
        (
            "row-a1".to_string(),
            stored("q1", "2026-12-03T09:00:00Z", &push(SHA_A, SHA_B, "one")),
        ),
        (
            "row-a2".to_string(),
            stored("q2", "2026-12-03T10:00:00Z", &push(SHA_C, SHA_D, "two")),
        ),
    ];
    let f = fold(
        &rows,
        &[("row-a2".to_string(), done("q2", "warte"))],
        None,
        NOW,
    );
    let mut gh = FakeGh::default();
    let (out, _) = pass_with(&mut gh, &budget, BTreeMap::new(), &f.open, &f.resolved).await;
    assert_eq!(
        state(&out, "q1"),
        ("stale".into(), Some("superseded by q2".into()))
    );
}

// rivet: verifies REQ-OWNERACT-007
#[tokio::test]
async fn a_push_whose_branch_moved_elsewhere_is_stale() {
    let rows = vec![(
        "row-a1".to_string(),
        stored("p1", "2026-12-03T09:00:00Z", &push(SHA_A, SHA_B, "one")),
    )];
    let f = fold(&rows, &[], None, NOW);
    let budget = resolve::Budget::new(120);
    for (status, answer, want) in [
        (200, "identical", "ready"),
        (200, "ahead", "ready"),
        (200, "diverged", "stale"),
        (200, "behind", "stale"),
        // unknown is not stale
        (404, "", "ready"),
    ] {
        let mut gh = FakeGh::default();
        gh.answers
            .insert(compare_path(SHA_A), (status, json!({"status": answer})));
        let (out, _) = pass_with(&mut gh, &budget, BTreeMap::new(), &f.open, &[]).await;
        assert_eq!(state(&out, "p1").0, want, "{status} {answer}");
        if want == "stale" {
            assert!(state(&out, "p1")
                .1
                .unwrap()
                .contains("no longer at or after"));
        }
    }
}

// rivet: verifies REQ-OWNERACT-007
#[tokio::test]
async fn each_condition_is_read_once_per_pass_and_at_most_120_an_hour() {
    // three items share one condition: one read
    let shared = |cmd: &str| {
        v3(OwnerAction {
            command: cmd.into(),
            done_when: "manual".into(),
            after: vec!["workflow-green:example-org/tool:ci.yml:main".into()],
            ..good()
        })
    };
    let rows: Vec<(String, Value)> = ["x", "y", "z"]
        .iter()
        .enumerate()
        .map(|(n, c)| {
            (
                "row-a1".to_string(),
                stored(&format!("s{n}"), "2026-12-03T09:00:00Z", &shared(c)),
            )
        })
        .collect();
    let f = fold(&rows, &[], None, NOW);
    let mut gh = FakeGh::default();
    gh.answers.insert(
        WF_PATH.into(),
        (
            200,
            json!({"workflow_runs": [{"status": "completed", "conclusion": "success"}]}),
        ),
    );
    let budget = resolve::Budget::new(resolve::CHECKS_PER_HOUR);
    let (out, checked) = pass_with(&mut gh, &budget, BTreeMap::new(), &f.open, &[]).await;
    assert_eq!(gh.calls, [WF_PATH]);
    assert_eq!(checked.len(), 1);
    assert!(out.states.values().all(|(s, _)| s == "ready"));
    assert_eq!(resolve::CHECKS_PER_HOUR, 120);

    // the hourly cap: 2 reads allowed, 3 distinct conditions
    let tagged = |n: u32| {
        v3(OwnerAction {
            command: format!("gh release create v{n}"),
            done_when: "manual".into(),
            after: vec![format!("tag:example-org/tool:v{n}")],
            ..good()
        })
    };
    let rows: Vec<(String, Value)> = (1..=3)
        .map(|n| {
            (
                "row-a1".to_string(),
                stored(&format!("t{n}"), "2026-12-03T09:00:00Z", &tagged(n)),
            )
        })
        .collect();
    let f = fold(&rows, &[], None, NOW);
    let mut gh = FakeGh::default();
    for n in 1..=3 {
        gh.answers.insert(
            format!("/repos/example-org/tool/git/ref/tags/v{n}"),
            (200, json!({"ref": format!("refs/tags/v{n}")})),
        );
    }
    let budget = resolve::Budget::new(2);
    // past the cap with a stored answer: it stands
    let cached = BTreeMap::from([("tag:example-org/tool:v3".to_string(), Some(true))]);
    let (out, _) = pass_with(&mut gh, &budget, cached, &f.open, &[]).await;
    assert_eq!(gh.calls.len(), 2);
    assert!(out.states.values().all(|(s, _)| s == "ready"));
    // the hour is spent: no read, no stored answer for v3 is unknown
    let cached = BTreeMap::from([
        ("tag:example-org/tool:v1".to_string(), Some(true)),
        ("tag:example-org/tool:v2".to_string(), None),
    ]);
    let (out, checked) = pass_with(&mut gh, &budget, cached, &f.open, &[]).await;
    assert_eq!(gh.calls.len(), 2, "no read past the cap");
    assert!(checked.is_empty());
    assert_eq!(state(&out, "t1").0, "ready");
    assert_eq!(state(&out, "t2").0, "blocked");
    assert_eq!(state(&out, "t3").0, "blocked");
    assert_eq!(budget.used(NOW), 2);
    // an hour later reads are allowed again
    assert!(budget.take(NOW + 3601));
    // an item not read this time keeps the stored answer and reads nothing
    let mut gh = FakeGh::default();
    let mut p = resolve::Pass::new(
        &mut gh,
        "example-org",
        NOW,
        resolve::Budget::new(120),
        BTreeMap::from([("tag:example-org/tool:v1".to_string(), Some(true))]),
    );
    let out = resolve::evaluate(&mut p, &f.open, &[], |_| false).await;
    assert_eq!(p.reads, 0);
    assert_eq!(state(&out, "t1").0, "ready");
    assert_eq!(state(&out, "t2").0, "blocked");
}

// rivet: verifies REQ-OWNERACT-007
#[test]
fn my_actions_shows_ready_items_folds_the_blocked_and_hides_the_stale() {
    let ready = OwnerAction {
        command: "gh pr merge 12 --squash".into(),
        ..good()
    };
    let blocked = v3(OwnerAction {
        command: "gh release create v9 BLOCKED-CMD".into(),
        why: "<i>tag</i> the release".into(),
        done_when: "manual".into(),
        after: vec!["tag:example-org/tool:v9".into()],
        ..good()
    });
    let stale = push(SHA_A, SHA_B, "STALE-CMD");
    let rows = vec![
        (
            "row-a1".to_string(),
            stored("r1", "2026-12-03T09:00:00Z", &ready),
        ),
        (
            "row-a1".to_string(),
            stored("b1", "2026-12-03T09:10:00Z", &blocked),
        ),
        (
            "row-a2".to_string(),
            stored("s1", "2026-12-03T09:20:00Z", &stale),
        ),
    ];
    let mut f = fold(&rows, &[], None, NOW);
    let states = BTreeMap::from([
        (
            "b1".to_string(),
            (
                "blocked".to_string(),
                Some("tag:example-org/tool:v9".to_string()),
            ),
        ),
        (
            "s1".to_string(),
            ("stale".to_string(), Some("superseded by s2".to_string())),
        ),
    ]);
    warte::owneractions::apply_states(&mut f, &states);
    let names = BTreeMap::from([
        ("row-a1".to_string(), "a1".to_string()),
        ("row-a2".to_string(), "a2".to_string()),
    ]);
    let html = warte::owneractions::view(&f, &names, "tok");
    assert!(html.contains("gh pr merge 12 --squash"), "{html}");
    assert!(html.contains("<summary>1 blocked</summary>"), "{html}");
    assert!(
        html.contains(r#"<span class="age">posted "#),
        "an age, not a raw timestamp: {html}"
    );
    assert!(
        html.contains("sending…") && html.contains("✓ Done"),
        "the Done click shows what happens"
    );
    assert!(html.contains("waits on <code>tag:example-org/tool:v9</code>"));
    assert!(html.contains("&lt;i&gt;tag&lt;/i&gt;"), "escaped");
    // no command and no button for a blocked item, nothing of a stale one
    assert!(!html.contains("BLOCKED-CMD"), "{html}");
    assert!(!html.contains("STALE-CMD") && !html.contains("superseded"));
    assert_eq!(html.matches("data-done>Done").count(), 1);
    assert!(
        html.contains("1 open: 1 soon."),
        "only the ready item is counted"
    );
    // the poster still has the stale item, with its state
    let s = f.open.iter().find(|i| i.id == "s1").unwrap();
    let v = serde_json::to_value(s).unwrap();
    assert_eq!(v["state"], "stale");
    assert_eq!(v["waiting_on"], "superseded by s2");
    // a push prepared against another head is not a duplicate
    let other_head = push(SHA_C, SHA_B, "STALE-CMD");
    let dw = DoneWhen::parse(&other_head.done_when).unwrap();
    assert_ne!(stale.dedup_key(&dw), other_head.dedup_key(&dw));
    // a stale item is no longer the one a new action merges into
    let dw = DoneWhen::parse(&stale.done_when).unwrap();
    assert!(duplicate_of(&f.open, &stale, &dw).is_none());
    // the list text says it
    let text = warte::owneractions::client::text(&[v]);
    assert!(text.contains("[open, stale: superseded by s2]"), "{text}");
    // nothing blocked: no fold
    let f = fold(&rows[..1], &[], None, NOW);
    let v = warte::owneractions::view(&f, &names, "tok");
    assert!(!v.contains("owner-actions-blocked") && v.contains("Nothing is blocked."));
}

// rivet: verifies REQ-OWNERACT-007
#[test]
fn v3_may_hold_100_open_items_and_v1_v2_twenty() {
    use warte::owneractions::open_cap;
    assert_eq!(open_cap(1), 20);
    assert_eq!(open_cap(2), 20);
    assert_eq!(open_cap(3), 100);
}

fn tzif(times: &[i64], idx: &[u8], types: &[(i32, u8)], footer: &str) -> Vec<u8> {
    let block = |wide: bool| {
        let mut b = b"TZif2".to_vec();
        b.extend([0u8; 15]);
        for n in [0, 0, 0, times.len(), types.len(), 4] {
            b.extend((n as u32).to_be_bytes());
        }
        for t in times {
            if wide {
                b.extend(t.to_be_bytes());
            } else {
                b.extend((*t as i32).to_be_bytes());
            }
        }
        b.extend(idx);
        for (off, dst) in types {
            b.extend(off.to_be_bytes());
            b.extend([*dst, 0]);
        }
        b.extend(b"CET\0");
        b
    };
    let mut b = block(false);
    b.extend(block(true));
    b.extend(format!("\n{footer}\n").bytes());
    b
}

// rivet: verifies REQ-OWNERACT-008
#[test]
fn decision_windows_follow_the_schedule_its_days_its_zone_and_off_periods() {
    use warte::attention::window::{posix_offset, tzif_offset, window_start_with};
    let t = |s: &str| chrono::DateTime::parse_from_rfc3339(s).unwrap().timestamp();
    let doc = json!({
        "windows": [{"from": "09:00", "to": "11:00"}, {"from": "22:00", "to": "02:00", "days": ["fri"]}],
        "off": [{"from": "2026-12-24T00:00:00Z", "to": "2026-12-27T00:00:00Z"}]
    });
    let utc = |_| Some(0);
    // 2026-12-03 is a Thursday
    assert_eq!(
        window_start_with(&doc, t("2026-12-03T09:30:00Z"), utc),
        Some(t("2026-12-03T09:00:00Z"))
    );
    assert_eq!(
        window_start_with(&doc, t("2026-12-03T11:00:00Z"), utc),
        None
    );
    // across midnight, on the day it starts only
    assert_eq!(
        window_start_with(&doc, t("2026-12-05T01:00:00Z"), utc),
        Some(t("2026-12-04T22:00:00Z"))
    );
    assert_eq!(
        window_start_with(&doc, t("2026-12-03T23:00:00Z"), utc),
        None
    );
    // a zone one hour east of UTC: 09:30 there is 08:30 UTC
    assert_eq!(
        window_start_with(&doc, t("2026-12-03T08:30:00Z"), |_| Some(3600)),
        Some(t("2026-12-03T08:00:00Z"))
    );
    // an off period, an unreadable zone, no windows
    assert_eq!(
        window_start_with(&doc, t("2026-12-24T09:30:00Z"), utc),
        None
    );
    assert_eq!(
        window_start_with(&doc, t("2026-12-03T09:30:00Z"), |_| None),
        None
    );
    assert_eq!(
        window_start_with(&json!({}), t("2026-12-03T09:30:00Z"), utc),
        None
    );
    // the POSIX rule of a zone file's footer
    let r = "CET-1CEST,M3.5.0,M10.5.0/3";
    assert_eq!(posix_offset(r, t("2026-01-15T12:00:00Z")), Some(3600));
    assert_eq!(posix_offset(r, t("2026-07-15T12:00:00Z")), Some(7200));
    assert_eq!(posix_offset(r, t("2026-03-29T00:59:59Z")), Some(3600));
    assert_eq!(posix_offset(r, t("2026-03-29T01:00:00Z")), Some(7200));
    assert_eq!(posix_offset(r, t("2026-10-25T00:59:59Z")), Some(7200));
    assert_eq!(posix_offset(r, t("2026-10-25T01:00:00Z")), Some(3600));
    assert_eq!(posix_offset("UTC0", t("2026-07-15T12:00:00Z")), Some(0));
    assert_eq!(posix_offset("<+0530>-5:30", 0), Some(19_800));
    // a zone file: transitions, then the footer
    let one = t("2026-03-29T01:00:00Z");
    let b = tzif(&[one], &[1], &[(3600, 0), (7200, 1)], "");
    assert_eq!(tzif_offset(&b, one - 1), Some(3600));
    assert_eq!(tzif_offset(&b, one), Some(7200));
    let b = tzif(&[], &[], &[(3600, 0)], r);
    assert_eq!(tzif_offset(&b, t("2026-07-01T00:00:00Z")), Some(7200));
    assert_eq!(tzif_offset(&b, t("2026-12-01T00:00:00Z")), Some(3600));
    assert_eq!(tzif_offset(b"not a zone", 0), None);
}

// rivet: verifies REQ-OWNERACT-008
#[test]
fn the_notice_is_one_per_window_never_twice_none_outside_and_numbers_only() {
    use std::collections::BTreeSet;
    use warte::owneractions::notice::{decide, kinds, text};
    let mut sent: BTreeSet<i64> = BTreeSet::new();
    // in a window with newly ready items: once
    assert_eq!(
        decide(Some(100), |w| sent.contains(&w), 3, false, 150),
        Some(100)
    );
    sent.insert(100);
    // never twice for that window, even for an urgent one
    assert_eq!(decide(Some(100), |w| sent.contains(&w), 5, true, 200), None);
    // nothing new: nothing
    assert_eq!(decide(Some(400), |w| sent.contains(&w), 0, true, 450), None);
    // outside a window: nothing, unless an always-open kind became ready
    assert_eq!(decide(None, |w| sent.contains(&w), 3, false, 300), None);
    assert_eq!(decide(None, |w| sent.contains(&w), 3, true, 300), Some(300));
    // the next window sends again
    assert_eq!(
        decide(Some(500), |w| sent.contains(&w), 1, false, 510),
        Some(500)
    );
    // numbers only
    assert_eq!(text(3), "3 owner actions ready");
    assert_eq!(text(1), "1 owner action ready");
    assert!(text(42)
        .split(' ')
        .all(|w| w.parse::<u32>().is_ok() || ["owner", "actions", "ready"].contains(&w)));
    // a rerun of a red default-branch run is of the kind red-main
    let a = OwnerAction {
        action: Action::Rerun,
        done_when: "run-success:example-org/tool:9".into(),
        ..good()
    };
    let rows = vec![(
        "row-a1".to_string(),
        stored("k1", "2026-12-03T09:00:00Z", &a),
    )];
    let f = fold(&rows, &[], None, NOW);
    let red = BTreeSet::from([("tool".to_string(), 9u64)]);
    assert_eq!(kinds(&f.open[0], &red), ["rerun", "red-main"]);
    assert_eq!(kinds(&f.open[0], &BTreeSet::new()), ["rerun"]);
}

// rivet: verifies REQ-OWNERACT-007
// rivet: verifies REQ-OWNERACT-010
#[tokio::test]
async fn one_agent_cannot_spend_the_hours_reads_for_all() {
    // agent a1 waits on 4 tags, agent a2 on 1; each agent may read 2 an hour
    let tag = |n: u32| {
        v3(OwnerAction {
            done_when: "manual".into(),
            after: vec![format!("tag:example-org/tool:v{n}")],
            ..good()
        })
    };
    let mut rows: Vec<(String, Value)> = (1..=4)
        .map(|n| {
            (
                "row-a1".to_string(),
                stored(
                    &format!("a{n}"),
                    &format!("2026-12-03T09:0{n}:00Z"),
                    &tag(n),
                ),
            )
        })
        .collect();
    rows.push((
        "row-a2".to_string(),
        stored("b1", "2026-12-03T09:09:00Z", &tag(9)),
    ));
    // a2 also waits on v4, which a1 was refused: a2 still reads it
    rows.push((
        "row-a2".to_string(),
        stored("b2", "2026-12-03T09:10:00Z", &tag(4)),
    ));
    let f = fold(&rows, &[], None, NOW);
    let mut gh = FakeGh::default();
    for n in [1, 2, 3, 4, 9] {
        gh.answers.insert(
            format!("/repos/example-org/tool/git/ref/tags/v{n}"),
            (200, json!({"ref": format!("refs/tags/v{n}")})),
        );
    }
    let global = resolve::Budget::new(120);
    let agents = resolve::AgentBudgets::new(2);
    let mut p = resolve::Pass::new(&mut gh, "example-org", NOW, global.clone(), BTreeMap::new())
        .with_agents(agents.clone());
    let out = resolve::evaluate(&mut p, &f.open, &[], |_| true).await;
    assert_eq!(p.reads, 4, "2 for a1, 2 for a2");
    assert_eq!(
        state(&out, "b1").0,
        "ready",
        "a2's read is not starved by a1"
    );
    assert_eq!(
        state(&out, "b2").0,
        "ready",
        "a refusal for a1's share is not kept for a2's item"
    );
    let ready_a1 = ["a1", "a2", "a3", "a4"]
        .iter()
        .filter(|id| state(&out, id).0 == "ready")
        .count();
    // a1 read v1 and v2; v3 was refused, so a3 waits, blocked; v4 was refused
    // for a1 too, but a2 read it later in the pass and the states are decided
    // from the newest answers, so a4 is ready on a2's read
    assert_eq!(ready_a1, 3, "a3 waits; a4 is ready on a2's read of v4");
    assert_eq!(state(&out, "a3").0, "blocked");
    assert_eq!(state(&out, "a4").0, "ready");
    assert_eq!(global.used(NOW), 4);
    // the default pass without per-agent shares is unchanged
    assert_eq!(resolve::AGENT_CHECKS_PER_HOUR * 3, resolve::CHECKS_PER_HOUR);
}

// rivet: verifies REQ-OWNERACT-012
#[test]
fn my_actions_fit_the_window_and_commands_wrap() {
    let css = include_str!("../templates/dashboard.css");
    // a grid track of `1fr` (or none) grows to its widest child: one long
    // command made the page 1920 px wide in a 900 px window
    assert!(
        css.contains(
            "#owner-actions ul.owner-actions, .decision { grid-template-columns: minmax(0, 1fr); }"
        ),
        "the card lists and decision cards shrink to the window"
    );
    assert!(css.contains(".decision, #owner-actions li { overflow-wrap: anywhere; }"));
    assert!(
        css.contains(
            "#owner-actions pre.command { white-space: pre-wrap; overflow-wrap: anywhere; }"
        ),
        "commands wrap instead of scrolling sideways"
    );
}

// rivet: verifies REQ-OWNERACT-014
#[test]
fn red_scheduled_runs_fold_into_one_p3_line_and_a_red_main_stays_p1() {
    use warte::briefing::RedRun;
    use warte::owneractions::priority::{red_main, red_scheduled};
    let at = NOW - 9 * 86_400;
    let run = |repo: &str, wf: &str, kind: &str, run: u64| RedRun {
        repo: repo.into(),
        workflow: wf.into(),
        kind: kind.into(),
        run,
        at,
    };
    let a = run("kiln", "Testsuite", "schedule", 1);
    let b = run("sigil", "Supply Chain", "schedule", 2);
    let c = run("sigil", "Nightly", "schedule", 3);
    let s = red_scheduled(&[&a, &b, &c], NOW).expect("one line");
    assert_eq!(s.prio.rank, 3);
    assert_eq!(s.title, "scheduled runs red on 2 repos");
    assert!(
        s.prio
            .reason
            .starts_with("P3: 3 scheduled runs red, oldest"),
        "{}",
        s.prio.reason
    );
    assert!(s.why.contains("Testsuite on kiln") && s.why.contains("Nightly on sigil"));
    let u = s.unblocks.as_deref().unwrap();
    assert!(u.starts_with("nothing waits on these"), "{u}");
    assert!(red_scheduled(&[], NOW).is_none());
    // a red run on the default branch still gates merges
    let m = red_main("example-org", &run("tool", "CI", "main", 4), NOW);
    assert_eq!(m.prio.rank, 1);
    assert!(m
        .unblocks
        .unwrap()
        .contains("every merge on tool lands on red"));
}

// rivet: verifies REQ-OWNERACT-016
#[test]
fn recently_closed_lists_seven_days_and_only_the_owners_done_reopens() {
    use warte::owneractions::{closed_view, recently_closed, reopenable};
    let at = |d: i64| {
        chrono::DateTime::from_timestamp(NOW - d * 86_400, 0)
            .unwrap()
            .to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
    };
    let done_at = |id: &str, by: &str, days: i64| json!({"schema_version": 1, "id": id, "resolved_by": by, "at": at(days)});
    let b = OwnerAction {
        action: Action::Push,
        machine: "any".into(),
        done_when: "manual".into(),
        command: "git push origin feat/x".into(),
        ..good()
    };
    let rows = vec![
        ("row-a1".to_string(), stored("i1", &at(9), &good())),
        ("row-a1".to_string(), stored("i2", &at(9), &b)),
        ("row-a1".to_string(), stored("i3", &at(9), &good())),
    ];
    let dones = vec![
        ("row-a1".to_string(), done_at("i1", "owner", 1)),
        ("row-a1".to_string(), done_at("i2", "warte", 2)),
        ("row-a1".to_string(), done_at("i3", "owner", 8)),
    ];
    let f = fold(&rows, &dones, None, NOW);
    let ids: Vec<&str> = recently_closed(&f, NOW)
        .iter()
        .map(|i| i.id.as_str())
        .collect();
    assert_eq!(ids, ["i1", "i2"], "newest first, 7 days");
    assert_eq!(reopenable(&f, "i1", NOW).unwrap().id, "i1");
    assert!(reopenable(&f, "i2", NOW)
        .unwrap_err()
        .contains("its condition closed it"));
    assert!(reopenable(&f, "i3", NOW).unwrap_err().contains("7 days"));
    assert!(reopenable(&f, "", NOW).is_err());
    // once a copy is open again, a second reopen is refused
    let mut rows2 = rows.clone();
    rows2.push(("row-a1".to_string(), stored("i4", &at(0), &good())));
    let f2 = fold(&rows2, &dones, None, NOW);
    assert!(reopenable(&f2, "i1", NOW)
        .unwrap_err()
        .contains("open again already"));
    let names = BTreeMap::from([("row-a1".to_string(), "a1".to_string())]);
    let v = closed_view(&f, &names, NOW, true);
    assert_eq!(v.matches("data-reopen").count(), 1, "{v}");
    assert!(v.contains("you marked it done") && v.contains("its condition held"));
    assert!(!closed_view(&f, &names, NOW, false).contains("data-reopen"));
    let empty = fold(&[], &[], None, NOW);
    assert!(closed_view(&empty, &names, NOW, true).contains("Nothing closed in the last 7 days."));
}

// rivet: verifies REQ-OWNERACT-015
#[test]
fn decisions_are_answered_in_my_actions_only_and_the_menu_has_no_second_page() {
    let menu = include_str!("../templates/dashboard.html");
    assert!(menu.contains("api/dashboard/owner-actions-partial"));
    assert!(
        !menu.contains("api/dashboard/decisions-partial"),
        "one place for decisions"
    );
    assert_eq!(
        warte::owneractions::TABS.map(|t| t.0),
        ["decisions", "chores", "blocked", "closed"],
        "no Re-runs tab: re-runs live under Health"
    );
}

// rivet: verifies REQ-OWNERACT-016
// rivet: verifies REQ-OWNERACT-017
// rivet: verifies REQ-OWNERACT-027
#[test]
fn the_tab_counter_writes_only_changes_and_done_waits_ten_seconds_for_undo() {
    let html = warte::owneractions::ranked_view("", &[], "", &BTreeMap::new(), "", "tok", true, "");
    // each count write is guarded; an unguarded one re-fed the observer and
    // froze the page on the first change (checked by hand in Chrome: frozen
    // before, a Done, its countdown and Undo after)
    assert!(
        html.contains(r#"if (el.textContent !== txt) el.textContent = txt;"#),
        "{html}"
    );
    assert!(html.contains("if (mark.hidden !== hide) mark.hidden = hide;"));
    assert!(!html.contains(r#"t.querySelector(".n").textContent ="#));
    assert!(html.contains("new MutationObserver(count)"));
    // Done is sent at once and held by warte (REQ-OWNERACT-027); Undo takes
    // it back there, and the page passes it on when its countdown ends
    assert!(html.contains("outcome: outcome, hold: true"));
    assert!(html.contains(r#"undo.textContent = "Undo""#) && html.contains(r#"post("undo""#));
    assert!(
        html.contains(r#"post("done", {id: li.dataset.id, held: true, seq: seq}"#)
            && html.contains(r#""Not done.""#)
    );
    assert!(html.contains("if (li.dataset.held) countdown("));
    assert!(html.contains("api/owner-actions/reopen"));
}

// rivet: verifies REQ-OWNERACT-018
#[test]
fn each_step_links_to_the_github_page_that_does_it_and_push_needs_the_computer() {
    let gh = "";
    let item = |action: Action, done_when: &str, after: &[&str]| {
        v3(OwnerAction {
            action,
            url: None,
            done_when: done_when.into(),
            after: after.iter().map(|s| s.to_string()).collect(),
            ..good()
        })
    };
    let pr = "pr-merged:example-org/tool#12";
    let cases = [
        (
            item(Action::Merge, pr, &[]),
            "https://github.com/example-org/tool/pull/12",
        ),
        (
            item(Action::Label, pr, &[]),
            "https://github.com/example-org/tool/pull/12",
        ),
        (
            item(Action::Review, pr, &[]),
            "https://github.com/example-org/tool/pull/12/files",
        ),
        (
            item(Action::Rerun, "run-success:example-org/tool:4242", &[]),
            "https://github.com/example-org/tool/actions/runs/4242",
        ),
        (
            item(
                Action::TagGo,
                "tag:example-org/tool:v1.2.3",
                &[&format!("workflow-green:example-org/tool:ci.yml:{SHA_A}")],
            ),
            &format!("https://github.com/example-org/tool/releases/new?tag=v1.2.3&target={SHA_A}"),
        ),
        (
            item(
                Action::Setting,
                "rule:example-org/tool:main:merge_queue",
                &[],
            ),
            "https://github.com/example-org/tool/settings/rules",
        ),
        // the PR named only in `after`
        (
            item(Action::Merge, "manual", &[pr]),
            "https://github.com/example-org/tool/pull/12",
        ),
    ];
    for (a, want) in &cases {
        assert!(a.check(None).is_ok(), "{a:?}");
        assert_eq!(a.web_link(gh).as_deref(), Some(*want), "{:?}", a.action);
        assert!(!a.needs_computer(gh), "{:?}", a.action);
    }
    // a tag-go without a sha in its conditions still prefills the tag
    let t = item(Action::TagGo, "tag:example-org/tool:v1.2.3", &[]);
    assert_eq!(
        t.web_link(gh).as_deref(),
        Some("https://github.com/example-org/tool/releases/new?tag=v1.2.3")
    );
    // a tag name with a character a query needs encoded
    let t = item(Action::TagGo, "tag:example-org/tool:rel+1", &[]);
    assert!(t.web_link(gh).unwrap().ends_with("?tag=rel%2B1"));
    // the GHE host replaces github.com
    let m = item(Action::Merge, pr, &[]);
    assert_eq!(
        m.web_link("tenant.ghe.com").as_deref(),
        Some("https://tenant.ghe.com/example-org/tool/pull/12")
    );
    // the poster's url wins
    let u = OwnerAction {
        url: Some("https://github.com/example-org/tool/pull/99".into()),
        ..item(Action::Merge, pr, &[])
    };
    assert_eq!(
        u.web_link(gh).as_deref(),
        Some("https://github.com/example-org/tool/pull/99")
    );
    // push has no web equivalent, even with a url; confirm and a merge
    // naming no PR have no page
    let push = v3(OwnerAction {
        action: Action::Push,
        url: None,
        command: "git push origin HEAD:main".into(),
        done_when: format!("branch-at:example-org/tool:main:{SHA_B}"),
        ..good()
    });
    assert_eq!(push.web_link(gh), None);
    assert!(push.needs_computer(gh));
    assert!(OwnerAction {
        url: Some("https://github.com/example-org/tool".into()),
        ..push.clone()
    }
    .needs_computer(gh));
    assert!(item(Action::Confirm, "manual", &[]).needs_computer(gh));
    assert!(item(Action::Merge, "manual", &[]).needs_computer(gh));

    // the card: the link opens in a new tab, push carries the mark, and the
    // filter is offered once something needs the computer
    let rows = vec![
        (
            "row-a1".to_string(),
            stored("i1", "2026-12-03T09:00:00Z", &cases[0].0),
        ),
        (
            "row-a1".to_string(),
            stored("i2", "2026-12-03T09:01:00Z", &push),
        ),
    ];
    let names = BTreeMap::from([("row-a1".to_string(), "a1".to_string())]);
    let html = warte::owneractions::view(&fold(&rows, &[], None, NOW), &names, "tok");
    assert!(
        html.contains(r#"<a href="https://github.com/example-org/tool/pull/12" rel="noopener noreferrer" target="_blank">open on GitHub ↗</a>"#),
        "{html}"
    );
    assert_eq!(html.matches("computer needed</span>").count(), 1, "{html}");
    assert_eq!(html.matches(r#" computer" data-id="#).count(), 1, "{html}");
    assert!(html.contains(r#"type="checkbox" data-phone-only"#));
    let phone_only = vec![rows[0].clone()];
    let html = warte::owneractions::view(&fold(&phone_only, &[], None, NOW), &names, "tok");
    assert!(
        !html.contains(r#"type="checkbox" data-phone-only"#),
        "no filter when nothing needs the computer"
    );
}

// rivet: verifies REQ-OWNERACT-019
#[tokio::test]
async fn the_poster_withdraws_its_own_item_and_what_waits_on_it_stays_blocked() {
    use std::collections::BTreeSet;
    use warte::owneractions::{closed_view, reopenable, withdraw, Withdrawal};
    let dep = v3(OwnerAction {
        done_when: "manual".into(),
        after: vec!["item:i0".into()],
        command: "gh pr merge 13 --squash".into(),
        ..good()
    });
    let rows = vec![
        (
            "row-a1".to_string(),
            stored("i0", "2026-12-03T08:00:00Z", &good()),
        ),
        (
            "row-a1".to_string(),
            stored("i1", "2026-12-03T09:00:00Z", &dep),
        ),
        (
            "row-b2".to_string(),
            stored(
                "i2",
                "2026-12-03T09:30:00Z",
                &OwnerAction {
                    command: "gh pr merge 14 --squash".into(),
                    done_when: "pr-merged:example-org/tool#14".into(),
                    ..good()
                },
            ),
        ),
    ];
    let f = fold(&rows, &[], None, NOW);
    let mine: BTreeSet<String> = ["row-a1".to_string()].into();
    let at = "2026-12-03T11:00:00Z";
    // a reason is required, one line, at most 200 characters
    for bad in ["", "two\nlines", &"x".repeat(201)] {
        assert_eq!(
            withdraw(&f, &mine, "i0", bad, at).unwrap_err().0,
            422,
            "{bad:?}"
        );
    }
    assert!(withdraw(&f, &mine, "i0", &"x".repeat(200), at).is_ok());
    // unknown is 404; another agent's item is 403, even with a good reason
    assert_eq!(
        withdraw(&f, &mine, "nope", "plan changed", at)
            .unwrap_err()
            .0,
        404
    );
    assert_eq!(
        withdraw(&f, &mine, "i2", "plan changed", at).unwrap_err().0,
        403
    );
    let Ok(Withdrawal::Store(row, d)) = withdraw(&f, &mine, "i0", "done another way <b>", at)
    else {
        panic!("an open item of its own is withdrawn");
    };
    assert_eq!(
        (row.as_str(), d.resolved_by),
        ("row-a1", ResolvedBy::Withdrawn)
    );
    assert_eq!(d.reason.as_deref(), Some("done another way <b>"));
    // stored and folded: resolved, never open again
    let dones = vec![(row.clone(), serde_json::to_value(&d).unwrap())];
    let f = fold(&rows, &dones, None, NOW);
    assert!(f.open.iter().all(|i| i.id != "i0"));
    assert_eq!(f.resolved[0].id, "i0");
    // idempotent: withdrawing it again changes nothing and says how it closed
    match withdraw(&f, &mine, "i0", "again", at) {
        Ok(Withdrawal::Already(i)) => {
            let r = i.resolved.as_ref().unwrap();
            assert_eq!(r.resolved_by, ResolvedBy::Withdrawn);
            assert_eq!(r.reason.as_deref(), Some("done another way <b>"));
        }
        other => panic!("{other:?}"),
    }
    // an item the owner closed is not withdrawn either
    let owner_done = vec![("row-a1".to_string(), done("i1", "owner"))];
    let f2 = fold(&rows, &owner_done, None, NOW);
    assert!(matches!(
        withdraw(&f2, &mine, "i1", "late", at),
        Ok(Withdrawal::Already(_))
    ));
    // what waits on it stays blocked, and says that its prerequisite was withdrawn
    let budget = resolve::Budget::new(120);
    let mut gh = FakeGh::default();
    let (out, _) = pass_with(&mut gh, &budget, BTreeMap::new(), &f.open, &f.resolved).await;
    let (st, why) = state(&out, "i1");
    assert_eq!(st, "blocked");
    assert_eq!(
        why.as_deref(),
        Some("item:i0, which its agent withdrew: done another way <b>")
    );
    // the owner's Done still makes it ready (control: only withdrawn differs)
    let f3 = fold(
        &rows,
        &[("row-a1".to_string(), done("i0", "owner"))],
        None,
        NOW,
    );
    let (out, _) = pass_with(&mut gh, &budget, BTreeMap::new(), &f3.open, &f3.resolved).await;
    assert_eq!(state(&out, "i1"), ("ready".into(), None));
    // Recently closed names it, escaped, and offers no Reopen
    let html = closed_view(&f, &BTreeMap::new(), NOW, true);
    assert!(
        html.contains("its agent withdrew it: done another way &lt;b&gt;"),
        "{html}"
    );
    // #276: when it closed is marked up for local display
    assert!(
        html.contains(r#"<time datetime=""#) && html.contains(r#"data-f="dt">"#),
        "{html}"
    );
    assert!(!html.contains("data-reopen"), "{html}");
    assert!(reopenable(&f, "i0", NOW).unwrap_err().contains("withdrew"));
}

// The two push commands that failed on 2026-12-12 (REQ-OWNERACT-023).
fn push_item(command: &str) -> OwnerAction {
    OwnerAction {
        schema_version: 3,
        unblocks: Some("the lane lands".into()),
        action: Action::Push,
        command: command.into(),
        url: None,
        done_when: format!("branch-at:example-org/tool:lane/x:{}", "5a7ef".repeat(8)),
        ..good()
    }
}

// rivet: verifies REQ-OWNERACT-023
#[test]
fn a_push_refspec_is_checked_against_its_branch_at_intake() {
    use warte::owneractions::check_push_refspec;
    let sha = "5a7ef".repeat(8);
    let ok = push_item(&format!("git push origin {sha}:refs/heads/lane/x"));
    let dw = ok.check(None).unwrap();
    assert!(check_push_refspec(&ok, &dw).is_ok());
    // planted: zsh's :r modifier ate ":r" from "$sha:refs/heads/…"
    let mangled = push_item(&format!("git push origin {sha}efs/heads/lane/x"));
    let dw = mangled.check(None).unwrap();
    let e = check_push_refspec(&mangled, &dw).unwrap_err();
    assert!(
        e.starts_with("command") && e.contains(&format!("{sha}:refs/heads/lane/x")),
        "{e}"
    );
    // another branch is refused too
    let other = push_item(&format!("git push origin {sha}:refs/heads/lane/y"));
    assert!(check_push_refspec(&other, &other.check(None).unwrap()).is_err());
    // not checked: a push done manually, and a merge
    let manual = OwnerAction {
        done_when: "manual".into(),
        ..push_item("git push origin feat/x")
    };
    assert!(check_push_refspec(&manual, &manual.check(None).unwrap()).is_ok());
    assert!(check_push_refspec(&good(), &good().check(None).unwrap()).is_ok());
}

// rivet: verifies REQ-OWNERACT-023
#[test]
fn an_empty_lease_is_marked_and_a_lease_with_a_value_is_not() {
    let mark = "expects the branch to be absent";
    for bad in [
        "git push --force-with-lease=refs/heads/lane/figures: origin x:refs/heads/lane/figures",
        "git push '--force-with-lease=refs/heads/x:' origin a:refs/heads/x",
        "git push \"--force-with-lease=refs/heads/x:\" origin a:refs/heads/x",
    ] {
        assert!(red_marks(bad).contains(&mark), "{bad}");
    }
    for ok in [
        "git push --force-with-lease=refs/heads/x:441adc8c origin a:refs/heads/x",
        "git push --force-with-lease origin a:refs/heads/x",
        "git push origin a:refs/heads/x",
    ] {
        assert!(!red_marks(ok).contains(&mark), "{ok}");
    }
}

// rivet: verifies REQ-OWNERACT-021
#[test]
fn an_owner_result_is_checked_and_a_plain_done_serializes_as_before() {
    use warte::owneractions::{check_note, with_result, Done, Outcome, NOTE_MAX};
    let base = Done {
        schema_version: 1,
        id: "i1".into(),
        resolved_by: ResolvedBy::Owner,
        at: "2026-12-15T10:00:00Z".into(),
        reason: None,
        outcome: None,
        note: None,
    };
    // byte-identical to v1.6.81's row
    let plain = with_result(base.clone(), Some("done"), Some("  ")).unwrap();
    assert_eq!(
        serde_json::to_string(&plain).unwrap(),
        r#"{"schema_version":1,"id":"i1","resolved_by":"owner","at":"2026-12-15T10:00:00Z"}"#
    );
    assert_eq!(with_result(base.clone(), None, None).unwrap(), plain);
    let failed = with_result(base.clone(), Some("failed"), Some("line 1\nline 2\tx")).unwrap();
    assert_eq!(failed.outcome, Some(Outcome::Failed));
    assert_eq!(failed.note.as_deref(), Some("line 1\nline 2\tx"));
    let v = serde_json::to_value(&failed).unwrap();
    assert_eq!(
        (v["outcome"].as_str(), v["note"].as_str()),
        (Some("failed"), Some("line 1\nline 2\tx"))
    );
    // the limits
    assert!(check_note(&"é".repeat(NOTE_MAX)).is_ok());
    assert!(with_result(base.clone(), None, Some(&"x".repeat(NOTE_MAX + 1))).is_err());
    assert!(with_result(base.clone(), None, Some("colour \u{1b}[31m")).is_err());
    assert!(with_result(base, Some("maybe"), None)
        .unwrap_err()
        .starts_with("outcome"));
}

// rivet: verifies REQ-OWNERACT-024
#[test]
fn the_pickup_mark_says_picked_up_or_not_yet_and_turns_amber_after_a_day() {
    use warte::owneractions::pickup::{mark_html, LATE_S};
    let now = 2_000_000_000;
    assert!(mark_html(Some(now - 60), now - 600, Some(now), now).contains("picked up"));
    let fresh = mark_html(None, now - 3600, Some(now - 7200), now);
    assert!(
        fresh.contains("not picked up yet · agent last seen 2 h ago"),
        "{fresh}"
    );
    assert!(!fresh.contains("late"));
    let late = mark_html(None, now - LATE_S - 1, None, now);
    assert!(
        late.contains(r#"class="pickup late""#) && late.contains("agent not seen"),
        "{late}"
    );
}

// rivet: verifies REQ-DECIDE-012
#[test]
fn a_merge_without_a_statement_still_warns_that_it_cannot_be_undone() {
    let push = OwnerAction {
        action: Action::Push,
        command: "git push origin feat/x".into(),
        url: None,
        done_when: "manual".into(),
        ..good()
    };
    let line = |a: OwnerAction| {
        let rows = vec![(
            "row-a1".to_string(),
            stored("i1", "2026-12-03T09:00:00Z", &a),
        )];
        let html = warte::owneractions::view(&fold(&rows, &[], None, NOW), &BTreeMap::new(), "tok");
        let at = html.find(r#"<p class="oa-meta">"#).expect("the quiet line");
        html[at..at + html[at..].find("</p>").unwrap()].to_string()
    };
    // nobody said anything: warte's own ranking counts a merge as final
    assert!(line(good()).ends_with("· cannot be undone"));
    // and says nothing about a push, which nobody vouched for
    assert!(!line(push.clone()).contains("undone"));
    // the agent's word, either way
    let says = |yes| OwnerAction {
        reversible: Some(yes),
        ..v2(push.clone(), "u")
    };
    assert!(line(says(true)).ends_with("· can be undone"));
    assert!(line(says(false)).ends_with("· cannot be undone"));
}

// ---------- what an empty page rests on ----------

/// An action of `repo`, by the agents row `row`.
fn step_of(row: &str, id: &str, repo: &str, at: &str) -> (String, Value) {
    let v = json!({"id": id, "received_at": at, "item": {"schema_version": 1, "action": "merge",
        "repo": repo, "machine": "any", "command": format!("gh SECRET-{id}"),
        "url": format!("https://github.com/{repo}/pull/1"), "why": "why <b>it</b>",
        "done_when": "manual"}});
    (row.into(), v)
}

// rivet: verifies REQ-OWNERACT-031
#[test]
fn an_outdated_step_is_counted_and_named_but_cannot_be_done() {
    use warte::owneractions::{apply_states, fold, standing::outdated, READY, STALE};
    let rows = [
        step_of("r1", "s1", "example-org/tool", "2026-03-01T10:00:00Z"),
        step_of("r1", "s2", "example-org/tool", "2026-03-02T10:00:00Z"),
        step_of("r2", "s3", "example-org/app", "2026-03-03T10:00:00Z"),
    ];
    let now = 1_772_600_000;
    let mut f = fold(&rows, &[], None, now);
    assert_eq!(f.open.len(), 3, "{:?}", f.refused);
    assert_eq!(outdated(&f, &BTreeMap::new(), now), "", "none: no line");
    let states = [
        ("s1", STALE, Some("superseded by s2")),
        ("s2", READY, None),
        (
            "s3",
            STALE,
            Some("main on example-org/app is no longer at or after expect_sha"),
        ),
    ];
    let states = states
        .iter()
        .map(|(i, s, w)| (i.to_string(), (s.to_string(), w.map(String::from))))
        .collect();
    apply_states(&mut f, &states);
    let names = BTreeMap::from([("r1".to_string(), "agent-1".to_string())]);
    let html = outdated(&f, &names, now);
    assert!(
        html.contains("<summary>2 outdated steps not listed</summary>"),
        "{html}"
    );
    assert!(html.contains("replaced by a newer step") && html.contains("its branch has moved on"));
    assert!(html.contains("from agent-1, posted"));
    assert!(html.contains("why &lt;b&gt;it&lt;/b&gt;"), "{html}");
    for no in ["SECRET-", "<button", "<a ", "s2"] {
        assert!(!html.contains(no), "{no} in {html}");
    }
}

/// The one item's stored state and since when it is in it.
async fn state_since(pool: &sqlx::SqlitePool) -> Option<(String, i64)> {
    sqlx::query_as("SELECT state, since FROM owner_action_state WHERE id = 'x1'")
        .fetch_optional(pool)
        .await
        .unwrap()
}

// rivet: verifies REQ-OWNERACT-032
#[tokio::test]
async fn a_pass_that_cannot_read_keeps_every_state_as_it_was() {
    const AFTER: &str = "workflow-green:example-org/tool:ci.yml:main";
    let dir = tempfile::tempdir().unwrap();
    let config = warte::Config {
        db_path: dir.path().join("state.db"),
        ca_cert_path: dir.path().join("ca.pem"),
        ca_key_path: dir.path().join("ca-key.pem"),
        ..Default::default()
    };
    let db = warte::db::Database::connect(&config.db_path).await.unwrap();
    let pool = db.pool().clone();
    let run = |sql: &'static str| {
        let pool = pool.clone();
        async move { sqlx::query(sql).execute(&pool).await.unwrap() }
    };
    run(
        "INSERT INTO agents (id, name, identity_type, public_key, access_rights, health_status, \
         instance_id, created_at, updated_at) \
         VALUES ('a1', 'a1', 'token', x'6b', '[]', 'unknown', 'test', 'now', 'now')",
    )
    .await;
    let state = warte::server::build_state(config, db).unwrap();
    let item = v3(OwnerAction {
        done_when: "manual".into(),
        after: vec![AFTER.into()],
        ..good()
    });
    let row = stored("x1", "2026-12-03T10:00:00Z", &item);
    assert!(resolve::put(&state, "a1", warte::owneractions::KIND, &row).await);
    run("INSERT INTO owner_action_conditions VALUES ('workflow-green:example-org/tool:ci.yml:main', 1, 1)")
        .await;
    run("INSERT INTO owner_action_state VALUES ('x1', 'ready', NULL, 1, 100)").await;
    let was = Some(("ready".to_string(), 100));
    resolve::refresh(&state).await;
    assert_eq!(state_since(&pool).await, was, "a pass that changes nothing");

    run("ALTER TABLE agent_data RENAME TO away_agent_data").await;
    resolve::refresh(&state).await;
    run("ALTER TABLE away_agent_data RENAME TO agent_data").await;
    assert_eq!(state_since(&pool).await, was, "the steps are unread");

    run("ALTER TABLE owner_action_conditions RENAME TO away_owner_action_conditions").await;
    resolve::refresh(&state).await;
    run("ALTER TABLE away_owner_action_conditions RENAME TO owner_action_conditions").await;
    assert_eq!(state_since(&pool).await, was, "the conditions are unread");

    // a row that does not decode: the states before cannot be read
    run("INSERT INTO owner_action_state VALUES ('junk', 'ready', NULL, 1, 'x')").await;
    resolve::refresh(&state).await;
    assert_eq!(state_since(&pool).await, was, "the states are unread");

    // readable again, a pass writes as usual
    run("DELETE FROM owner_action_state WHERE id = 'junk'").await;
    run("UPDATE owner_action_conditions SET holds = 0").await;
    resolve::refresh(&state).await;
    assert_eq!(state_since(&pool).await.unwrap().0, "blocked");
}
