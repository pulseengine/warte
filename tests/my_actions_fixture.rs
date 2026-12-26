//! The My actions page as a committed fixture for the browser test
//! tests/playwright/my-actions.spec.ts (REQ-OWNERACT-017). Its scripts must be
//! the ones warte renders now, so the browser runs today's code:
//! `UPDATE_FIXTURES=1 cargo test --test my_actions_fixture` rewrites it.

use serde_json::json;
use std::collections::BTreeMap;
use warte::owneractions::{
    chores, closed_view, fold, priority, ranked_view, with_rev, Action, OwnerAction,
};

const PATH: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/playwright/fixture/my-actions.html"
);

fn render() -> String {
    let now = warte::hub::now();
    let at = |h: i64| {
        chrono::DateTime::from_timestamp(now - h * 3600, 0)
            .unwrap()
            .to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
    };
    let a = OwnerAction {
        schema_version: 1,
        action: Action::Push,
        repo: "example-org/tool".into(),
        machine: "build-host".into(),
        command: "git push origin feat/x".into(),
        url: None,
        why: "a workflow file changed".into(),
        done_when: "manual".into(),
        posted_by: None,
        unblocks: None,
        reversible: None,
        waits_on: vec![],
        after: vec![],
        expect_sha: None,
    };
    let b = OwnerAction {
        action: Action::Merge,
        command: "gh pr merge 12 --squash".into(),
        done_when: "pr-merged:example-org/tool#12".into(),
        why: "every check passed".into(),
        ..a.clone()
    };
    // a second open chore, below the first (REQ-OWNERACT-022)
    let c = OwnerAction {
        action: Action::Rerun,
        command: "gh run rerun 77".into(),
        why: "a flaky job".into(),
        ..a.clone()
    };
    let rows = vec![
        (
            "r1".to_string(),
            json!({"id": "open-1", "received_at": at(3), "item": a}),
        ),
        (
            "r1".to_string(),
            json!({"id": "open-2", "received_at": at(2), "item": c}),
        ),
        (
            "r1".to_string(),
            json!({"id": "closed-1", "received_at": at(9), "item": b}),
        ),
    ];
    let dones = vec![(
        "r1".to_string(),
        json!({"schema_version": 1, "id": "closed-1", "resolved_by": "owner", "at": at(1)}),
    )];
    let f = fold(&rows, &dones, None, now);
    let names = BTreeMap::from([("r1".to_string(), "a1".to_string())]);
    let ctx = priority::Ctx {
        now,
        ..Default::default()
    };
    let cs = chores(&f, &names, &ctx, vec![]);
    let d = warte::decisions::Decision {
        agent_row: "r1".into(),
        notice: json!({"id": "n1", "revision": 1, "kind": "needs-decision", "title": "Pick one", "repo": "example-org/tool",
                       "question": "Which?", "recommended": "a", "recommended_why": "it is smaller",
                       "options": [{"id": "a", "label": "A"}, {"id": "b", "label": "B"}]}),
        urgent: false,
    };
    let attached = BTreeMap::from([(
        "n1".to_string(),
        warte::decisions::attach::parse(
            &json!({"schema_version": 1, "notice_id": "n1", "revision": 1,
                "steps": [{"label": "Request", "note": "the agent asks"}, {"label": "Review"},
                          {"label": "Release", "note": "after your answer"}],
                "page": {"title": "How the two differ", "markdown":
                    "## Today\n\nThe tool **stops** at the first fault.\n\n| Option | Effort |\n|---|---|\n| A | small |\n\n- see [the guide](https://docs.example/guide)\n"}})
            .to_string(),
        )
        .unwrap(),
    )]);
    let overview = warte::decisions::board::Overview {
        stars: ["example-org/site".to_string()].into(),
        goal: Some("The first component runs on a real board".into()),
        next: BTreeMap::from([("example-org/site".to_string(), "v0.2 next week".to_string())]),
    };
    let decisions = warte::decisions::view(&warte::decisions::Board {
        open: std::slice::from_ref(&d),
        answered: &[],
        closed: &[],
        last_seen: &BTreeMap::new(),
        picked: &Default::default(),
        csrf: "tok",
        now_s: now,
        overview: &overview,
        attached: &attached,
    });
    let closed = closed_view(&f, &names, now, true);
    let v = ranked_view(
        &decisions,
        &cs,
        "",
        &BTreeMap::new(),
        &closed,
        "tok",
        true,
        "",
    );
    // REQ-OWNERACT-020: with a revision, so the page polls itself
    let v = with_rev(&v, "0000000000000001");
    format!(
        "<!doctype html>\n<html><head><meta charset=\"utf-8\"><title>My actions fixture</title><style>\n{}</style></head>\n<body><main id=\"content\">{v}</main></body></html>\n",
        // the dashboard's own styles, so layout tests measure what the owner sees
        include_str!("../templates/dashboard.css")
    )
}

/// Every `<script>` body, in order.
fn scripts(html: &str) -> Vec<&str> {
    html.split("<script>")
        .skip(1)
        .filter_map(|s| s.split("</script>").next())
        .collect()
}

// rivet: verifies REQ-OWNERACT-017
#[test]
fn the_browser_fixture_runs_the_scripts_warte_renders_now() {
    let html = render();
    if std::env::var_os("UPDATE_FIXTURES").is_some() {
        std::fs::write(PATH, &html).unwrap();
        return;
    }
    let committed = std::fs::read_to_string(PATH)
        .expect("no fixture: UPDATE_FIXTURES=1 cargo test --test my_actions_fixture");
    let now = scripts(&html);
    assert!(
        now.len() >= 2,
        "the tab and Done scripts, and the answer script"
    );
    assert_eq!(
        scripts(&committed),
        now,
        "the fixture's scripts are stale: UPDATE_FIXTURES=1 cargo test --test my_actions_fixture"
    );
    for hook in [
        "data-done",
        "data-reopen",
        "data-option",
        r#"data-tab="closed""#,
    ] {
        assert!(committed.contains(hook), "the fixture has no {hook}");
    }
}
