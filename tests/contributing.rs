//! What people and agents read before they contribute or act: the contributor
//! files, one page of the docs, and the help texts of the agent commands.

use std::process::Command;

fn read(p: &str) -> String {
    std::fs::read_to_string(format!("{}/{p}", env!("CARGO_MANIFEST_DIR")))
        .unwrap_or_else(|e| panic!("{p}: {e}"))
}

// rivet: verifies REQ-CONTRIB-001
#[test]
fn contributor_files_exist_and_name_the_gates_ci_runs() {
    let guide = read("CONTRIBUTING.md");
    let pr = read(".github/PULL_REQUEST_TEMPLATE.md");
    let ci = read(".github/workflows/ci.yml");
    for gate in [
        "cargo fmt --check",
        "cargo clippy --locked --workspace --all-targets -- -D warnings",
        "cargo test --locked --workspace",
        "rivet validate",
    ] {
        assert!(ci.contains(gate), "CI no longer runs {gate}");
        assert!(guide.contains(gate), "CONTRIBUTING.md: {gate}");
        assert!(pr.contains(gate), "the pull request template: {gate}");
    }
    assert!(pr.contains("## Checks") && pr.contains("## Traceability"));
    assert!(guide.contains("git commit -S") && guide.contains("rivet: verifies"));
    for f in ["bug", "feature"] {
        let form = read(&format!(".github/ISSUE_TEMPLATE/{f}.yml"));
        let v: serde_yaml::Value = serde_yaml::from_str(&form).unwrap();
        for key in ["name", "description", "body"] {
            assert!(!v[key].is_null(), "{f}.yml: {key}");
        }
    }
}

// rivet: verifies REQ-WFPUSH-001
#[test]
fn the_docs_say_how_to_take_over_an_existing_pull_request() {
    let page = read("docs/topics/workflow-changes.md");
    let (_, s) = page
        .split_once("## Taking over an existing pull request\n")
        .expect("the section");
    let s = s.split("\n## ").next().unwrap();
    for part in [
        "Rebase",
        "warte agent workflow-change submit",
        "agent-wf/<id>",
        "Close the original",
    ] {
        assert!(s.contains(part), "{part}");
    }
}

// rivet: verifies REQ-GHTOKEN-009
#[test]
fn each_agent_command_has_a_help_text_of_its_own() {
    let help = |args: &[&str]| {
        let o = Command::new(env!("CARGO_BIN_EXE_warte"))
            .args(args)
            .output()
            .unwrap();
        assert!(o.status.success(), "{args:?}");
        String::from_utf8(o.stdout).unwrap()
    };
    let about = |args: &[&str]| help(args).lines().next().unwrap_or_default().to_string();
    let wf = about(&["agent", "workflow-change", "--help"]);
    assert!(wf.starts_with("Submit or list workflow changes"), "{wf}");
    let rerun = about(&["agent", "rerun", "--help"]);
    assert!(rerun.starts_with("Ask warte to re-run"), "{rerun}");
    // every command has a text, and no two share one
    let list = help(&["agent", "--help"]);
    let commands = list.split("Commands:").nth(1).unwrap();
    let mut texts = std::collections::BTreeMap::new();
    for l in commands
        .lines()
        .skip(1)
        .take_while(|l| !l.trim().is_empty())
    {
        let Some((cmd, text)) = l.trim().split_once("  ") else {
            // a long text wraps: its next line has no command
            assert!(l.starts_with("      "), "a command without a text: {l}");
            continue;
        };
        if l.starts_with("   ") || cmd == "help" {
            continue;
        }
        let other = texts.insert(text.trim().to_string(), cmd.to_string());
        assert!(other.is_none(), "{cmd} and {other:?} share a text: {text}");
    }
    assert!(texts.len() > 5, "{texts:?}");
    // these two once showed each other's; each text stands beside its command
    for (cmd, text) in [
        ("workflow-change", "Submit or list workflow changes"),
        ("rerun", "Ask warte to re-run"),
    ] {
        assert_eq!(list.matches(text).count(), 1, "{text}\n{list}");
        let line = list.lines().find(|l| l.contains(text)).unwrap();
        assert!(line.trim_start().starts_with(cmd), "{line}");
    }
}
