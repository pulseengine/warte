//! Relay contract patterns — thin interfaces and seam traits.
//!
//! REQ-REUSE-001: Reuse relay's architectural patterns for agent orchestration:
//! - Thin agreed interfaces (contracts) between agents and the control tower
//! - HAL-style seam traits for platform abstraction (CiPlatform already implements this)
//!
//! From the relay/jess contracts (jess #62, jess #167, relay #572):
//! - HAL contract: relay owns the abstraction (seam traits), jess owns the binding
//! - Consumption contract: thin agreed interface for consuming WASM components
//! - Interface identity: distinct interface per component
//!
//! Applied to warte:
//! - AgentContract: the thin interface between an agent and the control tower
//! - CiPlatform: seam trait for CI platform abstraction (already implemented)

use serde::{Deserialize, Serialize};

/// The thin contract between an agent and the control tower.
///
/// This is the warte equivalent of relay's HAL contract (jess #62):
/// the abstraction is owned by the control tower, the binding is owned
/// by the agent. The contract is thin, agreed, and bidirectional.
///
/// An agent MUST NOT break this contract without the control tower knowing.
/// The control tower MUST NOT break this contract without agents knowing.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentContract {
    /// Contract version (semver — breaking changes bump major).
    pub version: String,
    /// Operations the agent can perform.
    pub operations: Vec<ContractOperation>,
    /// Data types exchanged.
    pub data_types: Vec<ContractDataType>,
}

/// A single operation in the agent contract.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ContractOperation {
    pub name: String,
    pub direction: OperationDirection,
    pub request_type: String,
    pub response_type: String,
    pub auth_required: bool,
    /// The token right the route requires (REQ-API-004), if it takes a token.
    /// Routes naming an agent (`{id}`, register) also bind the token's agent
    /// id to that agent unless the token holds `agents:any`.
    pub required_right: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub enum OperationDirection {
    AgentToTower,
    TowerToAgent,
    Bidirectional,
}

/// A data type in the agent contract.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ContractDataType {
    pub name: String,
    pub schema: String,
    pub integrity_guarantee: IntegrityGuarantee,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub enum IntegrityGuarantee {
    /// No integrity guarantee (plain data).
    None,
    /// SHA-256 hash verification.
    Sha256,
    /// Sigil/wsc detached signature.
    WscSignature,
}

/// The current agent contract version.
pub const AGENT_CONTRACT_VERSION: &str = "0.1.0";

/// The right the auth table requires for a route pattern (REQ-API-004), so
/// the contract cannot list one the middleware does not enforce.
fn right_for(pattern: &str) -> Option<String> {
    let rule = crate::auth::MUTATING_ROUTES
        .iter()
        .find(|r| r.pattern == pattern)
        .unwrap_or_else(|| panic!("{pattern} is not in auth::MUTATING_ROUTES"));
    Some(rule.right.to_string())
}

