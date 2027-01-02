use serde::{Deserialize, Serialize};

use crate::client::DeskClient;
use crate::error::DeskError;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PolicySurface {
    Session,
    Bot,
    Room,
    Automation,
    Workflow,
    Swarm,
}

impl PolicySurface {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Session => "session",
            Self::Bot => "bot",
            Self::Room => "room",
            Self::Automation => "automation",
            Self::Workflow => "workflow",
            Self::Swarm => "swarm",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PolicyAutonomyLevel {
    ReadOnly,
    Supervised,
    Auto,
    Full,
}

impl PolicyAutonomyLevel {
    pub const ALL: [PolicyAutonomyLevel; 4] =
        [Self::ReadOnly, Self::Supervised, Self::Auto, Self::Full];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ReadOnly => "read_only",
            Self::Supervised => "supervised",
            Self::Auto => "auto",
            Self::Full => "full",
        }
    }

    pub fn from_str_lossy(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "read_only" | "readonly" | "read-only" => Some(Self::ReadOnly),
            "supervised" | "ask" | "ask_first" => Some(Self::Supervised),
            "auto" | "workspace" => Some(Self::Auto),
            "full" | "full_access" | "autonomous" => Some(Self::Full),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PolicyAutonomySource {
    Request,
    ProjectOverride,
    GlobalDefault,
    RoleDefault,
    AutomationApproved,
    SurfaceDefault,
    #[serde(other)]
    Unknown,
}

impl PolicyAutonomySource {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Request => "request",
            Self::ProjectOverride => "project_override",
            Self::GlobalDefault => "global_default",
            Self::RoleDefault => "role_default",
            Self::AutomationApproved => "automation_approved",
            Self::SurfaceDefault => "surface_default",
            Self::Unknown => "unknown",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PolicyAutonomyRestrictionReason {
    PlanMode,
    RoleReadOnly,
    OwnerCap,
    UnattendedCap,
    BlackboxCap,
    ParentCap,
    NonOwnerGrant,
    #[serde(other)]
    Unknown,
}

impl PolicyAutonomyRestrictionReason {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::PlanMode => "plan_mode",
            Self::RoleReadOnly => "role_read_only",
            Self::OwnerCap => "owner_cap",
            Self::UnattendedCap => "unattended_cap",
            Self::BlackboxCap => "blackbox_cap",
            Self::ParentCap => "parent_cap",
            Self::NonOwnerGrant => "non_owner_grant",
            Self::Unknown => "unknown",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PolicyAutonomyRestriction {
    pub reason: PolicyAutonomyRestrictionReason,
    pub cap: PolicyAutonomyLevel,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PolicyEvaluateRequest {
    pub provider: String,
    pub surface: PolicySurface,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub autonomy: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub write_target: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worktree_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_session_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan_mode: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub automation_id: Option<String>,
}

impl PolicyEvaluateRequest {
    pub fn new(provider: impl Into<String>, surface: PolicySurface) -> Self {
        Self {
            provider: provider.into(),
            surface,
            model: None,
            account_id: None,
            autonomy: None,
            project_id: None,
            write_target: None,
            cwd: None,
            worktree_path: None,
            role: None,
            parent_session_id: None,
            plan_mode: None,
            automation_id: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PolicyEvaluateResponse {
    pub allowed: bool,
    #[serde(default)]
    pub code: Option<String>,
    #[serde(default)]
    pub reason: Option<String>,
    #[serde(default)]
    pub effective_autonomy: Option<PolicyAutonomyLevel>,
    #[serde(default)]
    pub requested_autonomy: Option<PolicyAutonomyLevel>,
    #[serde(default)]
    pub requested_autonomy_source: Option<PolicyAutonomySource>,
    #[serde(default)]
    pub autonomy_restrictions: Option<Vec<PolicyAutonomyRestriction>>,
}

impl PolicyEvaluateResponse {
    pub fn has_autonomy_explanation(&self) -> bool {
        self.requested_autonomy.is_some()
            && matches!(
                self.requested_autonomy_source,
                Some(source) if source != PolicyAutonomySource::Unknown
            )
            && self.autonomy_restrictions.is_some()
    }
}

pub const INSTALL_ORIGIN_UNKNOWN_CODE: &str = "install_origin_unknown";

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallOriginRecoveryCounts {
    #[serde(default)]
    pub sessions: u64,
    #[serde(default)]
    pub pending_limit_resumes: u64,
    #[serde(default)]
    pub pending_limit_notifications: u64,
    #[serde(default)]
    pub pending_restart_continues: u64,
    #[serde(default)]
    pub pending_bot_restart_continues: u64,
    #[serde(default)]
    pub enabled_automations: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallOriginRecoveryInspection {
    #[serde(default)]
    pub origin: String,
    #[serde(default)]
    pub marker_state: String,
    #[serde(default)]
    pub rollback_state: String,
    #[serde(default)]
    pub settings_readable: bool,
    #[serde(default)]
    pub allowlist_key_absent: bool,
    #[serde(default)]
    pub current_limit_resume_mode: Option<String>,
    #[serde(default)]
    pub effective_limit_resume_mode: Option<String>,
    #[serde(default)]
    pub settings_generation: u64,
    #[serde(default)]
    pub counts: InstallOriginRecoveryCounts,
    #[serde(default)]
    pub can_confirm: bool,
    #[serde(default)]
    pub blocked_code: Option<String>,
    #[serde(default)]
    pub blocked_reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallOriginRecoveryReport {
    #[serde(default)]
    pub ok: bool,
    #[serde(default)]
    pub previous_marker_state: String,
    #[serde(default)]
    pub origin: String,
    #[serde(default)]
    pub previous_limit_resume_mode: Option<String>,
    #[serde(default)]
    pub saved_limit_resume_mode: String,
    #[serde(default)]
    pub seeded_allowlist: bool,
    #[serde(default)]
    pub closed_resumes: usize,
    #[serde(default)]
    pub closed_notifications: usize,
    #[serde(default)]
    pub closed_restart_continues: usize,
    #[serde(default)]
    pub closed_bot_restart_continues: usize,
    #[serde(default)]
    pub settings_generation: u64,
    #[serde(default)]
    pub counts: InstallOriginRecoveryCounts,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallOriginRecoveryConfirmRequest {
    pub confirm: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expected_generation: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InstallOriginRecoveryErrorKind {
    OwnerRequired,
    UnsupportedServer,
    AlreadyConfirmed,
    RollbackReconciliationRequired,
    GenerationConflict,
    Other,
}

pub fn classify_install_origin_recovery_error(err: &DeskError) -> InstallOriginRecoveryErrorKind {
    let code = err.api_error_code();
    match (err, code.as_deref()) {
        (DeskError::HttpStatus { status: 403, .. }, _) | (_, Some("owner_required")) => {
            InstallOriginRecoveryErrorKind::OwnerRequired
        }
        (
            DeskError::HttpStatus {
                status: 404 | 405 | 501,
                ..
            },
            _,
        ) => InstallOriginRecoveryErrorKind::UnsupportedServer,
        (_, Some("install_origin_already_confirmed")) => {
            InstallOriginRecoveryErrorKind::AlreadyConfirmed
        }
        (_, Some("rollback_reconciliation_required")) => {
            InstallOriginRecoveryErrorKind::RollbackReconciliationRequired
        }
        (DeskError::HttpStatus { status: 409, .. }, _) => {
            InstallOriginRecoveryErrorKind::GenerationConflict
        }
        _ => InstallOriginRecoveryErrorKind::Other,
    }
}

impl DeskClient {
    pub async fn evaluate_policy(
        &self,
        req: &PolicyEvaluateRequest,
    ) -> Result<PolicyEvaluateResponse, DeskError> {
        let url = self.config().http_url("api/policy/evaluate")?;
        self.post_url_json(url, req).await
    }

    pub async fn inspect_install_origin_recovery(
        &self,
    ) -> Result<InstallOriginRecoveryInspection, DeskError> {
        let url = self
            .config()
            .http_url("api/settings/install-origin/recovery")?;
        self.get_url_json(url).await
    }

    pub async fn confirm_install_origin_recovery(
        &self,
        expected_generation: Option<u64>,
    ) -> Result<InstallOriginRecoveryReport, DeskError> {
        let url = self
            .config()
            .http_url("api/settings/install-origin/recovery")?;
        let body = InstallOriginRecoveryConfirmRequest {
            confirm: true,
            expected_generation,
        };
        self.post_url_json(url, &body).await
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{
        PolicyAutonomyLevel, PolicyAutonomyRestriction, PolicyAutonomyRestrictionReason,
        PolicyAutonomySource, PolicyEvaluateRequest, PolicyEvaluateResponse, PolicySurface,
    };

    #[test]
    fn policy_evaluate_request_serializes_exact_target_fields() {
        let mut req = PolicyEvaluateRequest::new("codex", PolicySurface::Session);
        req.project_id = Some("proj-1".to_string());
        req.role = Some("worker".to_string());
        req.autonomy = Some("full".to_string());
        req.plan_mode = Some(true);
        let value = serde_json::to_value(&req).expect("serialize request");
        assert_eq!(
            value,
            json!({
                "provider": "codex",
                "surface": "session",
                "autonomy": "full",
                "projectId": "proj-1",
                "role": "worker",
                "planMode": true
            })
        );
    }

    #[test]
    fn policy_evaluate_response_decodes_additive_fields_and_legacy_omission() {
        let capped: PolicyEvaluateResponse = serde_json::from_value(json!({
            "allowed": true,
            "code": null,
            "reason": null,
            "effectiveAutonomy": "auto",
            "requestedAutonomy": "full",
            "requestedAutonomySource": "request",
            "autonomyRestrictions": [
                { "reason": "owner_cap", "cap": "auto" }
            ]
        }))
        .expect("decode capped");
        assert!(capped.allowed);
        assert!(capped.has_autonomy_explanation());
        assert_eq!(capped.effective_autonomy, Some(PolicyAutonomyLevel::Auto));
        assert_eq!(capped.requested_autonomy, Some(PolicyAutonomyLevel::Full));
        assert_eq!(
            capped.requested_autonomy_source,
            Some(PolicyAutonomySource::Request)
        );
        assert_eq!(
            capped.autonomy_restrictions,
            Some(vec![PolicyAutonomyRestriction {
                reason: PolicyAutonomyRestrictionReason::OwnerCap,
                cap: PolicyAutonomyLevel::Auto,
            }])
        );

        let legacy: PolicyEvaluateResponse = serde_json::from_value(json!({
            "allowed": true,
            "code": null,
            "reason": null,
            "effectiveAutonomy": "auto"
        }))
        .expect("decode legacy");
        assert!(!legacy.has_autonomy_explanation());
        assert_eq!(legacy.requested_autonomy, None);
        assert_eq!(legacy.requested_autonomy_source, None);
        assert_eq!(legacy.autonomy_restrictions, None);

        let denied: PolicyEvaluateResponse = serde_json::from_value(json!({
            "allowed": false,
            "code": "provider_disabled",
            "reason": "Provider is disabled",
            "effectiveAutonomy": null,
            "requestedAutonomy": "auto",
            "requestedAutonomySource": "global_default",
            "autonomyRestrictions": []
        }))
        .expect("decode denied");
        assert!(!denied.allowed);
        assert!(denied.has_autonomy_explanation());
        assert_eq!(denied.effective_autonomy, None);
        assert_eq!(denied.code.as_deref(), Some("provider_disabled"));

        let unknown_source: PolicyEvaluateResponse = serde_json::from_value(json!({
            "allowed": true,
            "effectiveAutonomy": "supervised",
            "requestedAutonomy": "auto",
            "requestedAutonomySource": "future_source",
            "autonomyRestrictions": [
                { "reason": "future_cap", "cap": "supervised" }
            ]
        }))
        .expect("decode unknown forward enum");
        assert!(!unknown_source.has_autonomy_explanation());
        assert_eq!(
            unknown_source.requested_autonomy_source,
            Some(PolicyAutonomySource::Unknown)
        );
        assert_eq!(
            unknown_source.autonomy_restrictions,
            Some(vec![PolicyAutonomyRestriction {
                reason: PolicyAutonomyRestrictionReason::Unknown,
                cap: PolicyAutonomyLevel::Supervised,
            }])
        );
    }
}
