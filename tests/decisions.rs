//! Decisions in the app (REQ-DECIDE-001, warte#184).

use serde_json::{json, Value};
use warte::decisions::{answer, open};

fn notice(id: &str, rev: u64, tags: &[&str], status: &str, flow: &str) -> Value {
    json!({"schema_version": 2, "id": id, "kind": "needs-decision", "revision": rev,
           "created_at": format!("2026-11-22T0{rev}:00:00Z"), "agent": "a1", "title": format!("Decide {id}"),
           "repo": "example-org/relay", "tags": tags, "status": status, "flow": flow,
           "options": [{"id": "keep", "label": "Keep", "description": "", "pros": [], "cons": []},
                       {"id": "drop", "label": "Drop", "description": "", "pros": [], "cons": []}],
           "recommended": "keep"})
}

fn ao() -> Vec<String> {
    vec!["security".into(), "red-main".into()]
}

const NOW: &str = "2026-11-22T12:00:00Z";

/// Renders one Decisions view (`page` or `view`) over a board with no
/// last-seen times and the CSRF token "tok".
fn board(
    open: &[warte::decisions::Decision],
    answered: &[warte::decisions::Answered],
    closed: &[warte::decisions::Closed],
    now_s: i64,
    f: fn(&warte::decisions::Board) -> String,
) -> String {
    f(&warte::decisions::Board {
        open,
        answered,
        closed,
        last_seen: &std::collections::BTreeMap::new(),
        picked: &Default::default(),
        csrf: "tok",
        now_s,
        overview: &Default::default(),
        attached: &Default::default(),
    })
}

// rivet: verifies REQ-DECIDE-001
#[test]
fn urgent_decisions_come_first_and_answered_or_superseded_ones_disappear() {
    let rows = vec![
        ("row-a".to_string(), notice("n1", 1, &[], "open", "b-flow")),
        (
            "row-b".to_string(),
            notice("n2", 1, &["security"], "open", "z-flow"),
        ),
        ("row-a".to_string(), notice("n3", 1, &[], "open", "a-flow")),
        // n4 was withdrawn by its second revision
        ("row-a".to_string(), notice("n4", 1, &[], "open", "a-flow")),
        (
            "row-a".to_string(),
            notice("n4", 2, &[], "withdrawn", "a-flow"),
        ),
    ];
    let ids = |ds: &[warte::decisions::Decision]| -> Vec<String> {
        ds.iter()
            .map(|d| d.notice["id"].as_str().unwrap().to_string())
            .collect()
    };
    let ds = open(&rows, &[], &ao());
    assert_eq!(ids(&ds), ["n2", "n3", "n1"], "urgent first, then by flow");
    assert_eq!(ds[0].agent_row, "row-b");
    // answered at its revision: gone
    let answers = vec![json!({"notice_id": "n3", "revision": 1})];
    assert_eq!(ids(&open(&rows, &answers, &ao())), ["n2", "n1"]);
    // an answer to an older revision does not hide a newer one
    let mut rows2 = rows.clone();
    rows2.push(("row-a".to_string(), notice("n3", 2, &[], "open", "a-flow")));
    assert_eq!(ids(&open(&rows2, &answers, &ao())), ["n2", "n3", "n1"]);
}

// rivet: verifies REQ-DECIDE-001
// rivet: verifies REQ-DECIDE-004
#[test]
fn only_an_open_current_offered_answer_is_made_and_it_has_the_schema_shape() {
    let rows = vec![
        ("row-a".to_string(), notice("n1", 2, &[], "open", "f")),
        ("row-a".to_string(), notice("n2", 1, &[], "answered", "f")),
    ];
    let answers = vec![json!({"notice_id": "n9", "revision": 1})];
    let (row, a) = answer(
        &rows,
        &answers,
        "n1",
        2,
        "drop",
        Some("ship it Monday"),
        None,
        NOW,
    )
    .unwrap();
    assert_eq!(row, "row-a");
    assert_eq!(
        a,
        json!({"schema_version": 1, "notice_id": "n1", "revision": 2, "option_id": "drop",
               "answered_at": NOW, "via": "warte", "note": "ship it Monday"})
    );
    // an empty note is left out
    let (_, a) = answer(&rows, &answers, "n1", 2, "keep", Some(""), None, NOW).unwrap();
    assert!(a.get("note").is_none());
    // planted refusals: stale revision, unoffered option, closed notice,
    // unknown id, an already-answered one, a note too long
    for (id, rev, opt, note, want) in [
        ("n1", 1, "drop", None, "revision"),
        ("n1", 2, "maybe", None, "option_id"),
        ("n2", 1, "keep", None, "no longer open"),
        ("nope", 1, "keep", None, "no such decision"),
    ] {
        let e = answer(&rows, &answers, id, rev, opt, note, None, NOW).unwrap_err();
        assert!(e.contains(want), "{id}/{rev}/{opt}: {e}");
        // closed and unknown decisions are gone (410, the card leaves the
        // page); a changed revision or option asks for a reload (409)
        let gone = matches!(id, "n2" | "nope");
        assert_eq!(warte::decisions::is_gone(&e), gone, "{e}");
    }
    let done = vec![json!({"notice_id": "n1", "revision": 2})];
    let e = answer(&rows, &done, "n1", 2, "keep", None, None, NOW).unwrap_err();
    assert!(e.contains("already answered") && warte::decisions::is_gone(&e));
    let long = "x".repeat(2001);
    assert!(
        answer(&rows, &answers, "n1", 2, "keep", Some(&long), None, NOW)
            .unwrap_err()
            .starts_with("note")
    );
}

