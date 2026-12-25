//! "The way" as a committed fixture for the browser test
//! tests/playwright/way.spec.ts (REQ-WAY-001, REQ-WAY-002): the page warte
//! renders today, from invented results of an invented robot.
//! `UPDATE_FIXTURES=1 cargo test --test way_fixture` rewrites it.

use serde_json::json;
use warte::way::{report::Report, view};

const PATH: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/playwright/fixture/way-partial.html"
);

/// The checksum the browser test answers with a picture.
const HERE: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const GONE: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

fn result(
    step: &str,
    id: &str,
    day: u32,
    place: &str,
    commit: &str,
    status: &str,
) -> serde_json::Value {
    json!({"step": step, "title": format!("What {id} showed, said in one sentence"),
           "artifact": id, "run": format!("run-{day}"), "at": format!("2026-03-{day:02}T12:00:00Z"),
           "environment": place, "commit": commit, "status": status, "on_main": true,
           "limits": "One run only."})
}

fn render() -> String {
    let c = "0123456789abcdef0123456789abcdef01234567";
    let steps: Vec<_> = [
        ("1", "Split the work between two wheels", true),
        ("2", "The two wheels talk", false),
        ("3", "Build both programs", false),
        ("4", "Both together, with planted faults", false),
        ("5a", "Stop at the edge", false),
        ("5b", "The same on the board", false),
        ("6", "One turn within 1 ms", false),
    ]
    .iter()
    .map(|(no, title, verified)| {
        json!({"id": format!("REQ-{no}"), "no": no, "title": title, "verified": verified})
    })
    .collect();
    let app = json!({
        "schema_version": 1, "project": "app", "sent_at": "2026-03-20T10:00:00Z",
        "source": "Invented for a test.",
        "release": {"version": "v2.0.0", "goal": "splits the work", "steps": ["REQ-1", "REQ-3"]},
        "way": {"goal": "Somebody else builds a robot with it, and can check how.",
                "first_proof": "our own robot crosses the room.", "to": "the robot",
                "steps": steps, "later": ["Across the yard", "Up the stairs"],
                "hold": {"step": "REQ-3", "why": "The two parts do not fit together yet.",
                         "points": ["app v2.0.0 isn't released."],
                         "said_by": "app", "said_at": "2026-03-19T08:00:00Z"}},
        "results": [
            // all green, on the board
            result("REQ-1", "TEST-SPLIT", 12, "drone board: X1", c, "pass"),
            // the furthest place is the board; the newest failure is not
            result("REQ-2", "TEST-TALK", 13, "practice board: P1", c, "pass"),
            result("REQ-2", "TEST-TALK-LONG", 18, "computer", c, "fail"),
            result("REQ-3", "TEST-BUILD", 14, "computer", c, "pass"),
            // no version, so no colour
            result("REQ-5a", "TEST-EDGE", 15, "emulator", "", "pass"),
        ],
        "files": [
            {"title": "Both wheels stop", "artifact": "TEST-SPLIT", "kind": "image",
             "sha256": HERE, "here": true, "limits": "No motor connected."},
            {"title": "A file that is gone", "artifact": "TEST-BUILD", "kind": "video",
             "sha256": GONE, "here": true, "limits": "Not a real robot."},
        ],
    });
    let tool = json!({
        "schema_version": 1, "project": "tool", "sent_at": "2026-03-20T09:00:00Z",
        "release": {"version": "v0.3.0", "goal": "tests each step", "steps": ["REQ-4", "REQ-6"]},
        "results": [result("REQ-6", "TEST-TURN", 17, "emulator", c, "pass")],
    });
    let reports: Vec<Report> = [app, tool]
        .into_iter()
        .map(|r| serde_json::from_value(r).unwrap())
        .collect();
    let now = "2026-03-20T12:00:00Z".parse().unwrap();
    view::page(&reports, &[], "", now, &|sha| sha == HERE) + "\n"
}

// rivet: verifies REQ-WAY-001
#[test]
fn the_browser_fixture_is_the_page_warte_renders_now() {
    let html = render();
    if std::env::var_os("UPDATE_FIXTURES").is_some() {
        std::fs::write(PATH, &html).unwrap();
        return;
    }
    let committed = std::fs::read_to_string(PATH)
        .expect("no fixture: UPDATE_FIXTURES=1 cargo test --test way_fixture");
    assert!(
        committed == html,
        "the fixture is stale: UPDATE_FIXTURES=1 cargo test --test way_fixture"
    );
}
