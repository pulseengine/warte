//! The adversarial lanes in the owner's views (REQ-LANE-006): findings that
//! need someone in My actions, and per repository what the lanes cost and
//! found in the Costs view.

use super::store::Finding;
use crate::owneractions::priority::{age, Chore, LaneChore, Prio};

/// One repository's lanes, for the Costs view.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepoStats {
    pub repo: String,
    /// Lanes that ran: ended done, capped or read-only.
    pub lanes: i64,
    /// Tokens the lanes reported.
    pub tokens: i64,
    /// Findings accepted (and not rejected since).
    pub accepted: i64,
    /// Times a fixed finding was found again or its test was not red then green.
    pub reopened: i64,
    pub streak: u32,
}

/// Tokens per accepted finding, or why there is no number yet.
pub fn tokens_per_accepted(tokens: i64, accepted: i64) -> String {
    if accepted <= 0 {
        "no accepted finding yet".into()
    } else {
        group(tokens / accepted)
    }
}

/// The cadence a clean streak gives, in words.
pub fn cadence(streak: u32) -> &'static str {
    match super::every_nth(streak) {
        1 => "every candidate",
        2 => "every 2nd candidate",
        _ => "every 4th candidate",
    }
}

/// 1234567 as "1,234,567".
fn group(n: i64) -> String {
    let s = n.unsigned_abs().to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    if n < 0 {
        format!("-{out}")
    } else {
        out
    }
}

/// The Costs view's section on the lanes: one row per repository.
pub fn costs(stats: &[RepoStats]) -> String {
    let esc = crate::dashboard::fleet::esc;
    if stats.is_empty() {
        return r#"<div class="overview" id="lane-costs"><h2>Adversarial lanes</h2><p class="empty">No lane has run yet.</p></div>"#.into();
    }
    let rows: String = stats
        .iter()
        .map(|s| {
            format!(
                r#"<tr><td>{}</td><td class="n">{}</td><td class="n">{}</td><td class="n">{}</td><td class="n">{}</td><td class="n">{}</td><td>{}</td><td class="n">{}</td></tr>"#,
                esc(&s.repo),
                s.lanes,
                s.accepted,
                group(s.tokens),
                esc(&tokens_per_accepted(s.tokens, s.accepted)),
                s.streak,
                cadence(s.streak),
                s.reopened,
            )
        })
        .collect();
    format!(
        r#"<div class="overview" id="lane-costs"><h2>Adversarial lanes</h2><p class="dim">Tokens as the lanes reported them. A lane runs on every candidate until 3 clean lanes in a row, then on every 2nd, after 6 on every 4th.</p><table><thead><tr><th>Repository</th><th class="n">Lanes run</th><th class="n">Accepted findings</th><th class="n">Tokens</th><th class="n">Tokens per accepted finding</th><th class="n">Clean streak</th><th>Cadence</th><th class="n">Reopened after fixed</th></tr></thead><tbody>{rows}</tbody></table></div>"#
    )
}

