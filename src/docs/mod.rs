//! Embedded documentation — `warte docs <topic>` (like `varve docs`, `rivet docs`).

use std::collections::BTreeMap;

/// A documentation topic embedded at compile time.
struct Topic {
    name: &'static str,
    title: &'static str,
    content: &'static str,
}

/// All embedded topics, loaded via include_str! at compile time.
const TOPICS: &[Topic] = &[
    Topic {
        name: "architecture",
        title: "Architecture",
        content: include_str!("../../docs/topics/architecture.md"),
    },
    Topic {
        name: "agent-registration",
        title: "Agent registration",
        content: include_str!("../../docs/topics/agent-registration.md"),
    },
    Topic {
        name: "access-control",
        title: "Access control",
        content: include_str!("../../docs/topics/access-control.md"),
    },
    Topic {
        name: "deployment",
        title: "Deployment",
        content: include_str!("../../docs/topics/deployment.md"),
    },
    Topic {
        name: "security-model",
        title: "Security model",
        content: include_str!("../../docs/topics/security-model.md"),
    },
    Topic {
        name: "cli-reference",
        title: "CLI reference",
        content: include_str!("../../docs/topics/cli-reference.md"),
    },
    Topic {
        name: "api-reference",
        title: "API reference",
        content: include_str!("../../docs/topics/api-reference.md"),
    },
    Topic {
        name: "migration",
        title: "Migration guide",
        content: include_str!("../../docs/topics/migration.md"),
    },
    Topic {
        name: "architecture-view",
        title: "Architecture view: contract architecture.v1",
        content: include_str!("../../docs/topics/architecture-view.md"),
    },
    Topic {
        name: "alert-triage",
        title: "Alert triage: contract warte.alert-triage.v1",
        content: include_str!("../../docs/topics/alert-triage.md"),
    },
    Topic {
        name: "adversarial-lanes",
        title: "Adversarial review lanes: contract warte.lanes.v1",
        content: include_str!("../../docs/topics/adversarial-lanes.md"),
    },
    Topic {
        name: "ground-station",
        title: "Ground station (absorbed hub)",
        content: include_str!("../../docs/topics/ground-station.md"),
    },
    Topic {
        name: "job-state",
        title: "Contract: job state files and the expected-jobs manifest",
        content: include_str!("../../docs/topics/job-state.md"),
    },
    Topic {
        name: "nav",
        title: "Contract: nav v2, the home link and app switcher",
        content: include_str!("../../docs/topics/nav.md"),
    },
    Topic {
        name: "news",
        title: "Contract: news v1, release notes from public feeds",
        content: include_str!("../../docs/topics/news.md"),
    },
    Topic {
        name: "sessions",
        title: "Contract: sessions v1, the agent session list",
        content: include_str!("../../docs/topics/sessions.md"),
    },
    Topic {
        name: "ci-red",
        title: "Contract: ci-red v1, red runs routed to the repository's agent",
        content: include_str!("../../docs/topics/ci-red.md"),
    },
    Topic {
        name: "owner-actions",
        title: "Contract: owner-action v1, what only the owner can do",
        content: include_str!("../../docs/topics/owner-actions.md"),
    },
    Topic {
        name: "lifecycle",
        title: "Contract: lifecycle v1, starting and keeping agent sessions",
        content: include_str!("../../docs/topics/lifecycle.md"),
    },
    Topic {
        name: "disk-hygiene",
        title: "Contract: disk-hygiene v1, what a cleanup may remove",
        content: include_str!("../../docs/topics/disk-hygiene.md"),
    },
    Topic {
        name: "costs-schema",
        title: "Costs report schema (1 and 2)",
        content: include_str!("../../docs/topics/costs-schema.md"),
    },
    Topic {
        name: "operator",
        title: "Running warte: the operator's duties",
        content: include_str!("../../docs/topics/operator.md"),
    },
    Topic {
        name: "github-tokens",
        title: "Per-agent GitHub tokens from a GitHub App",
        content: include_str!("../../docs/topics/github-tokens.md"),
    },
    Topic {
        name: "workflow-changes",
        title: "Workflow changes approved in warte",
        content: include_str!("../../docs/topics/workflow-changes.md"),
    },
    Topic {
        name: "ci-agent",
        title: "warte ci-agent: the fleet agent on a CI host",
        content: include_str!("../../docs/topics/ci-agent.md"),
    },
    Topic {
        name: "probe-privileged",
        title: "Privileged collector (SMART for the probe)",
        content: include_str!("../../docs/topics/probe-privileged.md"),
    },
];

/// Get all topics as a sorted map.
fn topics() -> BTreeMap<&'static str, &'static Topic> {
    TOPICS.iter().map(|t| (t.name, t)).collect()
}

/// List all available topics.
pub fn list_topics() -> Vec<(&'static str, &'static str)> {
    topics()
        .iter()
        .map(|(name, topic)| (*name, topic.title))
        .collect()
}