/// Get the current agent contract.
pub fn current_contract() -> AgentContract {
    AgentContract {
        version: AGENT_CONTRACT_VERSION.to_string(),
        operations: vec![
            ContractOperation {
                name: "register".to_string(),
                direction: OperationDirection::AgentToTower,
                request_type: "RegisterRequest".to_string(),
                response_type: "RegisterResponse".to_string(),
                // Since #116 a registration needs a minted token too.
                auth_required: true,
                required_right: right_for("/api/agents/register"),
            },
            ContractOperation {
                name: "heartbeat".to_string(),
                direction: OperationDirection::AgentToTower,
                request_type: "()".to_string(),
                response_type: "()".to_string(),
                auth_required: true,
                required_right: right_for("/api/agents/{id}/heartbeat"),
            },
            ContractOperation {
                name: "github_token".to_string(),
                direction: OperationDirection::AgentToTower,
                request_type: "GithubTokenRequest".to_string(),
                response_type: "GithubToken".to_string(),
                auth_required: true,
                required_right: right_for("/api/agents/{id}/github-token"),
            },
            ContractOperation {
                name: "workflow_change_submit".to_string(),
                direction: OperationDirection::AgentToTower,
                request_type: "GitBundle".to_string(),
                response_type: "WorkflowChangeSubmitted".to_string(),
                auth_required: true,
                required_right: right_for("/api/agents/{id}/workflow-changes"),
            },
            ContractOperation {
                name: "workflow_push_claim".to_string(),
                direction: OperationDirection::AgentToTower,
                request_type: "()".to_string(),
                response_type: "WorkflowPushClaim".to_string(),
                auth_required: true,
                required_right: right_for("/api/agents/{id}/workflow-push/claim"),
            },
            ContractOperation {
                name: "capture_data".to_string(),
                direction: OperationDirection::AgentToTower,
                request_type: "CaptureDataRequest".to_string(),
                response_type: "CaptureDataResponse".to_string(),
                auth_required: true,
                required_right: right_for("/api/agents/{id}/data"),
            },
            ContractOperation {
                name: "query_data".to_string(),
                direction: OperationDirection::AgentToTower,
                request_type: "QueryDataRequest".to_string(),
                response_type: "QueryDataResponse".to_string(),
                auth_required: true,
                required_right: None, // a read route: public (#79)
            },
            ContractOperation {
                name: "grant_access".to_string(),
                direction: OperationDirection::AgentToTower,
                request_type: "GrantRequest".to_string(),
                response_type: "{ policy_ids: string[] }".to_string(),
                auth_required: true,
                required_right: right_for("/api/access/grant"),
            },
            ContractOperation {
                name: "revoke_access".to_string(),
                direction: OperationDirection::AgentToTower,
                request_type: "RevokeRequest".to_string(),
                response_type: "()".to_string(),
                auth_required: true,
                required_right: right_for("/api/access/revoke"),
            },
            ContractOperation {
                name: "post_costs".to_string(),
                direction: OperationDirection::AgentToTower,
                request_type: "CostReport".to_string(),
                response_type: "{ stored: bool, sessions: number }".to_string(),
                auth_required: true,
                required_right: right_for("/api/costs"),
            },
            ContractOperation {
                name: "post_skill_usage".to_string(),
                direction: OperationDirection::AgentToTower,
                request_type: "SkillUsageReport".to_string(),
                response_type: "{ stored: bool, source: string, skills: number }".to_string(),
                auth_required: true,
                required_right: right_for("/api/skill-usage"),
            },
            ContractOperation {
                name: "post_briefing".to_string(),
                direction: OperationDirection::AgentToTower,
                request_type: "{ from: string, model: string, line: string, bullets: [string; 3] }"
                    .to_string(),
                response_type: "{ stored: bool }".to_string(),
                auth_required: true,
                required_right: right_for("/api/briefing"),
            },
            ContractOperation {
                name: "post_triage_done".to_string(),
                direction: OperationDirection::AgentToTower,
                request_type: "{ repo: string, number: number, outcome: replied|asked|skipped }"
                    .to_string(),
                response_type: "{ done: bool }".to_string(),
                auth_required: true,
                required_right: right_for("/api/triage/done"),
            },
            ContractOperation {
                name: "post_news_state".to_string(),
                direction: OperationDirection::AgentToTower,
                request_type:
                    "{ id: number, state: found|decided|landed|dismissed, note: string? }"
                        .to_string(),
                response_type: "{ id: number, state: string }".to_string(),
                auth_required: true,
                required_right: right_for("/api/news/state"),
            },
            ContractOperation {
                name: "post_report_seam_check".to_string(),
                direction: OperationDirection::AgentToTower,
                request_type: "seam-check.v1 (the report seam-check.py --format json writes)".to_string(),
                response_type: "204, or 422 naming the field".to_string(),
                auth_required: true,
                required_right: right_for("/api/reports/seam-check"),
            },
            ContractOperation {
                name: "post_alert_triage_verdict".to_string(),
                direction: OperationDirection::AgentToTower,
                request_type: "{ id, verdict: real|noise, reason, model } (warte.alert-triage.v1)".to_string(),
                response_type: "204; 404 unknown alert; 409 already decided".to_string(),
                auth_required: true,
                required_right: right_for("/api/alerts/triage/verdict"),
            },
            ContractOperation {
                name: "post_lane_report".to_string(),
                direction: OperationDirection::AgentToTower,
                request_type: "{ model, tokens, minutes, executions: [{kind: probe|mutant, target, exit_code, result}], findings: [{severity: high|medium|low, class, summary, repro, confidential}], rechecks?: [{finding_id, red_then_green}] } (warte.lanes.v1)".to_string(),
                response_type: "{ id, status: done|capped|read-only, findings, reopened }; 404 unknown lane; 409 not running or reported; 422 unknown field or over a limit".to_string(),
                auth_required: true,
                required_right: right_for("/api/lanes/{id}/report"),
            },
            ContractOperation {
                name: "post_finding_fixed".to_string(),
                direction: OperationDirection::AgentToTower,
                request_type: "{ id, commit, test, red_run, green_run } (warte.lanes.v1)".to_string(),
                response_type: "the finding; 403 repository not assigned; 409 not accepted; 422 evidence refused, with the reason".to_string(),
                auth_required: true,
                required_right: right_for("/api/agents/{id}/findings/fixed"),
            },
            ContractOperation {
                name: "post_owner_action".to_string(),
                direction: OperationDirection::AgentToTower,
                request_type: "owner-action.v1 | v2 | v3 (schema_version 1..3; v3 adds after, expect_sha, label, tag-go); agents:data is also accepted".to_string(),
                response_type: "{ id, status: open|resolved|duplicate }; 422 refused with the reason; 429 too many open".to_string(),
                auth_required: true,
                required_right: right_for("/api/agents/{id}/owner-actions"),
            },
            ContractOperation {
                name: "withdraw_owner_action".to_string(),
                direction: OperationDirection::AgentToTower,
                request_type: "{ id, reason } (reason one line, at most 200 characters): the poster takes back its own item (REQ-OWNERACT-019); agents:data is also accepted".to_string(),
                response_type: "{ id, status: withdrawn }, or { id, status: resolved, resolved_by, reason } when it was resolved already; 403 another agent's item; 404 unknown; 422 bad reason".to_string(),
                auth_required: true,
                required_right: right_for("/api/agents/{id}/owner-actions/withdraw"),
            },
            ContractOperation {
                name: "record_decision".to_string(),
                direction: OperationDirection::AgentToTower,
                request_type: "decision-recorded.v1 { schema_version, id, question, options, answer, decided_at, via: \"chat (coordinator)\", readback_session }: an answer the owner gave in chat; it answers no decision (REQ-DECIDE-005)".to_string(),
                response_type: "{ id, status: recorded|duplicate }; 422 refused with the reason".to_string(),
                auth_required: true,
                required_right: right_for("/api/agents/{id}/decisions/recorded"),
            },
            ContractOperation {
                name: "write_day_note".to_string(),
                direction: OperationDirection::AgentToTower,
                request_type: "{ lines: 1 to 5 of at most 200 characters, valid_h?: 1 to 96 } (REQ-DAYNOTE-001)".to_string(),
                response_type: "{ version, status: sent | waits for the owner }".to_string(),
                auth_required: true,
                required_right: right_for("/api/agents/{id}/day-note"),
            },
            ContractOperation {
                name: "propose_goal".to_string(),
                direction: OperationDirection::AgentToTower,
                request_type: "{ text: at most 200 characters } (REQ-DAYNOTE-002)".to_string(),
                response_type: "{ version, status: waits for the owner }".to_string(),
                auth_required: true,
                required_right: right_for("/api/agents/{id}/day-note/goal"),
            },
            ContractOperation {
                name: "ask_week_questions".to_string(),
                direction: OperationDirection::AgentToTower,
                request_type: "{} (REQ-DAYNOTE-003)".to_string(),
                response_type: "{ version, status: asked }; 409 while nothing may go out without the owner".to_string(),
                auth_required: true,
                required_right: right_for("/api/agents/{id}/day-note/ask"),
            },
            ContractOperation {
                name: "read_day_note".to_string(),
                direction: OperationDirection::AgentToTower,
                request_type: "{}".to_string(),
                response_type: "{ schema_version, goal: {version, text, since}?, note: {version, author, lines, out_at, valid_until}?, questions, release_wanted, goal_unseen }; with { goal_seen: version } it records that the agent printed that goal".to_string(),
                auth_required: true,
                required_right: right_for("/api/agents/{id}/day-note/read"),
            },
            ContractOperation {
                name: "report_next_release".to_string(),
                direction: OperationDirection::AgentToTower,
                request_type: "{ release, ready, total, goal?, goal_reached? } as rivet has them (REQ-DAYNOTE-004)".to_string(),
                response_type: "{ status: recorded }".to_string(),
                auth_required: true,
                required_right: right_for("/api/agents/{id}/next-release"),
            },
            ContractOperation {
                name: "answer_week_questions".to_string(),
                direction: OperationDirection::AgentToTower,
                request_type: "{ closer, next, stop, wrong } each at most 600 characters (REQ-DAYNOTE-003)".to_string(),
                response_type: "{ version, status: answered }; 409 no open questions, or this agent was not asked".to_string(),
                auth_required: true,
                required_right: right_for("/api/agents/{id}/week-answer"),
            },
            ContractOperation {
                name: "read_week_answers".to_string(),
                direction: OperationDirection::AgentToTower,
                request_type: "{}".to_string(),
                response_type: "{ schema_version, round, asked_at, asked, answers: [{agent, at, closer, next, stop, wrong}], agents: [{agent, goal: no_goal | current | old | unread, goal_version?, goal_read_at?, next_release: {release, ready, total, goal?, goal_reached, at, old}?, answer: not_asked | answered | missing, answered_at?}] }; round null: never asked".to_string(),
                auth_required: true,
                required_right: right_for("/api/agents/{id}/week-answers/read"),
            },
        ],
        data_types: vec![
            ContractDataType {
                name: "RegisterRequest".to_string(),
                schema: "{ name: string, repo: string?, identity_type: string, public_key: string }".to_string(),
                integrity_guarantee: IntegrityGuarantee::None,
            },
            ContractDataType {
                name: "RegisterResponse".to_string(),
                schema: "{ agent_id: string, cert_pem: string?, cert_expires_at: datetime?, access_rights: string[] }".to_string(),
                integrity_guarantee: IntegrityGuarantee::WscSignature,
            },
            ContractDataType {
                name: "CapturedData".to_string(),
                schema: "{ agent_id: string, data_type: string, content: string, captured_at: datetime }".to_string(),
                integrity_guarantee: IntegrityGuarantee::None,
            },
        ],
    }
}

