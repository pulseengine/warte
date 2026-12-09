//! `[workflow_push]`: the second GitHub App that alone can write workflow
//! files, the helper agent that pushes for it, and the owner's approval
//! credentials.

use crate::ghtoken::Installation;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

fn default_api() -> String {
    "https://api.github.com".into()
}
fn default_git() -> String {
    "https://github.com".into()
}
fn default_max_open() -> usize {
    20
}
fn default_max_lines() -> usize {
    200
}
fn default_max_bundle() -> usize {
    2 * 1024 * 1024
}

/// One approval credential: a WebAuthn ES256 public key the operator added.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Approver {
    /// The credential id, base64url.
    pub id: String,
    /// The COSE public key, base64url, as the enrol page shows it.
    pub public_key: String,
    /// What it is, for the log: "phone passkey", "security key".
    pub label: String,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct WorkflowPushConfig {
    /// The second App: contents, workflows and pull requests write. Never the
    /// `[github_app]` broker App.
    pub app_id: u64,
    pub key_path: PathBuf,
    /// The App's slug: its pushes show as `<slug>[bot]` in the repository events.
    pub app_slug: String,
    #[serde(rename = "installation")]
    pub installations: Vec<Installation>,
    #[serde(default = "default_api")]
    pub api_base: String,
    /// Where warte and the helper fetch the base commit from, over https.
    #[serde(default = "default_git")]
    pub git_base: String,
    /// The owner's GitHub login, whose review the merge waits for.
    pub owner_login: String,
    /// The one agent that may claim approved items (right push:claim).
    pub helper_agent: String,
    /// WebAuthn relying party id and the exact origin the approve page is served on.
    pub rp_id: String,
    pub origin: String,
    #[serde(rename = "approver", default)]
    pub approvers: Vec<Approver>,
    /// ssh allowed_signers file the submitted commit's signature must verify against.
    pub allowed_signers: PathBuf,
    #[serde(default = "default_max_open")]
    pub max_open: usize,
    #[serde(default = "default_max_lines")]
    pub max_workflow_lines: usize,
    #[serde(default = "default_max_bundle")]
    pub max_bundle_bytes: usize,
}

impl WorkflowPushConfig {
    pub fn check(&self) -> Result<(), String> {
        let loopback = ["http://127.0.0.1:", "http://localhost:"]
            .iter()
            .any(|p| self.api_base.starts_with(p));
        if !self.api_base.starts_with("https://") && !loopback {
            return Err("[workflow_push] api_base must be https".into());
        }
        if !self.git_base.starts_with("https://") {
            return Err("[workflow_push] git_base must be https".into());
        }
        if self.installations.is_empty() {
            return Err("[workflow_push] needs at least one [[workflow_push.installation]]".into());
        }
        if self.app_slug.trim().is_empty()
            || !self
                .app_slug
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        {
            return Err("[workflow_push] app_slug is the App's slug (letters, digits, -)".into());
        }
        if self.owner_login.trim().is_empty() || self.helper_agent.trim().is_empty() {
            return Err("[workflow_push] owner_login and helper_agent are required".into());
        }
        let host = self
            .origin
            .strip_prefix("https://")
            .ok_or("[workflow_push] origin must be https://")?
            .split(['/', ':'])
            .next()
            .unwrap_or("");
        if self.rp_id.is_empty()
            || !(host == self.rp_id || host.ends_with(&format!(".{}", self.rp_id)))
        {
            return Err("[workflow_push] rp_id must be the origin's host or a parent of it".into());
        }
        // no approver yet is allowed: the enrol page works and every
        // approval is refused until one is listed (REQ-WFPUSH-003)
        for a in &self.approvers {
            super::webauthn::unb64(&a.id)
                .map_err(|_| "[workflow_push] approver id is not base64url")?;
            let k = super::webauthn::unb64(&a.public_key)
                .map_err(|_| "[workflow_push] approver public_key is not base64url")?;
            super::webauthn::cose_point(&k)
                .map_err(|e| format!("[workflow_push] approver {}: {e}", a.label))?;
        }
        if self.max_open == 0 || self.max_workflow_lines == 0 || self.max_bundle_bytes == 0 {
            return Err("[workflow_push] limits must be above 0".into());
        }
        Ok(())
    }

    pub fn installation_for(&self, account: &str) -> Option<u64> {
        self.installations
            .iter()
            .find(|i| i.account.eq_ignore_ascii_case(account))
            .map(|i| i.installation_id)
    }

    /// Whether an approval can be made at all: refused until at least one
    /// approver is listed, so the enrol page works first (REQ-WFPUSH-003).
    pub fn approval_ready(&self) -> Result<(), &'static str> {
        if self.approvers.is_empty() {
            return Err("no approver is configured yet: enrol one at workflow-changes/enrol and add it to [workflow_push]");
        }
        Ok(())
    }

    pub fn approver(&self, id_b64: &str) -> Option<&Approver> {
        self.approvers.iter().find(|a| a.id == id_b64)
    }
}

/// The startup check: the section's fields, and a key and App distinct from
/// the broker's, so no agent token can ever come from this App.
pub fn check_config(config: &crate::Config) -> Result<(), String> {
    let Some(w) = &config.workflow_push else {
        return Ok(());
    };
    w.check()?;
    if let Some(g) = &config.github_app {
        if g.app_id == w.app_id {
            return Err("[workflow_push] app_id must not be the [github_app] broker App".into());
        }
        let same = |a: &std::path::Path, b: &std::path::Path| {
            a == b || matches!((a.canonicalize(), b.canonicalize()), (Ok(x), Ok(y)) if x == y)
        };
        if same(&g.key_path, &w.key_path) {
            return Err("[workflow_push] key_path must not be the broker App's key".into());
        }
    }
    Ok(())
}
