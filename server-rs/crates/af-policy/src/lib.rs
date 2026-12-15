#![cfg_attr(not(feature = "ts-gen"), no_std)]
#![forbid(unsafe_code)]

extern crate alloc;

mod host_mode;
pub mod review_entitlement;
pub mod review_policy;
pub mod review_quota;
pub mod review_round;
mod scalars;
pub use host_mode::{HostMode, ParseHostModeError};
pub use scalars::{policy_scalars, swarm_scalars};

use alloc::string::{String, ToString};
use alloc::vec::Vec;
use serde::{Deserialize, Serialize};

const PROTECTED_DIR_SEGMENTS: &[&str] = &[".git", ".agent-flow", ".ssh", ".aws"];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PolicyDenyReason {
    HostBootHold,
    EstopActive,
    ScopePaused,
    ProjectPaused,
    ProviderDisabled,
    CredentialForwardingForbidden,
    CompletionSpoofingForbidden,
    PermissionEscalationDenied,
    ProviderContractUnsupported,
    ModelNotAllowed,
    AccountUnavailable,
    ProtectedPath,
    #[serde(rename = "capability_unavailable")]
    ReadOnlyUnavailable,
}

impl PolicyDenyReason {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::HostBootHold => "host_boot_hold",
            Self::EstopActive => "estop_active",
            Self::ScopePaused => "scope_paused",
            Self::ProjectPaused => "project_paused",
            Self::ProviderDisabled => "provider_disabled",
            Self::CredentialForwardingForbidden => "credential_forwarding_forbidden",
            Self::CompletionSpoofingForbidden => "completion_spoofing_forbidden",
            Self::PermissionEscalationDenied => "permission_escalation_denied",
            Self::ProviderContractUnsupported => "provider_contract_unsupported",
            Self::ModelNotAllowed => "model_not_allowed",
            Self::AccountUnavailable => "account_unavailable",
            Self::ProtectedPath => "protected_path",
            Self::ReadOnlyUnavailable => "capability_unavailable",
        }
    }

    pub const fn http_status(self) -> Option<u16> {
        match self {
            Self::EstopActive
            | Self::ProtectedPath
            | Self::CredentialForwardingForbidden
            | Self::CompletionSpoofingForbidden
            | Self::PermissionEscalationDenied => Some(403),
            Self::HostBootHold
            | Self::ScopePaused
            | Self::ProjectPaused
            | Self::ProviderDisabled
            | Self::ProviderContractUnsupported
            | Self::ModelNotAllowed => Some(409),
            Self::AccountUnavailable => None,
            Self::ReadOnlyUnavailable => Some(503),
        }
    }

    pub const fn is_stop_reason(self) -> bool {
        matches!(
            self,
            Self::HostBootHold | Self::EstopActive | Self::ScopePaused | Self::ProjectPaused
        )
    }

    pub const fn is_provider_contract_reason(self) -> bool {
        matches!(
            self,
            Self::CredentialForwardingForbidden
                | Self::CompletionSpoofingForbidden
                | Self::PermissionEscalationDenied
                | Self::ProviderContractUnsupported
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StopSweepDecision {
    Interrupt,
    Leave,
}

pub const fn stop_sweep(estop: bool, af_bound: bool) -> StopSweepDecision {
    if !estop || af_bound {
        StopSweepDecision::Leave
    } else {
        StopSweepDecision::Interrupt
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StepApprovalDecision {
    Advance,
    Reject,
}

impl StepApprovalDecision {
    pub const fn advances(self) -> bool {
        matches!(self, Self::Advance)
    }

    pub const fn step_status(self) -> &'static str {
        match self {
            Self::Advance => "succeeded",
            Self::Reject => "rejected",
        }
    }
}

pub const fn step_approval_decision(approved: bool) -> StepApprovalDecision {
    if policy_scalars::approval_advances(!approved) != 0 {
        StepApprovalDecision::Advance
    } else {
        StepApprovalDecision::Reject
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AutonomyLevel {
    ReadOnly = 0,
    Supervised = swarm_scalars::SUPERVISED as isize,
    WorkspaceAuto = policy_scalars::WORKSPACE_AUTO as isize,
    Full = 3,
}

impl AutonomyLevel {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ReadOnly => "read_only",
            Self::Supervised => "supervised",
            Self::WorkspaceAuto => "auto",
            Self::Full => "full",
        }
    }

    pub const fn rank(self) -> u8 {
        self as u8
    }

    pub fn from_str_lossy(raw: Option<&str>) -> Option<Self> {
        let trimmed = raw?.trim();
        if trimmed.eq_ignore_ascii_case("read_only")
            || trimmed.eq_ignore_ascii_case("readonly")
            || trimmed.eq_ignore_ascii_case("read-only")
        {
            Some(Self::ReadOnly)
        } else if trimmed.eq_ignore_ascii_case("supervised") {
            Some(Self::Supervised)
        } else if trimmed.eq_ignore_ascii_case("auto")
            || trimmed.eq_ignore_ascii_case("workspace_auto")
        {
            Some(Self::WorkspaceAuto)
        } else if trimmed.eq_ignore_ascii_case("full") {
            Some(Self::Full)
        } else {
            None
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ElevationGrant {
    Absent,
    RequestBody,
    MobileStandard,
    BotOrSessionToken,
    Owner,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalAskPolicy {
    Owner,
    Reject,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StopInput {
    pub host_mode: HostMode,
    pub estop: bool,
    pub scope_paused: bool,
    pub project_paused: bool,
}

impl Default for StopInput {
    fn default() -> Self {
        Self {
            host_mode: HostMode::Normal,
            estop: false,
            scope_paused: false,
            project_paused: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AllowlistEntry {
    pub provider: String,
    pub model: String,
    pub account: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountCandidate {
    pub account: String,
    pub ready: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelResolutionInput {
    pub provider: String,
    pub requested_model: Option<String>,
    pub default_model: Option<String>,
    pub requested_account: AccountCandidate,
    pub backup_switch_enabled: bool,
    pub backup_accounts: Vec<AccountCandidate>,
    pub allowlist: Vec<AllowlistEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResolvedModel {
    pub provider: String,
    pub model: String,
    pub account: String,
    pub used_backup: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProtectedPathInput {
    pub resolved_write_targets: Vec<String>,
    pub protected_login_dirs: Vec<String>,
    #[serde(default)]
    pub resolution_failed: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AutonomyInput {
    pub requested: AutonomyLevel,
    pub owner_cap: AutonomyLevel,
    pub unattended_cap: AutonomyLevel,
    pub shape_cap: AutonomyLevel,
    pub parent_cap: AutonomyLevel,
    pub grant: ElevationGrant,
    pub attended: bool,
    pub is_blackbox: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PolicyModelTarget {
    Provider(ModelResolutionInput),
    ProviderWithoutReadOnly(ModelResolutionInput),
    AfPinned {
        provider: Option<String>,
        model: Option<ModelResolutionInput>,
    },
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderContractInput {
    pub forwards_credentials: bool,
    pub completion_spoofing: bool,
    pub cross_parent_control: bool,
    pub unsupported: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PolicyInput {
    pub stop: StopInput,
    pub disabled_providers: Vec<String>,
    pub target: PolicyModelTarget,
    pub protected_paths: ProtectedPathInput,
    pub autonomy: AutonomyInput,
    #[serde(default)]
    pub provider_contract: ProviderContractInput,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PolicyDecision {
    Deny(PolicyDenyReason),
    Allow {
        resolved_model: Option<ResolvedModel>,
        autonomy: AutonomyLevel,
        ask: ApprovalAskPolicy,
    },
}

pub fn normalize_provider_key(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.eq_ignore_ascii_case("claude-code") {
        "claude".to_string()
    } else if trimmed.eq_ignore_ascii_case("antigravity") {
        "agy".to_string()
    } else {
        trimmed.to_ascii_lowercase()
    }
}

pub fn stop_decision(input: &StopInput) -> Option<PolicyDenyReason> {
    let normal = input.host_mode == HostMode::Normal;
    if policy_scalars::policy_access(
        normal,
        input.estop,
        input.scope_paused,
        input.project_paused,
        false,
    ) != 0
    {
        return None;
    }
    Some(if !normal {
        PolicyDenyReason::HostBootHold
    } else if input.estop {
        PolicyDenyReason::EstopActive
    } else if input.scope_paused {
        PolicyDenyReason::ScopePaused
    } else {
        PolicyDenyReason::ProjectPaused
    })
}

pub fn provider_decision(
    requested_provider: &str,
    disabled_providers: &[String],
) -> Result<String, PolicyDenyReason> {
    let norm = normalize_provider_key(requested_provider);
    let disabled = norm.is_empty()
        || disabled_providers
            .iter()
            .any(|entry| normalize_provider_key(entry) == norm);
    if policy_scalars::policy_access(true, false, false, false, disabled) == 0 {
        return Err(PolicyDenyReason::ProviderDisabled);
    }
    Ok(norm)
}

fn non_empty_trimmed(raw: Option<&str>) -> Option<&str> {
    raw.map(str::trim).filter(|s| !s.is_empty())
}

fn allowlist_has_pair(allowlist: &[AllowlistEntry], provider: &str, model: &str) -> bool {
    allowlist.iter().any(|entry| {
        normalize_provider_key(&entry.provider) == provider && entry.model.trim() == model
    })
}

fn allowlist_has_triple(
    allowlist: &[AllowlistEntry],
    provider: &str,
    model: &str,
    account: &str,
) -> bool {
    allowlist.iter().any(|entry| {
        normalize_provider_key(&entry.provider) == provider
            && entry.model.trim() == model
            && entry.account.trim() == account
    })
}

pub fn resolve_model(input: &ModelResolutionInput) -> Result<ResolvedModel, PolicyDenyReason> {
    let provider = normalize_provider_key(&input.provider);
    if provider.is_empty() {
        return Err(PolicyDenyReason::ModelNotAllowed);
    }
    let Some(model) = non_empty_trimmed(input.requested_model.as_deref())
        .or_else(|| non_empty_trimmed(input.default_model.as_deref()))
    else {
        return Err(PolicyDenyReason::ModelNotAllowed);
    };
    if !allowlist_has_pair(&input.allowlist, &provider, model) {
        return Err(PolicyDenyReason::ModelNotAllowed);
    }
    let requested_account = input.requested_account.account.trim();
    if input.requested_account.ready {
        if !requested_account.is_empty()
            && allowlist_has_triple(&input.allowlist, &provider, model, requested_account)
        {
            return Ok(ResolvedModel {
                provider,
                model: model.to_string(),
                account: requested_account.to_string(),
                used_backup: false,
            });
        }
        return Err(PolicyDenyReason::ModelNotAllowed);
    }
    if input.backup_switch_enabled {
        for candidate in &input.backup_accounts {
            let candidate_account = candidate.account.trim();
            if candidate.ready
                && !candidate_account.is_empty()
                && allowlist_has_triple(&input.allowlist, &provider, model, candidate_account)
            {
                return Ok(ResolvedModel {
                    provider,
                    model: model.to_string(),
                    account: candidate_account.to_string(),
                    used_backup: true,
                });
            }
        }
    }
    Err(PolicyDenyReason::AccountUnavailable)
}

pub fn normalize_slash_path(raw: &str) -> String {
    let replaced = raw.trim().replace('\\', "/");
    let trimmed = replaced.trim_end_matches('/');
    if trimmed.is_empty() && replaced.starts_with('/') {
        "/".to_string()
    } else {
        trimmed.to_string()
    }
}

pub fn fold_path_case(raw: &str) -> String {
    raw.to_lowercase()
}

pub fn path_equals_or_under_folded(target_folded: &str, dir_folded: &str) -> bool {
    if dir_folded.is_empty() || dir_folded == "/" {
        return false;
    }
    if target_folded == dir_folded {
        return true;
    }
    target_folded
        .strip_prefix(dir_folded)
        .is_some_and(|rest| rest.starts_with('/'))
}

pub fn is_protected_write_target_allowing_agent_flow(
    path: &str,
    protected_login_dirs: &[String],
    allow_agent_flow_segment: bool,
) -> bool {
    let norm = normalize_slash_path(path);
    if norm.is_empty() {
        return false;
    }
    for segment in norm.split('/') {
        if segment == ".." {
            return true;
        }
        let seg_lower = fold_path_case(segment);
        if allow_agent_flow_segment && seg_lower == ".agent-flow" {
            continue;
        }
        if PROTECTED_DIR_SEGMENTS
            .iter()
            .any(|protected| seg_lower == *protected)
        {
            return true;
        }
    }
    let norm_lower = fold_path_case(&norm);
    for dir in protected_login_dirs {
        let norm_dir = normalize_slash_path(dir);
        let dir_lower = fold_path_case(&norm_dir);
        if path_equals_or_under_folded(&norm_lower, &dir_lower) {
            return true;
        }
    }
    false
}

pub fn is_protected_write_target(path: &str, protected_login_dirs: &[String]) -> bool {
    is_protected_write_target_allowing_agent_flow(path, protected_login_dirs, false)
}

pub fn has_protected_write_target(input: &ProtectedPathInput) -> bool {
    input.resolution_failed
        || input
            .resolved_write_targets
            .iter()
            .any(|target| is_protected_write_target(target, &input.protected_login_dirs))
}

pub fn effective_autonomy(input: &AutonomyInput) -> (AutonomyLevel, ApprovalAskPolicy) {
    let ceiling = policy_scalars::execution_ceiling(
        input.owner_cap.rank(),
        input.unattended_cap.rank(),
        input.attended,
        input.is_blackbox,
    );
    let rank = policy_scalars::effective_autonomy_rank(
        input.requested.rank(),
        input.shape_cap.rank(),
        ceiling,
        input.parent_cap.rank(),
        input.grant == ElevationGrant::Owner,
    );
    let level = match rank {
        n if n == AutonomyLevel::Full.rank() => AutonomyLevel::Full,
        n if n == AutonomyLevel::WorkspaceAuto.rank() => AutonomyLevel::WorkspaceAuto,
        swarm_scalars::SUPERVISED => AutonomyLevel::Supervised,
        _ => AutonomyLevel::ReadOnly,
    };
    let ask = if input.attended {
        ApprovalAskPolicy::Owner
    } else {
        ApprovalAskPolicy::Reject
    };
    (level, ask)
}

pub const fn provider_contract_decision(input: &ProviderContractInput) -> Option<PolicyDenyReason> {
    if input.forwards_credentials {
        Some(PolicyDenyReason::CredentialForwardingForbidden)
    } else if input.completion_spoofing {
        Some(PolicyDenyReason::CompletionSpoofingForbidden)
    } else if input.cross_parent_control {
        Some(PolicyDenyReason::PermissionEscalationDenied)
    } else if input.unsupported {
        Some(PolicyDenyReason::ProviderContractUnsupported)
    } else {
        None
    }
}

pub fn effective_policy(input: &PolicyInput) -> PolicyDecision {
    if let Some(reason) = stop_decision(&input.stop) {
        return PolicyDecision::Deny(reason);
    }
    let resolved_model = match &input.target {
        PolicyModelTarget::Provider(model_input)
        | PolicyModelTarget::ProviderWithoutReadOnly(model_input) => {
            if let Err(reason) = provider_decision(&model_input.provider, &input.disabled_providers)
            {
                return PolicyDecision::Deny(reason);
            }
            if let Some(reason) = provider_contract_decision(&input.provider_contract) {
                return PolicyDecision::Deny(reason);
            }
            match resolve_model(model_input) {
                Ok(resolved) => Some(resolved),
                Err(reason) => return PolicyDecision::Deny(reason),
            }
        }
        PolicyModelTarget::AfPinned { provider, model } => {
            if let Some(req_provider) = provider.as_deref()
                && let Err(reason) = provider_decision(req_provider, &input.disabled_providers)
            {
                return PolicyDecision::Deny(reason);
            }
            if let Some(model_input) = model {
                if let Err(reason) =
                    provider_decision(&model_input.provider, &input.disabled_providers)
                {
                    return PolicyDecision::Deny(reason);
                }
                match resolve_model(model_input) {
                    Ok(resolved) => Some(resolved),
                    Err(reason) => return PolicyDecision::Deny(reason),
                }
            } else {
                None
            }
        }
    };
    if has_protected_write_target(&input.protected_paths) {
        return PolicyDecision::Deny(PolicyDenyReason::ProtectedPath);
    }
    let (autonomy, ask) = effective_autonomy(&input.autonomy);
    if autonomy == AutonomyLevel::ReadOnly
        && matches!(input.target, PolicyModelTarget::ProviderWithoutReadOnly(_))
    {
        return PolicyDecision::Deny(PolicyDenyReason::ReadOnlyUnavailable);
    }
    PolicyDecision::Allow {
        resolved_model,
        autonomy,
        ask,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    fn sample_allowlist() -> Vec<AllowlistEntry> {
        vec![
            AllowlistEntry {
                provider: "claude".to_string(),
                model: "claude-sonnet-4-6".to_string(),
                account: "acct-primary".to_string(),
            },
            AllowlistEntry {
                provider: "claude".to_string(),
                model: "claude-sonnet-4-6".to_string(),
                account: "acct-backup".to_string(),
            },
        ]
    }

    fn sample_model_input() -> ModelResolutionInput {
        ModelResolutionInput {
            provider: "claude".to_string(),
            requested_model: Some("claude-sonnet-4-6".to_string()),
            default_model: None,
            requested_account: AccountCandidate {
                account: "acct-primary".to_string(),
                ready: true,
            },
            backup_switch_enabled: true,
            backup_accounts: vec![AccountCandidate {
                account: "acct-backup".to_string(),
                ready: true,
            }],
            allowlist: sample_allowlist(),
        }
    }

    fn sample_autonomy_input() -> AutonomyInput {
        AutonomyInput {
            requested: AutonomyLevel::WorkspaceAuto,
            owner_cap: AutonomyLevel::Full,
            unattended_cap: AutonomyLevel::Supervised,
            shape_cap: AutonomyLevel::Full,
            parent_cap: AutonomyLevel::Full,
            grant: ElevationGrant::Owner,
            attended: true,
            is_blackbox: false,
        }
    }

    #[test]
    fn provider_contract_decision_follows_order_2a_codes_and_statuses() {
        let all = ProviderContractInput {
            forwards_credentials: true,
            completion_spoofing: true,
            cross_parent_control: true,
            unsupported: true,
        };
        let steps = [
            (all, "credential_forwarding_forbidden", 403),
            (
                ProviderContractInput {
                    forwards_credentials: false,
                    ..all
                },
                "completion_spoofing_forbidden",
                403,
            ),
            (
                ProviderContractInput {
                    forwards_credentials: false,
                    completion_spoofing: false,
                    ..all
                },
                "permission_escalation_denied",
                403,
            ),
            (
                ProviderContractInput {
                    unsupported: true,
                    ..ProviderContractInput::default()
                },
                "provider_contract_unsupported",
                409,
            ),
        ];
        for (input, code, status) in steps {
            let reason = provider_contract_decision(&input).expect("contract violation denies");
            assert_eq!(reason.as_str(), code);
            assert_eq!(reason.http_status(), Some(status));
            assert!(!reason.is_stop_reason());
        }
        assert_eq!(
            provider_contract_decision(&ProviderContractInput::default()),
            None
        );

        let mut input = PolicyInput {
            stop: StopInput {
                host_mode: HostMode::Normal,
                estop: false,
                scope_paused: false,
                project_paused: false,
            },
            disabled_providers: vec!["claude".to_string()],
            target: PolicyModelTarget::Provider(sample_model_input()),
            protected_paths: ProtectedPathInput::default(),
            autonomy: sample_autonomy_input(),
            provider_contract: all,
        };
        assert_eq!(
            effective_policy(&input),
            PolicyDecision::Deny(PolicyDenyReason::ProviderDisabled)
        );
        input.disabled_providers.clear();
        assert_eq!(
            effective_policy(&input),
            PolicyDecision::Deny(PolicyDenyReason::CredentialForwardingForbidden)
        );
        input.provider_contract = ProviderContractInput::default();
        input.autonomy.parent_cap = AutonomyLevel::ReadOnly;
        let PolicyDecision::Allow { autonomy, .. } = effective_policy(&input) else {
            panic!("conforming provider above parent cap must narrow, not deny");
        };
        assert_eq!(autonomy, AutonomyLevel::ReadOnly);
    }

    #[test]
    fn stop_decision_preserves_precedence_and_deny_codes() {
        let all_on = StopInput {
            host_mode: HostMode::BootHold,
            estop: true,
            scope_paused: true,
            project_paused: true,
        };
        assert_eq!(stop_decision(&all_on), Some(PolicyDenyReason::HostBootHold));
        assert_eq!(PolicyDenyReason::HostBootHold.as_str(), "host_boot_hold");
        assert_eq!(PolicyDenyReason::HostBootHold.http_status(), Some(409));

        let estop = StopInput {
            host_mode: HostMode::Normal,
            ..all_on
        };
        assert_eq!(stop_decision(&estop), Some(PolicyDenyReason::EstopActive));
        assert_eq!(PolicyDenyReason::EstopActive.as_str(), "estop_active");
        assert_eq!(PolicyDenyReason::EstopActive.http_status(), Some(403));
        assert_eq!(PolicyDenyReason::AccountUnavailable.http_status(), None);

        let scope = StopInput {
            estop: false,
            ..estop
        };
        assert_eq!(stop_decision(&scope), Some(PolicyDenyReason::ScopePaused));
        assert_eq!(PolicyDenyReason::ScopePaused.as_str(), "scope_paused");

        let project = StopInput {
            scope_paused: false,
            ..scope
        };
        assert_eq!(
            stop_decision(&project),
            Some(PolicyDenyReason::ProjectPaused)
        );
        assert_eq!(PolicyDenyReason::ProjectPaused.as_str(), "project_paused");

        let clear = StopInput::default();
        assert_eq!(stop_decision(&clear), None);

        assert!(PolicyDenyReason::HostBootHold.is_stop_reason());
        assert!(PolicyDenyReason::EstopActive.is_stop_reason());
        assert!(PolicyDenyReason::ScopePaused.is_stop_reason());
        assert!(PolicyDenyReason::ProjectPaused.is_stop_reason());
        assert!(!PolicyDenyReason::ProviderDisabled.is_stop_reason());
        assert!(!PolicyDenyReason::ModelNotAllowed.is_stop_reason());
        assert!(!PolicyDenyReason::AccountUnavailable.is_stop_reason());
        assert!(!PolicyDenyReason::ProtectedPath.is_stop_reason());

        assert_eq!(stop_sweep(false, false), StopSweepDecision::Leave);
        assert_eq!(stop_sweep(false, true), StopSweepDecision::Leave);
        assert_eq!(stop_sweep(true, true), StopSweepDecision::Leave);
        assert_eq!(stop_sweep(true, false), StopSweepDecision::Interrupt);
    }

    #[test]
    fn provider_decision_denies_disabled_without_fallback() {
        let disabled = vec!["codex".to_string(), "claude-code".to_string()];
        assert_eq!(
            provider_decision("claude", &disabled),
            Err(PolicyDenyReason::ProviderDisabled)
        );
        assert_eq!(
            provider_decision("CODEX", &disabled),
            Err(PolicyDenyReason::ProviderDisabled)
        );
        assert_eq!(
            provider_decision("antigravity", &disabled),
            Ok("agy".to_string())
        );
        assert_eq!(
            provider_decision("", &disabled),
            Err(PolicyDenyReason::ProviderDisabled)
        );
    }

    #[test]
    fn resolve_model_enforces_allowlist_default_fill_and_backup_opt_in() {
        let mut input = sample_model_input();
        assert_eq!(
            resolve_model(&input),
            Ok(ResolvedModel {
                provider: "claude".to_string(),
                model: "claude-sonnet-4-6".to_string(),
                account: "acct-primary".to_string(),
                used_backup: false,
            })
        );

        input.requested_model = None;
        input.default_model = Some("claude-sonnet-4-6".to_string());
        assert!(resolve_model(&input).is_ok());

        input.default_model = None;
        assert_eq!(
            resolve_model(&input),
            Err(PolicyDenyReason::ModelNotAllowed)
        );

        input.requested_model = Some("claude-opus-4-6".to_string());
        assert_eq!(
            resolve_model(&input),
            Err(PolicyDenyReason::ModelNotAllowed)
        );

        input.requested_model = Some("claude-sonnet-4-6".to_string());
        input.requested_account.ready = false;
        assert_eq!(
            resolve_model(&input),
            Ok(ResolvedModel {
                provider: "claude".to_string(),
                model: "claude-sonnet-4-6".to_string(),
                account: "acct-backup".to_string(),
                used_backup: true,
            })
        );

        input.backup_switch_enabled = false;
        assert_eq!(
            resolve_model(&input),
            Err(PolicyDenyReason::AccountUnavailable)
        );

        input.backup_switch_enabled = true;
        input.backup_accounts = vec![AccountCandidate {
            account: "acct-unlisted".to_string(),
            ready: true,
        }];
        assert_eq!(
            resolve_model(&input),
            Err(PolicyDenyReason::AccountUnavailable)
        );
    }

    #[test]
    fn protected_paths_detect_git_agent_flow_credentials_login_dirs_and_traversal() {
        let login_dirs = vec![
            "/Users/alice/.claude".to_string(),
            "/Users/alice/.codex".to_string(),
            "/Users/alice/.gemini/antigravity-cli".to_string(),
        ];
        assert!(is_protected_write_target("/repo/.git/config", &login_dirs));
        assert!(is_protected_write_target("/repo/.GIT/HEAD", &login_dirs));
        assert!(is_protected_write_target("/repo/.Git/Config", &login_dirs));
        assert!(is_protected_write_target(
            "/repo/a/../.git/config",
            &login_dirs
        ));
        assert!(is_protected_write_target("a/../.git/config", &login_dirs));
        assert!(is_protected_write_target(
            "/repo/.agent-flow/ledger.jsonl",
            &login_dirs
        ));
        assert!(is_protected_write_target(
            "/repo/.Agent-Flow/state.json",
            &login_dirs
        ));
        assert!(is_protected_write_target(
            "/Users/alice/.ssh/id_ed25519",
            &login_dirs
        ));
        assert!(is_protected_write_target(
            "/Users/alice/.SSH/authorized_keys",
            &login_dirs
        ));
        assert!(is_protected_write_target(
            "/Users/alice/.aws/credentials",
            &login_dirs
        ));
        assert!(is_protected_write_target(
            "/Users/alice/.AWS/config",
            &login_dirs
        ));
        assert!(is_protected_write_target(
            "/Users/alice/.claude/.credentials.json",
            &login_dirs
        ));
        assert!(is_protected_write_target(
            "/Users/alice/.CLAUDE/settings.json",
            &login_dirs
        ));
        assert!(is_protected_write_target("/repo/../escape", &login_dirs));
        assert!(!is_protected_write_target("/repo/src/main.rs", &login_dirs));
        assert!(!is_protected_write_target("/repo/.gitignore", &login_dirs));
        assert!(!is_protected_write_target(
            "/repo/.github/workflows/ci.yml",
            &login_dirs
        ));
        assert!(!is_protected_write_target(
            "/Users/alice/.claude-notes/a.md",
            &login_dirs
        ));
    }

    #[test]
    fn step_approval_decision_blocks_rejection_and_advances_approval() {
        let rej = step_approval_decision(false);
        assert_eq!(rej, StepApprovalDecision::Reject);
        assert!(!rej.advances());
        assert_eq!(rej.step_status(), "rejected");

        let ok = step_approval_decision(true);
        assert_eq!(ok, StepApprovalDecision::Advance);
        assert!(ok.advances());
        assert_eq!(ok.step_status(), "succeeded");
    }

    #[test]
    fn effective_autonomy_clamps_all_layers_and_blackbox_cap() {
        let mut input = sample_autonomy_input();
        input.requested = AutonomyLevel::Full;
        assert_eq!(
            effective_autonomy(&input),
            (AutonomyLevel::Full, ApprovalAskPolicy::Owner)
        );

        input.is_blackbox = true;
        assert_eq!(
            effective_autonomy(&input),
            (AutonomyLevel::WorkspaceAuto, ApprovalAskPolicy::Owner)
        );

        input.is_blackbox = false;
        input.grant = ElevationGrant::RequestBody;
        assert_eq!(
            effective_autonomy(&input),
            (AutonomyLevel::Supervised, ApprovalAskPolicy::Owner)
        );

        input.grant = ElevationGrant::MobileStandard;
        assert_eq!(
            effective_autonomy(&input),
            (AutonomyLevel::Supervised, ApprovalAskPolicy::Owner)
        );

        input.grant = ElevationGrant::Owner;
        input.attended = false;
        input.unattended_cap = AutonomyLevel::ReadOnly;
        assert_eq!(
            effective_autonomy(&input),
            (AutonomyLevel::ReadOnly, ApprovalAskPolicy::Reject)
        );
    }

    #[test]
    fn effective_policy_follows_contract_order_and_af_pinned_rules() {
        let mut input = PolicyInput {
            stop: StopInput {
                host_mode: HostMode::Normal,
                estop: true,
                scope_paused: false,
                project_paused: false,
            },
            disabled_providers: vec!["claude".to_string()],
            target: PolicyModelTarget::Provider(sample_model_input()),
            protected_paths: ProtectedPathInput {
                resolved_write_targets: vec!["/repo/.git/config".to_string()],
                protected_login_dirs: Vec::new(),
                resolution_failed: false,
            },
            autonomy: sample_autonomy_input(),
            provider_contract: Default::default(),
        };
        assert_eq!(
            effective_policy(&input),
            PolicyDecision::Deny(PolicyDenyReason::EstopActive)
        );

        input.stop.estop = false;
        assert_eq!(
            effective_policy(&input),
            PolicyDecision::Deny(PolicyDenyReason::ProviderDisabled)
        );

        input.disabled_providers.clear();
        assert_eq!(
            effective_policy(&input),
            PolicyDecision::Deny(PolicyDenyReason::ProtectedPath)
        );

        input.protected_paths.resolved_write_targets.clear();
        assert_eq!(
            effective_policy(&input),
            PolicyDecision::Allow {
                resolved_model: Some(ResolvedModel {
                    provider: "claude".to_string(),
                    model: "claude-sonnet-4-6".to_string(),
                    account: "acct-primary".to_string(),
                    used_backup: false,
                }),
                autonomy: AutonomyLevel::WorkspaceAuto,
                ask: ApprovalAskPolicy::Owner,
            }
        );

        input.target = PolicyModelTarget::ProviderWithoutReadOnly(sample_model_input());
        assert!(matches!(
            effective_policy(&input),
            PolicyDecision::Allow { .. }
        ));
        input.autonomy.shape_cap = AutonomyLevel::ReadOnly;
        assert_eq!(
            effective_policy(&input),
            PolicyDecision::Deny(PolicyDenyReason::ReadOnlyUnavailable)
        );
        input.stop.estop = true;
        assert_eq!(
            effective_policy(&input),
            PolicyDecision::Deny(PolicyDenyReason::EstopActive)
        );

        let af_pinned = PolicyInput {
            stop: StopInput::default(),
            disabled_providers: vec!["codex".to_string()],
            target: PolicyModelTarget::AfPinned {
                provider: None,
                model: None,
            },
            protected_paths: ProtectedPathInput::default(),
            autonomy: sample_autonomy_input(),
            provider_contract: Default::default(),
        };
        assert_eq!(
            effective_policy(&af_pinned),
            PolicyDecision::Allow {
                resolved_model: None,
                autonomy: AutonomyLevel::WorkspaceAuto,
                ask: ApprovalAskPolicy::Owner,
            }
        );

        let af_pinned_disabled = PolicyInput {
            target: PolicyModelTarget::AfPinned {
                provider: Some("codex".to_string()),
                model: None,
            },
            ..af_pinned
        };
        assert_eq!(
            effective_policy(&af_pinned_disabled),
            PolicyDecision::Deny(PolicyDenyReason::ProviderDisabled)
        );
    }
}