/// The findings that need someone, as My actions chores: an open finding to
/// accept or reject (P2, a decision), and an accepted finding that holds a
/// release (P1, with red main: it blocks a tag). A confidential finding shows
/// no text there; the owner reads it in `GET /api/lanes`.
pub fn chores(findings: &[Finding], now: i64) -> Vec<Chore> {
    let at = |t: i64| {
        chrono::DateTime::from_timestamp(t, 0)
            .unwrap_or_default()
            .to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
    };
    let mut out = vec![];
    for f in findings {
        let what = if f.confidential {
            format!(
                "{} confidential finding; its text is shown only to you in GET /api/lanes and to the repository's session",
                f.severity
            )
        } else {
            format!("{} {}: {}", f.severity, f.class, f.summary)
        };
        let (title, why, unblocks, rank, reason, since, actions) = match f.status.as_str() {
            "open" => (
                format!("accept or reject adversarial finding {} on {}", f.id, f.repo),
                what,
                "the finding is decided: accepted ones are fixed, rejected ones count as noise",
                2,
                format!(
                    "P2: a finding to decide, reported {}",
                    age(&at(f.created_at), now)
                ),
                f.created_at,
                vec!["accept", "reject"],
            ),
            "accepted" if f.blocking => (
                format!("fix or close adversarial finding {} on {}", f.id, f.repo),
                format!(
                    "{what}; the repository's session marks it fixed with evidence (warte agent findings fixed)"
                ),
                "releases of the repository: kind=release admission holds until it is fixed or closed",
                1,
                format!(
                    "P1: holds releases of {} (blocks a tag), accepted {}",
                    f.repo,
                    age(&at(f.accepted_at.unwrap_or(f.created_at)), now)
                ),
                f.accepted_at.unwrap_or(f.created_at),
                vec!["close"],
            ),
            _ => continue,
        };
        out.push(Chore {
            id: None,
            machine: "any".into(),
            title,
            why,
            unblocks: Some(unblocks.into()),
            reversible: false,
            undo_said: Some(false),
            command: None,
            url: None,
            from: "warte".into(),
            posted_by: None,
            at: at(since),
            prio: Prio {
                rank,
                reason,
                waiting: 0,
            },
            red: vec![],
            stale: false,
            done_when: None,
            computer: false,
            key: Some(format!("lane-finding:{}", f.id)),
            lane: Some(LaneChore {
                finding: f.id,
                actions,
            }),
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn finding(
        id: i64,
        status: &str,
        severity: &str,
        confidential: bool,
        blocking: bool,
    ) -> Finding {
        Finding {
            id,
            lane_id: 1,
            repo: "example-org/tool".into(),
            severity: severity.into(),
            class: "memory".into(),
            summary: "planted-text".into(),
            repro: "planted-repro".into(),
            confidential,
            status: status.into(),
            created_at: 1_000,
            accepted_at: (status != "open").then_some(2_000),
            fix_commit: None,
            fix_test: None,
            red_run: None,
            green_run: None,
            fixed_at: None,
            reopened: 0,
            blocking,
        }
    }

    // rivet: verifies REQ-LANE-006
    #[test]
    fn open_findings_are_p2_blocking_ones_p1_and_confidential_text_stays_out() {
        let fs = vec![
            finding(1, "open", "low", false, false),
            finding(2, "accepted", "high", true, true),
            // accepted but in the shadow (not blocking), fixed, rejected: nothing
            finding(3, "accepted", "high", false, false),
            finding(4, "fixed", "high", false, false),
            finding(5, "rejected", "high", false, false),
        ];
        let c = chores(&fs, 10_000);
        assert_eq!(c.len(), 2);
        assert_eq!((c[0].prio.rank, c[1].prio.rank), (2, 1));
        assert_eq!(c[0].lane.as_ref().unwrap().actions, ["accept", "reject"]);
        assert_eq!(c[1].lane.as_ref().unwrap().actions, ["close"]);
        assert!(c[0].why.contains("planted-text"));
        assert!(c[1].prio.reason.starts_with("P1: holds releases"));
        let all = serde_json::to_string(&c).unwrap();
        assert!(!all.contains("planted-repro"));
        assert!(!format!("{:?}", c[1]).contains("planted-text"));
    }

    // rivet: verifies REQ-LANE-006
    #[test]
    fn tokens_per_accepted_finding_and_the_cadence_in_words() {
        assert_eq!(tokens_per_accepted(1_200_000, 0), "no accepted finding yet");
        assert_eq!(tokens_per_accepted(1_200_000, 3), "400,000");
        assert_eq!(cadence(0), "every candidate");
        assert_eq!(cadence(3), "every 2nd candidate");
        assert_eq!(cadence(6), "every 4th candidate");
        let html = costs(&[RepoStats {
            repo: "example-org/tool".into(),
            lanes: 7,
            tokens: 2_100_000,
            accepted: 0,
            reopened: 1,
            streak: 4,
        }]);
        for want in [
            "example-org/tool",
            ">7<",
            "2,100,000",
            "no accepted finding yet",
            "every 2nd candidate",
            ">1<",
        ] {
            assert!(html.contains(want), "{want}: {html}");
        }
        assert!(costs(&[]).contains("No lane has run yet"));
    }
}