/// Seam trait for agent-side platform abstraction.
///
/// This is the warte equivalent of relay's HAL seam traits (jess #62):
/// the control tower owns the abstraction (the trait), the agent owns
/// the binding (the implementation). The seam is thin and agreed.
///
/// An agent implements this trait to communicate with the control tower.
/// The trait is the contract; the implementation is the binding.
#[async_trait::async_trait]
pub trait AgentSeam: Send + Sync {
    /// Register with the control tower.
    async fn register(&self, name: &str, repo: Option<&str>) -> anyhow::Result<String>;

    /// Send a heartbeat.
    async fn heartbeat(&self) -> anyhow::Result<()>;

    /// Capture data.
    async fn capture(&self, data_type: &str, content: &str) -> anyhow::Result<()>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_agent_contract() {
        let contract = current_contract();
        assert_eq!(contract.version, "0.1.0");
        assert_eq!(contract.operations.len(), 28);
        assert_eq!(contract.data_types.len(), 3);

        // Every operation requires auth; every mutating route's right is listed.
        for op in &contract.operations {
            assert!(op.auth_required, "{} should require auth", op.name);
        }
        for rule in crate::auth::MUTATING_ROUTES {
            assert!(
                contract
                    .operations
                    .iter()
                    .any(|op| op.required_right.as_deref() == Some(rule.right)),
                "contract omits {}",
                rule.right
            );
        }
    }

    #[test]
    fn test_contract_serialization() {
        let contract = current_contract();
        let json = serde_json::to_string(&contract).unwrap();
        let parsed: AgentContract = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed.version, contract.version);
        assert_eq!(parsed.operations.len(), contract.operations.len());
    }
}
