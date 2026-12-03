//! temper's compliance report, `temper-report.v1` (REQ-TEMPER-002).
//!
//! temper (the GitHub App on its own host) writes this file; that host's
//! enrolled probe sends it, signed, to the ground station. No free text: every
//! string is an enum, an identifier, an RFC 3339 time or hex, and anything
//! else rejects the whole report. warte's read API is unauthenticated (#46),
//! so nothing a repo author controls may pass through as prose.

use serde::{Deserialize, Serialize};

pub const SCHEMA: &str = "temper-report.v1";
/// Upper bounds temper's writer also enforces; beyond them the whole report
/// is rejected and nothing is stored.
pub const MAX_BYTES: usize = 1 << 20;
pub const MAX_REPOS: usize = 500;
pub const MAX_CHECKS: usize = 40;

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Report {
    pub schema: String,
    pub generated_at: String,
    pub temper: TemperBuild,
    pub org: String,
    pub source: Source,
    pub summary: Summary,
    pub repos: Vec<Repo>,
    pub org_checks: Vec<Check>,
    pub reviews: Reviews,
    pub tasks: Tasks,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct TemperBuild {
    pub version: String,
    pub commit: String,
    pub config_sha256: String,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Source {
    pub trigger: Trigger,
    pub last_sweep_at: Option<String>,
    pub api: Api,
}

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Trigger {
    Webhook,
    Sweep,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Api {
    pub calls_last_hour: u64,
    pub remaining: u64,
    pub limit: u64,
    pub reset_at: String,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Summary {
    pub repos: u64,
    pub compliant: u64,
    pub noncompliant: u64,
    pub unknown: u64,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Repo {
    pub name: String,
    pub checked_at: String,
    pub default_branch: String,
    pub checks: Vec<Check>,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Check {
    pub id: CheckId,
    /// `None` when `code` is `unknown` or `error_*`.
    pub ok: Option<bool>,
    pub severity: Severity,
    pub code: Code,
}

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum CheckId {
    #[serde(rename = "protection.present")]
    ProtectionPresent,
    #[serde(rename = "protection.enforce_admins")]
    ProtectionEnforceAdmins,
    #[serde(rename = "protection.required_reviews")]
    ProtectionRequiredReviews,
    #[serde(rename = "protection.required_checks")]
    ProtectionRequiredChecks,
    #[serde(rename = "protection.signed_commits")]
    ProtectionSignedCommits,
    #[serde(rename = "protection.linear_history")]
    ProtectionLinearHistory,
    #[serde(rename = "ruleset.tag_v")]
    RulesetTagV,
    #[serde(rename = "merge.settings")]
    MergeSettings,
    #[serde(rename = "merge.auto_merge")]
    MergeAutoMerge,
    #[serde(rename = "merge.relaxation_open")]
    MergeRelaxationOpen,
    #[serde(rename = "dependabot.config")]
    DependabotConfig,
    #[serde(rename = "dependabot.config_valid")]
    DependabotConfigValid,
    #[serde(rename = "labels.synced")]
    LabelsSynced,
    #[serde(rename = "templates.present")]
    TemplatesPresent,
    #[serde(rename = "codeowners.present")]
    CodeownersPresent,
    #[serde(rename = "secret_scanning")]
    SecretScanning,
    #[serde(rename = "standards.drift")]
    StandardsDrift,
    /// Shared README blocks in sync (temper#128, warte 1.6.53).
    #[serde(rename = "readme.shared_blocks")]
    ReadmeSharedBlocks,
    /// .github/required-contexts.txt against live protection, classic contexts
    /// plus ruleset required checks (temper, warte 1.6.56).
    #[serde(rename = "protection.required_contexts_mirror")]
    ProtectionRequiredContextsMirror,
    /// Workflow concurrency: superseded PR runs cancel, main and release runs
    /// never do (temper, warte 1.6.60).
    #[serde(rename = "ci.concurrency")]
    CiConcurrency,
    /// Workflow actions pinned as the org standard asks (temper, warte 1.6.64).
    #[serde(rename = "actions.pinned")]
    ActionsPinned,
    /// A required workflow that scans for private hostnames, the org rollout
    /// (temper#151, warte 1.6.68).
    #[serde(rename = "workflow.hostname_scan")]
    WorkflowHostnameScan,
    /// CODEOWNERS review required on the default branch (temper, warte 1.6.70).
    #[serde(rename = "protection.code_owner_review")]
    ProtectionCodeOwnerReview,
    /// Approval of the most recent push required (temper, warte 1.6.70).
    #[serde(rename = "protection.last_push_approval")]
    ProtectionLastPushApproval,
    /// Required status checks bound to the app that must report them (temper,
    /// warte 1.6.70).
    #[serde(rename = "protection.check_source_pinned")]
    ProtectionCheckSourcePinned,
    /// Who can bypass the default branch's rules (temper, warte 1.6.70).
    #[serde(rename = "protection.bypass_actors")]
    ProtectionBypassActors,
    /// Whether Actions may approve pull requests, per repository (temper,
    /// warte 1.6.70).
    #[serde(rename = "actions.pr_approval")]
    ActionsPrApproval,
    /// Publishing secrets live in a release environment limited to main and v*
    /// tags (temper, warte 1.6.70).
    #[serde(rename = "secrets.environment_scoped")]
    SecretsEnvironmentScoped,
    /// No organisation secret visible to every repository (temper, warte
    /// 1.6.70). Organisation-wide: in `org_checks` only.
    #[serde(rename = "org.secrets_visibility")]
    OrgSecretsVisibility,
    /// Self-hosted runner groups limited to selected repositories and
    /// workflows (temper, warte 1.6.70). In `org_checks` only.
    #[serde(rename = "org.runner_groups")]
    OrgRunnerGroups,
    /// Whether Actions may approve pull requests, for the organisation
    /// (temper, warte 1.6.70). In `org_checks` only.
    #[serde(rename = "org.actions_pr_approval")]
    OrgActionsPrApproval,
}

impl CheckId {
    /// The id as temper writes it.
    pub fn as_str(&self) -> String {
        serde_json::to_value(self)
            .ok()
            .and_then(|v| v.as_str().map(String::from))
            .unwrap_or_default()
    }

    /// The codes temper emits for this id, where warte holds the exact list
    /// (the nine ids of warte 1.6.70, as temper specified them); None: any code.
    pub fn codes(&self) -> Option<&'static [Code]> {
        use Code::*;
        Some(match self {
            CheckId::ProtectionCodeOwnerReview => {
                &[Ok, Missing, WeakerThanStandard, ErrorApi, ErrorPermission]
            }
            CheckId::ProtectionLastPushApproval => &[Ok, Missing, ErrorApi, ErrorPermission],
            CheckId::ProtectionCheckSourcePinned => &[
                Ok,
                WeakerThanStandard,
                Missing,
                NotApplicable,
                ErrorApi,
                ErrorPermission,
            ],
            CheckId::ProtectionBypassActors
            | CheckId::ActionsPrApproval
            | CheckId::OrgActionsPrApproval => &[Ok, WeakerThanStandard, ErrorApi, ErrorPermission],
            CheckId::SecretsEnvironmentScoped => &[
                Ok,
                Missing,
                WeakerThanStandard,
                NotApplicable,
                ErrorApi,
                ErrorPermission,
            ],
            CheckId::OrgSecretsVisibility | CheckId::OrgRunnerGroups => &[
                Ok,
                WeakerThanStandard,
                NotApplicable,
                ErrorApi,
                ErrorPermission,
            ],
            _ => return None,
        })
    }

    /// An organisation-wide check: carried in `org_checks`, never on a repository.
    pub fn org_only(&self) -> bool {
        matches!(
            self,
            CheckId::OrgSecretsVisibility
                | CheckId::OrgRunnerGroups
                | CheckId::OrgActionsPrApproval
        )
    }
}

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    Critical,
    High,
    Medium,
    Low,
    Info,
}

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Code {
    Ok,
    Missing,
    WeakerThanStandard,
    StricterThanStandard,
    DivergentDeclared,
    DivergentUndeclared,
    /// The mirror file names a context protection does not require.
    DriftFileOnly,
    /// Protection requires a context the mirror file does not name.
    DriftProtectionOnly,
    /// Both drifts at once.
    DriftBoth,
    /// ci.concurrency: a pull_request workflow without ref-scoped concurrency
    /// that cancels superseded runs.
    PrNotCancelled,
    /// ci.concurrency: cancel-in-progress is literally true on a workflow that
    /// also runs on push to the default branch or on merge_group.
    MainCancellable,
    /// ci.concurrency: a tag, release or release-dispatch workflow can be cancelled.
    ReleaseCancellable,
    /// ci.concurrency: a workflow file does not parse, and no finding applies.
    ErrorParse,
    NotApplicable,
    ErrorApi,
    ErrorPermission,
    Unknown,
}

impl Code {
    pub fn as_str(&self) -> String {
        serde_json::to_value(self)
            .ok()
            .and_then(|v| v.as_str().map(String::from))
            .unwrap_or_default()
    }
    fn undecided(&self) -> bool {
        matches!(self, Code::Unknown | Code::ErrorApi | Code::ErrorPermission)
    }
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Reviews {
    pub window_days: u64,
    pub posted: u64,
    pub suppressed_no_findings: u64,
    pub findings: u64,
    pub dropped_unquoted: u64,
    pub rivet_oracle_runs: u64,
    pub errors: u64,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Tasks {
    pub pending: u64,
    pub in_progress: u64,
    pub failed: u64,
    pub oldest_pending_age_s: u64,
    pub stale_in_progress: u64,
}

fn ident(s: &str) -> bool {
    (1..=100).contains(&s.len())
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}

fn hex(s: &str, n: usize) -> bool {
    s.len() == n && s.bytes().all(|b| b.is_ascii_hexdigit())
}

/// RFC 3339 → unix seconds.
pub fn time(s: &str) -> Option<i64> {
    chrono::DateTime::parse_from_rfc3339(s)
        .ok()
        .map(|t| t.timestamp())
}

fn semver(s: &str) -> bool {
    let core = s.split(['-', '+']).next().unwrap_or("");
    s.len() <= 64
        && core.split('.').count() == 3
        && core
            .split('.')
            .all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b".-+".contains(&b))
}

/// Parse and check a report. The reason names only where and what kind of
/// error, never the input (it may be shown on an unauthenticated page).
pub fn parse(body: &[u8]) -> Result<Report, String> {
    if body.len() > MAX_BYTES {
        return Err(format!("larger than {MAX_BYTES} bytes"));
    }
    let r: Report = serde_json::from_slice(body).map_err(|e| {
        format!(
            "not a {SCHEMA} report ({:?} error at line {} column {})",
            e.classify(),
            e.line(),
            e.column()
        )
    })?;
    r.validate()?;
    Ok(r)
}

impl Report {
    pub fn validate(&self) -> Result<(), String> {
        let bad = |what: &str| Err(format!("invalid {what}"));
        if self.schema != SCHEMA {
            return bad("schema");
        }
        if time(&self.generated_at).is_none() {
            return bad("generated_at");
        }
        if !semver(&self.temper.version) {
            return bad("temper.version");
        }
        if !hex(&self.temper.commit, 40) {
            return bad("temper.commit");
        }
        if !hex(&self.temper.config_sha256, 64) {
            return bad("temper.config_sha256");
        }
        if !ident(&self.org) {
            return bad("org");
        }
        if let Some(t) = &self.source.last_sweep_at {
            if time(t).is_none() {
                return bad("source.last_sweep_at");
            }
        }
        if time(&self.source.api.reset_at).is_none() {
            return bad("source.api.reset_at");
        }
        if self.repos.len() > MAX_REPOS {
            return bad("repos (too many)");
        }
        if self.org_checks.len() > MAX_CHECKS {
            return bad("org_checks (too many)");
        }
        let check = |c: &Check| {
            // `ok` is null exactly when the result is undecided
            c.ok.is_none() == c.code.undecided()
        };
        if !self.org_checks.iter().all(check) {
            return bad("org_checks (ok does not match code)");
        }
        // the nine ids of 1.6.70 carry only the codes temper listed for them
        let known = |c: &Check| c.id.codes().is_none_or(|cs| cs.contains(&c.code));
        if !self.org_checks.iter().all(known) {
            return bad("org_checks (a code its id does not use)");
        }
        for (i, r) in self.repos.iter().enumerate() {
            if !ident(&r.name) || !ident(&r.default_branch) || time(&r.checked_at).is_none() {
                return Err(format!("invalid repos[{i}]"));
            }
            if r.checks.len() > MAX_CHECKS {
                return Err(format!("invalid repos[{i}].checks (too many)"));
            }
            if !r.checks.iter().all(check) {
                return Err(format!(
                    "invalid repos[{i}].checks (ok does not match code)"
                ));
            }
            if !r.checks.iter().all(known) {
                return Err(format!(
                    "invalid repos[{i}].checks (a code its id does not use)"
                ));
            }
            if r.checks.iter().any(|c| c.id.org_only()) {
                return Err(format!(
                    "invalid repos[{i}].checks (an organisation check on a repository)"
                ));
            }
        }
        Ok(())
    }

    /// Failed checks across repos and the org, worst first.
    pub fn failures(&self) -> Vec<(&str, &Check)> {
        let mut v: Vec<(&str, &Check)> = self
            .org_checks
            .iter()
            .map(|c| (self.org.as_str(), c))
            .chain(
                self.repos
                    .iter()
                    .flat_map(|r| r.checks.iter().map(move |c| (r.name.as_str(), c))),
            )
            .filter(|(_, c)| c.ok == Some(false))
            .collect();
        v.sort_by(|a, b| (a.1.severity, a.0, a.1.id).cmp(&(b.1.severity, b.0, b.1.id)));
        v
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// A valid report, as temper's draft schema describes it.
    pub fn sample() -> serde_json::Value {
        serde_json::json!({
            "schema": "temper-report.v1",
            "generated_at": "2026-11-04T06:00:00Z",
            "temper": {"version": "2.4.0", "commit": "a".repeat(40), "config_sha256": "b".repeat(64)},
            "org": "pulseengine",
            "source": {"trigger": "webhook", "last_sweep_at": "2026-11-04T01:00:00Z",
                       "api": {"calls_last_hour": 12, "remaining": 4980, "limit": 5000, "reset_at": "2026-11-04T07:00:00Z"}},
            "summary": {"repos": 2, "compliant": 1, "noncompliant": 1, "unknown": 0},
            "repos": [
                {"name": "warte", "checked_at": "2026-11-04T05:59:00Z", "default_branch": "main",
                 "checks": [{"id": "protection.present", "ok": true, "severity": "critical", "code": "ok"}]},
                {"name": "spar", "checked_at": "2026-11-04T05:00:00Z", "default_branch": "main",
                 "checks": [
                    {"id": "protection.signed_commits", "ok": false, "severity": "high", "code": "missing"},
                    {"id": "dependabot.config", "ok": null, "severity": "medium", "code": "error_permission"}
                 ]}
            ],
            "org_checks": [{"id": "standards.drift", "ok": false, "severity": "medium", "code": "divergent_undeclared"}],
            "reviews": {"window_days": 7, "posted": 3, "suppressed_no_findings": 5, "findings": 4,
                        "dropped_unquoted": 1, "rivet_oracle_runs": 2, "errors": 0},
            "tasks": {"pending": 0, "in_progress": 0, "failed": 1, "oldest_pending_age_s": 0, "stale_in_progress": 0}
        })
    }

    fn try_with(f: impl FnOnce(&mut serde_json::Value)) -> Result<Report, String> {
        let mut v = sample();
        f(&mut v);
        parse(&serde_json::to_vec(&v).unwrap())
    }

    // rivet: verifies REQ-TEMPER-002
    #[test]
    fn the_draft_report_parses_and_failures_come_worst_first() {
        let r = parse(&serde_json::to_vec(&sample()).unwrap()).unwrap();
        let f = r.failures();
        assert_eq!(f.len(), 2, "an undecided check is not a failure");
        assert_eq!(
            (f[0].0, f[0].1.id.as_str().as_str()),
            ("spar", "protection.signed_commits")
        );
        assert_eq!(f[1].1.code.as_str(), "divergent_undeclared");
    }

    // rivet: verifies REQ-TEMPER-002
    #[test]
    fn the_contexts_mirror_check_is_accepted_with_its_codes() {
        for (ok, code) in [
            (Some(true), "ok"),
            (Some(true), "not_applicable"),
            (Some(false), "drift_file_only"),
            (Some(false), "drift_protection_only"),
            (Some(false), "drift_both"),
            (None, "error_permission"),
            (None, "error_api"),
        ] {
            let mut v = sample();
            v["repos"][0]["checks"][0] = serde_json::json!(
                {"id": "protection.required_contexts_mirror", "ok": ok, "severity": "medium", "code": code}
            );
            let r =
                parse(&serde_json::to_vec(&v).unwrap()).unwrap_or_else(|e| panic!("{code}: {e}"));
            assert_eq!(
                r.repos[0].checks[0].id.as_str(),
                "protection.required_contexts_mirror"
            );
            assert_eq!(r.repos[0].checks[0].code.as_str(), code);
        }
        // a drift is decided: ok null is refused; the shape stays closed
        let mut v = sample();
        v["repos"][0]["checks"][0] = serde_json::json!({"id": "protection.required_contexts_mirror", "ok": null, "severity": "medium", "code": "drift_both"});
        assert!(parse(&serde_json::to_vec(&v).unwrap()).is_err());
        v["repos"][0]["checks"][0] = serde_json::json!({"id": "protection.required_contexts_mirror", "ok": false, "severity": "medium", "code": "drift"});
        assert!(parse(&serde_json::to_vec(&v).unwrap()).is_err());
        v["repos"][0]["checks"][0] = serde_json::json!({"id": "protection.required_contexts_mirror", "ok": false, "severity": "medium", "code": "drift_both", "contexts": ["Build"]});
        assert!(parse(&serde_json::to_vec(&v).unwrap()).is_err());
    }

    // rivet: verifies REQ-TEMPER-002
    #[test]
    fn the_ci_concurrency_check_is_accepted_with_its_codes() {
        for (ok, code) in [
            (Some(true), "ok"),
            (Some(true), "not_applicable"),
            (Some(false), "pr_not_cancelled"),
            (Some(false), "main_cancellable"),
            (Some(false), "release_cancellable"),
            (Some(false), "error_parse"),
            (None, "error_permission"),
            (None, "error_api"),
        ] {
            let mut v = sample();
            v["repos"][0]["checks"][0] = serde_json::json!(
                {"id": "ci.concurrency", "ok": ok, "severity": "medium", "code": code}
            );
            let r =
                parse(&serde_json::to_vec(&v).unwrap()).unwrap_or_else(|e| panic!("{code}: {e}"));
            assert_eq!(r.repos[0].checks[0].id.as_str(), "ci.concurrency");
            assert_eq!(r.repos[0].checks[0].code.as_str(), code);
        }
        // a finding is decided; workflow paths never travel; the shape stays closed
        let mut v = sample();
        v["repos"][0]["checks"][0] = serde_json::json!({"id": "ci.concurrency", "ok": null, "severity": "medium", "code": "main_cancellable"});
        assert!(parse(&serde_json::to_vec(&v).unwrap()).is_err());
        v["repos"][0]["checks"][0] = serde_json::json!({"id": "ci.concurrency", "ok": false, "severity": "medium", "code": "main_cancellable", "workflows": [".github/workflows/ci.yml"]});
        assert!(parse(&serde_json::to_vec(&v).unwrap()).is_err());
        v["repos"][0]["checks"][0] = serde_json::json!({"id": "ci.concurrency", "ok": false, "severity": "medium", "code": "cancellable"});
        assert!(parse(&serde_json::to_vec(&v).unwrap()).is_err());
    }

    // rivet: verifies REQ-TEMPER-002
    #[test]
    fn the_actions_pinned_check_is_accepted_with_its_codes() {
        for (ok, code) in [
            (Some(true), "ok"),
            (Some(true), "not_applicable"),
            (Some(false), "missing"),
            (Some(false), "weaker_than_standard"),
            (None, "error_api"),
            (None, "error_permission"),
        ] {
            let mut v = sample();
            v["repos"][0]["checks"][0] = serde_json::json!(
                {"id": "actions.pinned", "ok": ok, "severity": "high", "code": code}
            );
            let r =
                parse(&serde_json::to_vec(&v).unwrap()).unwrap_or_else(|e| panic!("{code}: {e}"));
            assert_eq!(r.repos[0].checks[0].id.as_str(), "actions.pinned");
            assert_eq!(r.repos[0].checks[0].code.as_str(), code);
        }
        // a finding is decided, an undecided code has no verdict, the id is exact
        let mut v = sample();
        v["repos"][0]["checks"][0] = serde_json::json!({"id": "actions.pinned", "ok": null, "severity": "high", "code": "missing"});
        assert!(parse(&serde_json::to_vec(&v).unwrap()).is_err());
        v["repos"][0]["checks"][0] = serde_json::json!({"id": "actions.pinned", "ok": false, "severity": "high", "code": "error_api"});
        assert!(parse(&serde_json::to_vec(&v).unwrap()).is_err());
        v["repos"][0]["checks"][0] =
            serde_json::json!({"id": "actions.pin", "ok": true, "severity": "high", "code": "ok"});
        assert!(parse(&serde_json::to_vec(&v).unwrap()).is_err());
    }

    // rivet: verifies REQ-TEMPER-002
    #[test]
    fn the_hostname_scan_check_is_accepted_with_its_codes() {
        for (ok, code) in [
            (Some(true), "ok"),
            (Some(true), "not_applicable"),
            (Some(false), "missing"),
            (Some(false), "weaker_than_standard"),
            (None, "error_api"),
            (None, "error_permission"),
        ] {
            let mut v = sample();
            v["repos"][0]["checks"][0] = serde_json::json!(
                {"id": "workflow.hostname_scan", "ok": ok, "severity": "high", "code": code}
            );
            let r =
                parse(&serde_json::to_vec(&v).unwrap()).unwrap_or_else(|e| panic!("{code}: {e}"));
            assert_eq!(r.repos[0].checks[0].id.as_str(), "workflow.hostname_scan");
            assert_eq!(r.repos[0].checks[0].code.as_str(), code);
        }
        // a finding is decided, an undecided code has no verdict, no workflow
        // path travels, the id is exact
        let mut v = sample();
        v["repos"][0]["checks"][0] = serde_json::json!({"id": "workflow.hostname_scan", "ok": null, "severity": "high", "code": "missing"});
        assert!(parse(&serde_json::to_vec(&v).unwrap()).is_err());
        v["repos"][0]["checks"][0] = serde_json::json!({"id": "workflow.hostname_scan", "ok": false, "severity": "high", "code": "error_permission"});
        assert!(parse(&serde_json::to_vec(&v).unwrap()).is_err());
        v["repos"][0]["checks"][0] = serde_json::json!({"id": "workflow.hostname_scan", "ok": false, "severity": "high", "code": "missing", "workflows": [".github/workflows/scan.yml"]});
        assert!(parse(&serde_json::to_vec(&v).unwrap()).is_err());
        v["repos"][0]["checks"][0] = serde_json::json!({"id": "workflow.hostname-scan", "ok": true, "severity": "high", "code": "ok"});
        assert!(parse(&serde_json::to_vec(&v).unwrap()).is_err());
    }

    // rivet: verifies REQ-TEMPER-002
    #[test]
    fn the_nine_hardening_checks_are_accepted_with_exactly_their_codes() {
        // (id, severity, codes temper emits, org-wide); temper's spec for 1.6.70
        let all = [
            "ok",
            "missing",
            "weaker_than_standard",
            "not_applicable",
            "error_api",
            "error_permission",
            "stricter_than_standard",
            "unknown",
        ];
        let nine: [(&str, &str, &[&str], bool); 9] = [
            (
                "protection.code_owner_review",
                "high",
                &[
                    "ok",
                    "missing",
                    "weaker_than_standard",
                    "error_api",
                    "error_permission",
                ],
                false,
            ),
            (
                "protection.last_push_approval",
                "high",
                &["ok", "missing", "error_api", "error_permission"],
                false,
            ),
            (
                "protection.check_source_pinned",
                "high",
                &[
                    "ok",
                    "weaker_than_standard",
                    "missing",
                    "not_applicable",
                    "error_api",
                    "error_permission",
                ],
                false,
            ),
            (
                "protection.bypass_actors",
                "critical",
                &[
                    "ok",
                    "weaker_than_standard",
                    "error_api",
                    "error_permission",
                ],
                false,
            ),
            (
                "actions.pr_approval",
                "high",
                &[
                    "ok",
                    "weaker_than_standard",
                    "error_api",
                    "error_permission",
                ],
                false,
            ),
            (
                "secrets.environment_scoped",
                "high",
                &[
                    "ok",
                    "missing",
                    "weaker_than_standard",
                    "not_applicable",
                    "error_api",
                    "error_permission",
                ],
                false,
            ),
            (
                "org.secrets_visibility",
                "critical",
                &[
                    "ok",
                    "weaker_than_standard",
                    "not_applicable",
                    "error_api",
                    "error_permission",
                ],
                true,
            ),
            (
                "org.runner_groups",
                "critical",
                &[
                    "ok",
                    "weaker_than_standard",
                    "not_applicable",
                    "error_api",
                    "error_permission",
                ],
                true,
            ),
            (
                "org.actions_pr_approval",
                "high",
                &[
                    "ok",
                    "weaker_than_standard",
                    "error_api",
                    "error_permission",
                ],
                true,
            ),
        ];
        let ok_of = |code: &str| match code {
            "ok" | "not_applicable" => serde_json::json!(true),
            "error_api" | "error_permission" | "unknown" => serde_json::Value::Null,
            _ => serde_json::json!(false),
        };
        let place = |v: &mut serde_json::Value, org: bool, c: serde_json::Value| {
            if org {
                v["org_checks"][0] = c;
            } else {
                v["repos"][0]["checks"][0] = c;
            }
        };
        for (id, sev, codes, org) in nine {
            for code in all {
                let mut v = sample();
                place(
                    &mut v,
                    org,
                    serde_json::json!({"id": id, "ok": ok_of(code), "severity": sev, "code": code}),
                );
                let r = parse(&serde_json::to_vec(&v).unwrap());
                if codes.contains(&code) {
                    let r = r.unwrap_or_else(|e| panic!("{id} {code}: {e}"));
                    let c = if org {
                        &r.org_checks[0]
                    } else {
                        &r.repos[0].checks[0]
                    };
                    assert_eq!(
                        (c.id.as_str(), c.code.as_str()),
                        (id.to_string(), code.to_string())
                    );
                } else {
                    // planted: a code temper does not emit for this id
                    assert!(r.is_err(), "{id} accepted {code}");
                }
            }
            // planted: ok disagrees with the code, an extra field
            let mut v = sample();
            place(
                &mut v,
                org,
                serde_json::json!({"id": id, "ok": null, "severity": sev, "code": codes[1]}),
            );
            assert!(
                parse(&serde_json::to_vec(&v).unwrap()).is_err(),
                "{id} null verdict"
            );
            let mut v = sample();
            place(
                &mut v,
                org,
                serde_json::json!({"id": id, "ok": false, "severity": sev, "code": "error_permission"}),
            );
            assert!(
                parse(&serde_json::to_vec(&v).unwrap()).is_err(),
                "{id} decided error"
            );
            let mut v = sample();
            place(
                &mut v,
                org,
                serde_json::json!({"id": id, "ok": false, "severity": sev, "code": codes[1], "names": ["X"]}),
            );
            assert!(
                parse(&serde_json::to_vec(&v).unwrap()).is_err(),
                "{id} extra field"
            );
        }
        // planted: an organisation check on a repository; a repo check in org_checks stays allowed
        let mut v = sample();
        v["repos"][0]["checks"][0] = serde_json::json!({"id": "org.runner_groups", "ok": true, "severity": "critical", "code": "ok"});
        let e = parse(&serde_json::to_vec(&v).unwrap()).unwrap_err();
        assert!(e.contains("organisation check on a repository"), "{e}");
        let mut v = sample();
        v["org_checks"][0] = serde_json::json!({"id": "protection.bypass_actors", "ok": true, "severity": "critical", "code": "ok"});
        assert!(parse(&serde_json::to_vec(&v).unwrap()).is_ok());
        // planted: a misspelt id
        let mut v = sample();
        v["org_checks"][0] = serde_json::json!({"id": "org.runner-groups", "ok": true, "severity": "critical", "code": "ok"});
        assert!(parse(&serde_json::to_vec(&v).unwrap()).is_err());
        // the existing ids keep any code
        assert!(CheckId::StandardsDrift.codes().is_none());
    }

    // rivet: verifies REQ-TEMPER-002
    #[test]
    fn the_shared_readme_blocks_check_is_accepted_with_its_four_codes() {
        for (ok, code) in [
            (true, "ok"),
            (true, "not_applicable"),
            (true, "divergent_declared"),
            (false, "divergent_undeclared"),
        ] {
            let mut v = sample();
            v["repos"][0]["checks"][0] = serde_json::json!(
                {"id": "readme.shared_blocks", "ok": ok, "severity": "low", "code": code}
            );
            let r =
                parse(&serde_json::to_vec(&v).unwrap()).unwrap_or_else(|e| panic!("{code}: {e}"));
            assert_eq!(r.repos[0].checks[0].id.as_str(), "readme.shared_blocks");
        }
        // the shape stays closed: no drift code, no notes
        let mut v = sample();
        v["repos"][0]["checks"][0] = serde_json::json!({"id": "readme.shared_blocks", "ok": false, "severity": "low", "code": "drift"});
        assert!(parse(&serde_json::to_vec(&v).unwrap()).is_err());
        v["repos"][0]["checks"][0] = serde_json::json!({"id": "readme.shared_blocks", "ok": false, "severity": "low", "code": "divergent_undeclared", "notes": "intro"});
        assert!(parse(&serde_json::to_vec(&v).unwrap()).is_err());
    }

    // rivet: verifies REQ-TEMPER-002
    #[test]
    fn anything_but_enums_identifiers_times_and_hex_is_refused() {
        type Edit = fn(&mut serde_json::Value);
        let cases: Vec<(&str, Edit)> = vec![
            ("unknown field", |v| v["note"] = "hello".into()),
            ("unknown nested field", |v| {
                v["repos"][0]["title"] = "x".into()
            }),
            ("schema", |v| v["schema"] = "temper-report.v2".into()),
            ("free text name", |v| {
                v["repos"][0]["name"] = "<script>alert(1)</script>".into()
            }),
            ("branch with space", |v| {
                v["repos"][0]["default_branch"] = "my branch".into()
            }),
            ("unknown check id", |v| {
                v["repos"][0]["checks"][0]["id"] = "protection.whatever".into()
            }),
            ("unknown code", |v| {
                v["repos"][0]["checks"][0]["code"] = "fine".into()
            }),
            ("unknown severity", |v| {
                v["org_checks"][0]["severity"] = "urgent".into()
            }),
            ("ok with an error code", |v| {
                v["repos"][1]["checks"][1]["ok"] = true.into()
            }),
            ("null ok with a decided code", |v| {
                v["repos"][0]["checks"][0]["ok"] = serde_json::Value::Null
            }),
            ("bad time", |v| v["generated_at"] = "yesterday".into()),
            ("short commit", |v| v["temper"]["commit"] = "abc".into()),
            ("version text", |v| {
                v["temper"]["version"] = "latest and greatest".into()
            }),
            ("negative count", |v| v["tasks"]["failed"] = (-1).into()),
            ("trigger", |v| v["source"]["trigger"] = "manual".into()),
        ];
        for (what, edit) in cases {
            let e = try_with(edit).expect_err(what);
            assert!(
                !e.contains("script") && !e.contains("hello"),
                "{what}: reason quotes the input: {e}"
            );
        }
        // caps
        assert!(try_with(|v| {
            let r = v["repos"][0].clone();
            v["repos"] = serde_json::Value::Array(vec![r; MAX_REPOS + 1]);
        })
        .is_err());
        assert!(try_with(|v| {
            let c = v["repos"][0]["checks"][0].clone();
            v["repos"][0]["checks"] = serde_json::Value::Array(vec![c; MAX_CHECKS + 1]);
        })
        .is_err());
        assert!(parse(&vec![b' '; MAX_BYTES + 1]).is_err());
        // a null last_sweep_at (never swept yet) is fine
        assert!(try_with(|v| v["source"]["last_sweep_at"] = serde_json::Value::Null).is_ok());
    }
}