// rivet: verifies REQ-DECIDE-002
#[test]
fn a_decision_card_says_what_to_decide_when_it_was_asked_and_lists_the_answered() {
    use warte::decisions::{answered_recent, page, Decision};
    let now = chrono::DateTime::parse_from_rfc3339("2026-12-05T10:00:00Z")
        .unwrap()
        .timestamp();
    let n = json!({"id": "n1", "revision": 1, "kind": "needs-decision", "status": "open",
        "created_at": "2026-12-05T07:00:00Z", "agent": "warte", "title": "Agent tokens: checks?",
        "question": "Should agent tokens carry checks: read?",
        "body": "rythm gets <403> reading check runs.",
        "recommended": "add", "recommended_why": "the App already holds it",
        "options": [
            {"id": "add", "label": "Add it", "description": "next batch",
             "pros": ["private repos readable"], "cons": ["one more read permission"]},
            {"id": "no", "label": "Keep", "description": "", "pros": [], "cons": []}]});
    let d = Decision {
        agent_row: "row".into(),
        notice: n.clone(),
        urgent: false,
    };
    let html = board(std::slice::from_ref(&d), &[], &[], now, page);
    assert!(html.contains(r#"<p class="question">Should agent tokens carry checks: read?</p>"#));
    assert!(
        html.contains("rythm gets &lt;403&gt; reading check runs."),
        "{html}"
    );
    assert!(
        html.contains(r#"asked 3 h ago (<time datetime="2026-12-05T07:00:00Z" data-f="dt">2026-12-05 07:00 UTC</time>)"#),
        "{html}"
    );
    assert!(html.contains("<li>private repos readable</li>"));
    assert!(html.contains("<li>one more read permission</li>"));
    assert!(html.contains("Add it (recommended)"));
    assert!(html.contains("1 waiting"));
    // cons on an option are a case against: no red mark
    assert!(!html.contains("no case against given"), "{html}");
    let mut bare = d.clone();
    bare.notice["options"][0]["cons"] = json!([]);
    assert!(board(&[bare], &[], &[], now, page).contains("no case against given"));

    // answered: listed with the chosen label, newest first, 14 days back
    let rows = vec![("row".to_string(), n.clone())];
    let answers = vec![
        json!({"notice_id": "n1", "revision": 1, "option_id": "add",
               "answered_at": "2026-12-05T09:00:00Z", "via": "warte"}),
        json!({"notice_id": "n1", "revision": 1, "option_id": "no",
               "answered_at": "2026-11-01T09:00:00Z", "via": "terminal"}),
        json!({"notice_id": "gone", "revision": 1, "option_id": "x",
               "answered_at": "2026-12-05T09:00:00Z", "via": "warte"}),
    ];
    let recent = answered_recent(&rows, &answers, now);
    assert_eq!(
        recent.len(),
        1,
        "older than 14 days and unknown notices are left out"
    );
    let html = board(&[], &recent, &[], now, page);
    // the page and its script, which counts again after the last answer
    assert_eq!(html.matches("No decision card is open.").count(), 2);
    assert!(html.contains(r#"Answered in the last 14 days (<span class="n">1</span>)"#));
    assert!(
        html.contains("<td>Add it</td>") && html.contains("60 min ago"),
        "{html}"
    );
}

fn at(ts: &str) -> i64 {
    chrono::DateTime::parse_from_rfc3339(ts)
        .unwrap()
        .timestamp()
}

fn ux_decision(created_at: &str) -> warte::decisions::Decision {
    warte::decisions::Decision {
        agent_row: "row-a".into(),
        notice: json!({"id": "n1", "revision": 1, "kind": "needs-decision", "status": "open",
            "created_at": created_at, "agent": "agent-a", "repo": "example-org/example-repo",
            "title": "Pick the cache", "question": "Which cache backs the build?",
            "body": "The build is slow.", "recommended": "disk",
            "recommended_why": "cheap. Against: a cold start is slower.",
            "options": [
                {"id": "disk", "label": "Disk cache", "description": "local disk",
                 "pros": ["no network"], "cons": ["cold after a wipe"]},
                {"id": "remote", "label": "Remote cache", "description": "shared",
                 "pros": ["shared hits"], "cons": ["needs a server"]}]}),
        urgent: false,
    }
}

// rivet: verifies REQ-DECIDE-003
#[test]
fn the_card_shows_title_question_options_and_age_and_folds_the_rest() {
    use warte::decisions::{page, view};
    let now = at("2026-12-10T12:00:00Z");
    let d = ux_decision("2026-12-08T12:00:00Z");
    for f in [page as fn(&warte::decisions::Board) -> String, view] {
        let html = board(std::slice::from_ref(&d), &[], &[], now, f);
        let fold = html
            .find(r#"<details class="d-more">"#)
            .expect("a Details fold");
        let before = &html[..fold];
        let inside = &html[fold..];
        assert!(
            before.contains(r#"<b class="d-title">Pick the cache</b>"#),
            "{html}"
        );
        assert!(before.contains(r#"<span class="chip">agent-a</span>"#));
        assert!(before.contains(r#"<span class="chip">example-org/example-repo</span>"#));
        assert!(before.contains(">asked 2 d ago</span>"), "{before}");
        assert!(before.contains("Which cache backs the build?"));
        assert!(before.contains(r#"class="btn-small d-opt primary" data-option="disk""#));
        assert!(before.contains("Disk cache (recommended)</button>"));
        assert!(before.contains(r#"data-option="remote""#));
        assert!(
            before.contains("1 waiting · oldest asked 2 d ago"),
            "{before}"
        );
        assert!(!before.contains("Your note goes to the agent"));
        // folded: context, prio, why, the case against, pros and cons, the note
        for want in [
            "The build is slow.",
            "P2: needs your decision",
            "<b>Why the recommendation</b>",
            "<b>The strongest case against the recommendation</b> A cold start is slower.",
            "<li>no network</li>",
            "<li>cold after a wipe</li>",
            r#"name="note""#,
            "Your note goes to the agent with your answer.",
            r#"asked 2 days ago (<time datetime="2026-12-08T12:00:00Z" data-f="dt">2026-12-08 12:00 UTC</time>)"#,
        ] {
            assert!(inside.contains(want), "{want} in Details: {inside}");
            assert!(!before.contains(want), "{want} before Details");
        }
        assert!(!before.contains("<li>no network</li>"));
    }
    // a revision says when it was updated; an agent's heartbeat is shown
    let mut r = ux_decision("2026-12-10T09:00:00Z");
    r.notice["revision"] = json!(2);
    r.notice["opened_at"] = json!("2026-12-01T12:00:00Z");
    let seen =
        std::collections::BTreeMap::from([("row-a".to_string(), at("2026-12-10T11:30:00Z"))]);
    let html = warte::decisions::page(&warte::decisions::Board {
        open: std::slice::from_ref(&r),
        answered: &[],
        closed: &[],
        last_seen: &seen,
        picked: &Default::default(),
        csrf: "tok",
        now_s: now,
        overview: &Default::default(),
        attached: &Default::default(),
    });
    assert!(html.contains(">updated 3 h ago</span>"), "{html}");
    assert!(html.contains("agent last seen 30 min ago"), "{html}");
    assert!(
        html.contains("oldest asked 9 d ago"),
        "the count line counts from revision 1"
    );
    assert!(
        !html.contains("check it still applies"),
        "a fresh revision is not outdated"
    );
}

// rivet: verifies REQ-DECIDE-003
#[test]
fn a_decision_older_than_seven_days_says_check_it_still_applies() {
    use warte::decisions::page;
    let now = at("2026-12-10T12:00:00Z");
    let old = board(&[ux_decision("2026-12-02T12:00:00Z")], &[], &[], now, page);
    assert!(
        old.contains(r#"<span class="mark amber">asked 8 days ago: check it still applies</span>"#),
        "{old}"
    );
    assert!(old.contains(r#"class="decision outdated""#));
    assert!(
        old.contains("data-notice=\"n1\""),
        "never hidden for its age"
    );
    let young = board(&[ux_decision("2026-12-04T12:00:00Z")], &[], &[], now, page);
    assert!(!young.contains("check it still applies"), "{young}");
    assert!(!young.contains("outdated"));
}

// rivet: verifies REQ-DECIDE-003
#[test]
fn my_actions_lists_what_was_answered_and_what_closed_without_an_answer() {
    use warte::decisions::{answered_recent, closed_recent, page, view};
    let now = at("2026-12-10T12:00:00Z");
    let n = |id: &str, rev: u64, status: &str, created: &str| {
        let mut v = ux_decision(created).notice;
        v["id"] = json!(id);
        v["title"] = json!(format!("Decide {id}"));
        v["revision"] = json!(rev);
        v["status"] = json!(status);
        ("row-a".to_string(), v)
    };
    let rows = vec![
        n("ans", 1, "open", "2026-12-09T08:00:00Z"),
        // withdrawn keeps its revision
        n("wd", 1, "withdrawn", "2026-12-09T10:00:00Z"),
        n("wd", 1, "open", "2026-12-08T10:00:00Z"),
        // revision 1 unanswered, replaced by revision 2 (still open)
        n("rv", 1, "open", "2026-12-07T10:00:00Z"),
        n("rv", 2, "open", "2026-12-09T11:00:00Z"),
        n("sup", 1, "superseded", "2026-12-09T09:00:00Z"),
        // closed long ago: left out
        n("old", 1, "withdrawn", "2026-11-01T09:00:00Z"),
    ];
    let answers = vec![
        json!({"notice_id": "ans", "revision": 1, "option_id": "remote",
        "answered_at": "2026-12-10T11:00:00Z", "via": "warte", "note": "use the shared one"}),
    ];
    let recent = answered_recent(&rows, &answers, now);
    let closed = closed_recent(&rows, &answers, now);
    let whys: Vec<(&str, &str)> = closed
        .iter()
        .map(|c| (c.notice["id"].as_str().unwrap(), c.why.as_str()))
        .collect();
    assert_eq!(
        whys,
        [
            ("rv", "replaced by revision 2"),
            ("wd", "withdrawn by the agent"),
            ("sup", "superseded by the agent"),
        ]
    );
    let open = warte::decisions::open(&rows, &answers, &[]);
    for f in [view as fn(&warte::decisions::Board) -> String, page] {
        let html = board(&open, &recent, &closed, now, f);
        let fold = html
            .split(r#"<details class="d-done d-done-answered"><summary>Answered in the last 14 days (<span class="n">1</span>)</summary>"#)
            .nth(1)
            .unwrap_or_else(|| panic!("no Answered fold: {html}"));
        assert!(
            fold.contains("Decide ans") && fold.contains("Remote cache"),
            "{fold}"
        );
        assert!(fold.contains("note: use the shared one") && fold.contains("60 min ago"));
        let gone = html
            .split("Closed without an answer in the last 14 days (3)")
            .nth(1)
            .unwrap_or_else(|| panic!("no closed fold: {html}"));
        assert!(gone.contains("withdrawn by the agent") && gone.contains("replaced by revision 2"));
        assert!(!html.contains("Decide old"));
        assert!(html.contains("1 waiting"), "only rv is open: {html}");
    }
    // the fold is there with nothing in it, so an answer can move into it
    let html = board(&[], &[], &[], now, view);
    assert!(html.contains(r#"Answered in the last 14 days (<span class="n">0</span>)"#));
    assert!(!html.contains("Closed without an answer"));
}

// rivet: verifies REQ-DECIDE-003
// rivet: verifies REQ-DECIDE-004
#[test]
fn an_answer_shows_in_place_and_moves_to_the_answered_fold() {
    let html = board(
        &[ux_decision("2026-12-09T12:00:00Z")],
        &[],
        &[],
        at("2026-12-10T12:00:00Z"),
        warte::decisions::view,
    );
    for want in [
        r#"document.getElementById("my-decisions")"#,
        r#"b.textContent = "sending…""#,
        r#"x.disabled = true"#,
        r#""✓ Answered: " + label + " · just now""#,
        r#"s.className = "decision-status err""#,
        r#"x.disabled = false"#,
        "setTimeout(function () { moveToDone(card, label, note); }, 2000)",
        r#"querySelector("details.d-done-answered")"#,
        r#""X-Warte-CSRF": root.dataset.csrf"#,
        r#"a.target = "_blank""#,
        // a decision closed elsewhere leaves the list instead of erroring
        "r.status === 410",
        "Already closed, nothing to answer: it leaves the list.",
        "setTimeout(function () { card.remove(); recount(); }, 2000)",
    ] {
        assert!(html.contains(want), "{want}");
    }
    assert!(!html.contains("innerHTML"), "text only, never markup");
    // the status line sits right under the buttons
    let b = html.find(r#"<div class="d-options">"#).unwrap();
    let s = html.find(r#"<p class="decision-status""#).unwrap();
    let d = html.find(r#"<details class="d-more">"#).unwrap();
    assert!(b < s && s < d);
    let page = board(&[], &[], &[], 0, warte::decisions::page);
    assert!(page.contains(r#"document.getElementById("decisions")"#));
}

// rivet: verifies REQ-DECIDE-003
#[test]
fn a_script_in_title_question_or_option_label_is_escaped() {
    let mut d = ux_decision("2026-12-09T12:00:00Z");
    d.notice["title"] = json!("<script>alert(1)</script>");
    d.notice["question"] = json!("<script>q</script>");
    d.notice["options"][0]["label"] = json!("<script>o</script>");
    d.notice["agent"] = json!("<b>a</b>");
    for f in [
        warte::decisions::page as fn(&warte::decisions::Board) -> String,
        warte::decisions::view,
    ] {
        let html = board(
            std::slice::from_ref(&d),
            &[],
            &[],
            at("2026-12-10T12:00:00Z"),
            f,
        );
        assert!(
            !html.contains("<script>alert")
                && !html.contains("<script>q")
                && !html.contains("<script>o"),
            "{html}"
        );
        assert!(html.contains("&lt;script&gt;alert(1)&lt;/script&gt;"));
        assert!(html.contains("&lt;script&gt;q&lt;/script&gt;"));
        assert!(html.contains(r#"data-label="&lt;script&gt;o&lt;/script&gt;""#));
        assert!(!html.contains("<b>a</b>"));
    }
}

// rivet: verifies REQ-DECIDE-003
#[test]
fn the_why_line_stops_before_the_case_against() {
    use warte::decisions::why_head;
    assert_eq!(
        why_head("cheap. Against: a cold start is slower. Wrong if: wipes are daily."),
        "cheap."
    );
    assert_eq!(why_head("cheap. Wrong if: wipes are daily."), "cheap.");
    assert_eq!(why_head("cheap and simple"), "cheap and simple");
    // a label inside a word is not a clause
    assert_eq!(why_head("NotAgainst: x"), "NotAgainst: x");
}

// rivet: verifies REQ-DECIDE-006
#[test]
fn an_answer_from_the_page_says_how_long_it_was_read_and_whether_that_was_quick() {
    use warte::decisions::{expected_s, reading, ReadingIn};
    // "Decide n1" and the labels Keep and Drop: 4 words, under the 10 s floor
    let n = notice("n1", 2, &[], "open", "f");
    assert_eq!(expected_s(&n), 10);
    // 400 words at 200 per minute: 120 s
    let mut long = n.clone();
    long["body"] = Value::from(vec!["word"; 396].join(" "));
    assert_eq!(expected_s(&long), 120);

    let r = |a: f64, s: f64, v: u64| ReadingIn {
        active_s: a,
        span_s: s,
        visits: v,
    };
    let now = at(NOW);
    let q = reading(&long, r(30.4, 95.0, 2), now);
    assert_eq!(q["active_s"], 30);
    assert_eq!(q["span_s"], 95);
    assert_eq!(q["visits"], 2);
    assert_eq!(q["expected_s"], 120);
    assert_eq!(q["quick"], true);
    assert_eq!(q["read_at"], "2026-11-22T11:58:25Z");
    assert_eq!(reading(&long, r(120.0, 120.0, 1), now)["quick"], false);
    // a client's numbers are clamped, never trusted past a day or below 0
    let bad = reading(&n, r(f64::NAN, -5.0, u64::MAX), now);
    assert_eq!(
        (bad["active_s"].as_u64(), bad["span_s"].as_u64()),
        (Some(0), Some(0))
    );
    assert_eq!(bad["visits"], 1000);
    assert_eq!(reading(&n, r(1e12, 1e12, 1), now)["active_s"], 86_400);
    // span never less than the time on screen
    assert_eq!(reading(&n, r(50.0, 3.0, 1), now)["span_s"], 50);

    // answer() attaches it; an answer with no measurement has none
    let rows = vec![("row-a".to_string(), notice("n1", 2, &[], "open", "f"))];
    let (_, a) = answer(&rows, &[], "n1", 2, "keep", None, Some(r(4.0, 6.0, 1)), NOW).unwrap();
    assert_eq!(a["reading"]["quick"], true, "{a}");
    assert_eq!(a["reading"]["expected_s"], 10, "{a}");
    let (_, a) = answer(&rows, &[], "n1", 2, "keep", None, None, NOW).unwrap();
    assert!(a.get("reading").is_none(), "{a}");
    // the page's JSON shape is what the route reads
    let p: ReadingIn =
        serde_json::from_value(json!({"active_s": 4, "span_s": 6.5, "visits": 1})).unwrap();
    assert_eq!(p, r(4.0, 6.5, 1));
}

// rivet: verifies REQ-DECIDE-006
#[test]
fn a_reconfirm_revision_shows_the_earlier_answer_time_and_the_expected_time() {
    let rows = vec![(
        "row-a".to_string(),
        notice("n1", 3, &["reconfirm"], "open", "f"),
    )];
    let answers = vec![
        json!({"notice_id": "n1", "revision": 1, "answered_at": "2026-11-22T08:00:00Z"}),
        json!({"notice_id": "n1", "revision": 2, "answered_at": "2026-11-22T10:00:00Z",
               "reading": {"active_s": 4, "expected_s": 25, "quick": true}}),
        json!({"notice_id": "n9", "revision": 2, "answered_at": "2026-11-22T11:00:00Z"}),
    ];
    let open = open(&rows, &answers, &ao());
    assert_eq!(open.len(), 1);
    let html = board(&open, &[], &[], at(NOW), warte::decisions::page);
    let banner = html
        .split(r#"<p class="d-reconfirm""#)
        .nth(1)
        .expect("a banner")
        .split("</p>")
        .next()
        .unwrap();
    assert!(
        banner.contains(r#"<time datetime="2026-11-22T10:00:00Z""#),
        "{banner}"
    );
    assert!(
        banner.contains("after 4 s on screen; reading it takes about 25 s"),
        "{banner}"
    );
    assert!(
        html.find("d-reconfirm").unwrap() < html.find(r#"class="question""#).unwrap(),
        "the banner comes before the question"
    );
    // without the tag, no banner even with an earlier answer
    let plain = vec![("row-a".to_string(), notice("n1", 3, &[], "open", "f"))];
    let html = board(
        &open_of(&plain, &answers),
        &[],
        &[],
        at(NOW),
        warte::decisions::page,
    );
    assert!(!html.contains("d-reconfirm"), "{html}");
    // an earlier answer with no reading: the banner without numbers
    let bare = vec![answers[0].clone()];
    let html = board(
        &open_of(&rows, &bare),
        &[],
        &[],
        at(NOW),
        warte::decisions::page,
    );
    assert!(html.contains("You answered the earlier revision"), "{html}");
    assert!(!html.contains("s on screen; reading"), "{html}");
}

fn open_of(rows: &[(String, Value)], answers: &[Value]) -> Vec<warte::decisions::Decision> {
    open(rows, answers, &ao())
}

// rivet: verifies REQ-DECIDE-012
#[test]
fn the_focus_page_is_the_card_itself() {
    let now = at("2026-12-10T12:00:00Z");
    for (f, root) in [
        (
            warte::decisions::page as fn(&warte::decisions::Board) -> String,
            1,
        ),
        // inside My actions the outer view brings the script, once
        (warte::decisions::view, 0),
    ] {
        let html = board(&[ux_decision("2026-12-09T12:00:00Z")], &[], &[], now, f);
        assert_eq!(html.matches("warte.focus.").count(), root, "{html}");
        assert_eq!(html.matches(r#"data-notice="n1""#).count(), 1);
        assert_eq!(html.matches("data-read-s=\"").count(), 1);
    }
    let mine =
        warte::owneractions::ranked_view("", &[], "", &Default::default(), "", "tok", true, "");
    assert_eq!(mine.matches("warte.focus.owner-actions").count(), 1);
}

// rivet: verifies REQ-DECIDE-013
#[test]
fn the_overview_names_each_decisions_project_and_shows_a_goal_only_when_there_is_one() {
    use warte::decisions::board::{project, valid_project, Overview};
    assert_eq!(
        project(&json!({"repo": "example-org/app", "agent": "a1"})),
        "example-org/app"
    );
    assert_eq!(project(&json!({"repo": "", "agent": "a1"})), "a1");
    assert_eq!(project(&json!({})), "other");
    assert!(valid_project("example-org/app"));
    for bad in ["", "a\nb", &"x".repeat(201)] {
        assert!(!valid_project(bad), "{bad:?}");
    }
    let rows = vec![("row-a".to_string(), notice("n1", 1, &[], "open", "f"))];
    let open = warte::decisions::open(&rows, &[], &ao());
    let now = chrono::DateTime::parse_from_rfc3339(NOW)
        .unwrap()
        .timestamp();
    let closed = warte::decisions::closed_recent(
        &[("row-a".to_string(), notice("n2", 1, &[], "withdrawn", "f"))],
        &[],
        now,
    );
    let answer = json!({"notice_id": "n3", "revision": 1, "option_id": "drop", "note": "<b>soon</b>",
                        "answered_at": "2026-11-22T11:00:00Z", "via": "warte",
                        "reading": {"active_s": 12.4, "expected_s": 60}});
    let answered = warte::decisions::answered_recent(
        &[("row-a".to_string(), notice("n3", 1, &[], "open", "f"))],
        &[answer],
        now,
    );
    let draw = |overview: &Overview, f: fn(&warte::decisions::Board) -> String| {
        f(&warte::decisions::Board {
            open: &open,
            answered: &answered,
            closed: &closed,
            last_seen: &Default::default(),
            picked: &Default::default(),
            csrf: "tok",
            now_s: now,
            overview,
            attached: &Default::default(),
        })
    };
    let full = Overview {
        stars: ["example-org/<x>".to_string()].into(),
        goal: Some("Fly & land".into()),
        next: [("example-org/relay".to_string(), "v2 on Friday".to_string())].into(),
    };
    for f in [
        warte::decisions::page as fn(&warte::decisions::Board) -> String,
        warte::decisions::view,
    ] {
        let html = draw(&full, f);
        assert!(
            html.contains(r#"data-project="example-org/relay"><div class="d-head">"#),
            "{html}"
        );
        assert!(html.contains("Fly &amp; land"));
        assert!(html.contains(r#"data-star="1""#) && html.contains(r#"data-next="v2 on Friday""#));
        assert!(html.contains("you answered: Drop") && html.contains("Your note: &lt;b&gt;soon"));
        assert!(html.contains("Read in 12 s") && html.contains("withdrawn by the agent"));
        assert!(!html.contains("example-org/<x>") && !html.contains("<b>soon"));
        // one script, and before the focus script: the pile follows the order on screen
        assert_eq!(html.matches("warte.board.view").count(), 1);
        if let Some(focus) = html.find("warte.focus.") {
            assert!(html.find("warte.board.view").unwrap() < focus);
        }
        assert!(!draw(&Overview::default(), f).contains("bd-goal"));
    }
}

// rivet: verifies REQ-DECIDE-014
#[test]
fn a_background_page_is_text_whatever_markup_it_carries() {
    use warte::decisions::attach::markdown;
    for (src, want) in [
        ("# One\n\ntext\nmore", "<h5>One</h5><p>text more</p>"),
        ("### Deep", "<h6>Deep</h6>"),
        ("- a\n  b\n- c\n1. d", "<ul><li>a b</li><li>c</li></ul><ol><li>d</li></ol>"),
        ("> a\n> b", "<blockquote>a b</blockquote>"),
        ("```\n<b>&\n```\nx", "<pre><code>&lt;b&gt;&amp;</code></pre><p>x</p>"),
        ("a `x*y` **b `c`** *d*", "<p>a <code>x*y</code> <strong>b <code>c</code></strong> *d*</p>"),
        ("a ** b ` c [ d", "<p>a ** b ` c [ d</p>"),
        ("| a | b |\n|---|:-:|\n| 1 | **2** |", "<div class=\"scroll\"><table class=\"data-table\"><thead><tr><th>a</th><th>b</th></tr></thead><tbody><tr><td>1</td><td><strong>2</strong></td></tr></tbody></table></div>"),
        ("#no\n|no", "<p>#no |no</p>"),
        // a character that would not show is written as its code
        (
            "\u{feff}# One\n\na\u{202e}b `c\u{200b}`",
            "<p>[U+FEFF]# One</p><p>a[U+202E]b <code>c[U+200B]</code></p>",
        ),
        ("", ""),
    ] {
        assert_eq!(markdown(src), want, "{src:?}");
    }
    let link = markdown("[bank.example](https://other.example/x?a=1&b=2)");
    assert!(
        link.contains(r#"href="https://other.example/x?a=1&amp;b=2""#),
        "{link}"
    );
    assert!(
        link.contains("(other.example)") && link.contains("noopener"),
        "{link}"
    );
    // planted: nothing here may become a tag, an attribute or another scheme
    for bad in [
        "<script>alert(1)</script>",
        "# <img src=x onerror=alert(1)>",
        "- <svg/onload=alert(1)>",
        "| <i>a |\n|---|\n| <i>b |",
        "> <iframe>",
        "`<b>`",
        "**<b>**",
        "[<b>x](https://a.example)",
        "![x](http://a.example/x.png)",
        "[x](javascript:alert(1))",
        "[x](data:text/html,1)",
        "[x](http://a.example)",
        "[x](https://a.example\"onmouseover=\"alert(1))",
        "[x](https://user@a.example/)",
        "[x](https://)",
        "```\n</code></pre><script>",
    ] {
        let html = markdown(bad);
        for tag in ["<script", "<img", "<svg", "<i>", "<iframe", "<b>"] {
            assert!(!html.contains(tag), "{bad:?} gave {html}");
        }
        let links = html.matches("href=").count();
        assert_eq!(
            links,
            usize::from(bad.starts_with("[<b>x]")),
            "{bad:?} gave {html}"
        );
    }
    // the largest page of marks alone stays quick
    let t = std::time::Instant::now();
    for m in ["[", "**", "`", "|", "> ", "[a](", "- "] {
        markdown(&m.repeat(20_000 / m.len()));
        markdown(&format!("{m}\n").repeat(20_000 / (m.len() + 1)));
    }
    assert!(t.elapsed().as_secs() < 5, "{:?}", t.elapsed());
}

// rivet: verifies REQ-DECIDE-014
#[test]
fn an_attachment_is_checked_and_shows_with_the_revision_it_was_written_for() {
    use warte::decisions::attach::{choose, parse};
    let good = |rev: u64, title: &str| {
        json!({"schema_version": 1, "notice_id": "n1", "revision": rev,
               "steps": [{"label": "One", "note": "<b>"}, {"label": "Two"}],
               "page": {"title": title, "markdown": "word ".repeat(250)}})
    };
    assert!(parse(&good(1, "t").to_string()).is_ok());
    let edit = |k: &str, v: Value| {
        let mut g = good(1, "t");
        g[k] = v;
        g.to_string()
    };
    let step = |l: String, n: String| json!([{"label": l, "note": n}, {"label": "b"}]);
    for (what, bad) in [
        ("version", edit("schema_version", json!(2))),
        ("no id", edit("notice_id", json!(""))),
        ("revision 0", edit("revision", json!(0))),
        ("one step", edit("steps", json!([{"label": "a"}]))),
        (
            "seven steps",
            edit("steps", json!(vec![json!({"label": "a"}); 7])),
        ),
        (
            "empty label",
            edit("steps", step(" ".into(), String::new())),
        ),
        (
            "long label",
            edit("steps", step("x".repeat(41), String::new())),
        ),
        (
            "long note",
            edit("steps", step("a".into(), "x".repeat(121))),
        ),
        (
            "two lines",
            edit("steps", step("a\nb".into(), String::new())),
        ),
        (
            "long title",
            edit("page", json!({"title": "x".repeat(101), "markdown": "a"})),
        ),
        (
            "long page",
            edit(
                "page",
                json!({"title": "t", "markdown": "x".repeat(20_001)}),
            ),
        ),
        (
            "empty page",
            edit("page", json!({"title": "t", "markdown": " "})),
        ),
        ("unknown field", edit("extra", json!(1))),
        (
            "neither",
            json!({"schema_version": 1, "notice_id": "n1", "revision": 1}).to_string(),
        ),
        ("not JSON", "x".into()),
    ] {
        assert!(parse(&bad).is_err(), "{what}");
    }
    // newest row first: the exact revision, else the latest earlier, never a later
    let rows: Vec<String> = [good(3, "c"), good(1, "a2"), good(1, "a")]
        .iter()
        .map(Value::to_string)
        .collect();
    let title = |rev| choose(&rows, "n1", rev).map(|a| a.page.unwrap().title);
    assert_eq!(title(1).as_deref(), Some("a2"));
    assert_eq!(title(2).as_deref(), Some("a2"));
    assert_eq!(title(3).as_deref(), Some("c"));
    assert!(choose(&rows, "n2", 1).is_none());
    assert!(choose(&rows[..1], "n1", 1).is_none());

    let open = warte::decisions::open(
        &[("row-a".to_string(), notice("n1", 2, &[], "open", "f"))],
        &[],
        &ao(),
    );
    let draw =
        |attached: &std::collections::BTreeMap<String, warte::decisions::attach::Attachment>| {
            warte::decisions::page(&warte::decisions::Board {
                open: &open,
                answered: &[],
                closed: &[],
                last_seen: &Default::default(),
                picked: &Default::default(),
                csrf: "tok",
                now_s: 0,
                overview: &Default::default(),
                attached,
            })
        };
    let at = |a: Value| [("n1".to_string(), parse(&a.to_string()).unwrap())].into();
    let html = draw(&at(good(2, "<i>Why")));
    assert!(html.contains("Background, 2 minutes") && html.contains("Background: &lt;i&gt;Why"));
    assert!(html.contains("<li><b>One</b><span>&lt;b&gt;</span></li><li><b>Two</b></li>"));
    assert!(!html.contains("not updated for this revision"));
    assert!(draw(&at(good(1, "t"))).contains("Background not updated for this revision."));
    let none = draw(&Default::default());
    assert!(!none.contains("at-chip") && !none.contains("at-steps") && !none.contains("at-page"));
}