/// Get a topic by name. Returns None if not found.
pub fn get_topic(name: &str) -> Option<&'static str> {
    topics().get(name).map(|t| t.content)
}

/// Print the topic list (for `warte docs`).
pub fn print_topic_list() {
    println!("warte docs — embedded documentation\n");
    println!("Usage: warte docs <topic>\n");
    println!("Topics:");
    for (name, title) in list_topics() {
        println!("  {:<24} {}", name, title);
    }
    println!("\nChecks:");
    println!("  check --coverage    Assert every subcommand is documented");
}

/// Print a single topic (for `warte docs <topic>`).
pub fn print_topic(name: &str) -> bool {
    match get_topic(name) {
        Some(content) => {
            println!("{}", content);
            true
        }
        None => {
            eprintln!("unknown topic: '{}'", name);
            eprintln!("run `warte docs` to list available topics");
            false
        }
    }
}

/// Check documentation coverage — assert every CLI subcommand has a topic.
/// Returns the list of undocumented subcommands.
pub fn check_coverage() -> Vec<String> {
    // Every subcommand the CLI actually has, read from clap, so a new command
    // cannot be added without being documented.
    use clap::CommandFactory;
    let cli = crate::cli::Cli::command();
    let expected_docs: Vec<String> = cli
        .get_subcommands()
        .map(|c| c.get_name().to_string())
        .filter(|n| n != "help")
        .collect();

    // Topics that exist (broader than subcommands — includes architecture, security, etc.)
    let documented: Vec<&str> = list_topics().iter().map(|(name, _)| *name).collect();

    // For coverage, we check that key areas are documented
    let required_topics = [
        "architecture",
        "agent-registration",
        "access-control",
        "deployment",
        "security-model",
        "cli-reference",
        "api-reference",
        "migration",
        "ground-station",
    ];

    let mut missing = Vec::new();
    for topic in required_topics {
        if !documented.contains(&topic) {
            missing.push(topic.to_string());
        }
    }

    // Also check that each subcommand is mentioned in the CLI reference
    let cli_ref = get_topic("cli-reference").unwrap_or("");
    for cmd in &expected_docs {
        if !cli_ref.contains(cmd.as_str()) {
            missing.push(cmd.clone());
        }
    }

    missing
}

/// Run the docs check (for `warte docs check --coverage`).
pub fn run_check() -> bool {
    let missing = check_coverage();
    if missing.is_empty() {
        println!("docs coverage: OK — all topics documented");
        true
    } else {
        eprintln!("docs coverage: MISSING topics:");
        for topic in &missing {
            eprintln!("  - {}", topic);
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_all_topics_load() {
        for (name, _) in list_topics() {
            assert!(get_topic(name).is_some(), "topic '{}' should load", name);
        }
    }

    #[test]
    fn test_coverage_passes() {
        let missing = check_coverage();
        assert!(missing.is_empty(), "missing docs: {:?}", missing);
    }

    #[test]
    fn test_unknown_topic() {
        assert!(get_topic("nonexistent").is_none());
    }

    // rivet: verifies REQ-COSTS-002
    #[test]
    fn the_costs_schema_doc_states_the_rules_the_code_checks() {
        let d = include_str!("../../docs/topics/costs-schema.md");
        // the extractor reads the doc, warte the constants: they must agree
        assert!(
            d.contains(crate::costs::DENIAL_PATTERN),
            "denial pattern drifted"
        );
        assert!(d.contains(&format!(
            "runs of {} or more failed results",
            crate::costs::STREAK
        )));
        assert!(d.contains(&format!("at most {}", crate::costs::MAX_WEEKS)));
    }

    // rivet: verifies REQ-DOCS-010
    #[test]
    fn enterprise_notes_cover_ghe_musl_and_the_probe_routes_auth_leaves_open() {
        let d = include_str!("../../docs/topics/deployment.md");
        let notes = &d[d.find("## Enterprise deployment notes").expect("section")..];
        assert!(notes.contains("api_url = \"https://api.<tenant>.ghe.com\""));
        assert!(notes.contains("ca_bundle = "));
        assert!(notes.contains("--target x86_64-unknown-linux-musl"));
        assert!(notes.contains("basic_auth @guarded"));
        // the Caddy example leaves open exactly what the server exempts
        let caddy = &notes[notes.find("```caddyfile").unwrap()..];
        let caddy = &caddy[..caddy[3..].find("```").unwrap()];
        let line = caddy
            .lines()
            .find(|l| l.trim_start().starts_with("path "))
            .unwrap();
        let mut documented: Vec<&str> = line.split_whitespace().skip(1).collect();
        let mut exempt = crate::auth::PROBE_OPEN_PATHS.to_vec();
        documented.sort();
        exempt.sort();
        assert_eq!(documented, exempt);
    }
}
