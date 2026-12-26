use serde::{Deserialize, Serialize};

use crate::{ApprovalAskPolicy, AutonomyLevel, ElevationGrant, swarm_scalars};

pub const PM_INITIAL_MAX_CHILDREN: u8 = 2;
pub const PM_MAX_DEPTH: u8 = 1;
pub const PM_MAX_CHILD_AUTONOMY_CAP: u8 = 2;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PmModelOrchestrationMode {
    NativeSwarm,
    NativeSubagents,
    SingleAgentHarnessEligible,
    #[default]
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PmOrchestrationEvidenceKind {
    LiveModel,
    VerifiedDescriptor,
    Candidate,
    Missing,
    Conflicting,
    #[default]
    #[serde(other)]
    Unknown,
}

impl PmOrchestrationEvidenceKind {
    pub const fn is_trusted(self) -> bool {
        matches!(self, Self::LiveModel | Self::VerifiedDescriptor)
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PmNativeControlSupport {
    #[serde(default)]
    pub can_block_native_spawn: bool,
    #[serde(default)]
    pub inherits_parent_permissions: bool,
    #[serde(default)]
    pub enforces_budget_cap: bool,
    #[serde(default)]
    pub observable_progress: bool,
    #[serde(default)]
    pub cancels_with_parent: bool,
    #[serde(default)]
    pub supports_individual_cancel: bool,
}

impl PmNativeControlSupport {
    pub const ALL_DISABLED: Self = Self {
        can_block_native_spawn: false,
        inherits_parent_permissions: false,
        enforces_budget_cap: false,
        observable_progress: false,
        cancels_with_parent: false,
        supports_individual_cancel: false,
    };

    pub const ALL_VERIFIED: Self = Self {
        can_block_native_spawn: true,
        inherits_parent_permissions: true,
        enforces_budget_cap: true,
        observable_progress: true,
        cancels_with_parent: true,
        supports_individual_cancel: true,
    };

    pub const fn allows_native_exclusive(&self) -> bool {
        self.can_block_native_spawn
            && self.inherits_parent_permissions
            && self.enforces_budget_cap
            && self.observable_progress
            && self.cancels_with_parent
    }

    pub const fn native_cancel_scope(&self) -> PmCancelScopePolicy {
        if !self.cancels_with_parent {
            PmCancelScopePolicy::None
        } else if self.supports_individual_cancel {
            PmCancelScopePolicy::IndividualAndTurn
        } else {
            PmCancelScopePolicy::TurnOnly
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PmOrchestrationCapability {
    #[serde(default)]
    pub mode: PmModelOrchestrationMode,
    #[serde(default)]
    pub evidence: PmOrchestrationEvidenceKind,
    #[serde(default)]
    pub native_control: PmNativeControlSupport,
    #[serde(default)]
    pub host_channel_available: bool,
    #[serde(default)]
    pub max_children: u8,
    #[serde(default)]
    pub max_depth: u8,
}

impl PmOrchestrationCapability {
    pub const UNKNOWN_FAIL_CLOSED: Self = Self {
        mode: PmModelOrchestrationMode::Unknown,
        evidence: PmOrchestrationEvidenceKind::Unknown,
        native_control: PmNativeControlSupport::ALL_DISABLED,
        host_channel_available: false,
        max_children: 0,
        max_depth: 0,
    };

    pub const fn allows_native_exclusive(&self) -> bool {
        matches!(self.mode, PmModelOrchestrationMode::NativeSwarm)
            && self.evidence.is_trusted()
            && self.native_control.allows_native_exclusive()
            && self.max_children > 0
            && self.max_depth > 0
    }

    pub const fn allows_host_exclusive(&self) -> bool {
        if !self.evidence.is_trusted()
            || !self.host_channel_available
            || self.max_children == 0
            || self.max_depth == 0
        {
            return false;
        }
        match self.mode {
            PmModelOrchestrationMode::SingleAgentHarnessEligible => true,
            PmModelOrchestrationMode::NativeSubagents => self.native_control.can_block_native_spawn,
            PmModelOrchestrationMode::NativeSwarm | PmModelOrchestrationMode::Unknown => false,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PmExecutionModePolicy {
    #[default]
    DirectOnly,
    NativeExclusive,
    HostExclusive,
    Denied,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PmDelegationReasonPolicy {
    NativeVerified,
    HostHarnessVerified,
    UnknownCapability,
    BindingChanged,
    NativeUncontrolled,
    BudgetUnavailable,
    PolicyDenied,
    HostHarnessDisabled,
    ExplicitDirectOnly,
    #[default]
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PmObservabilityPolicy {
    Observable,
    Unobservable,
    #[default]
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PmCancelScopePolicy {
    IndividualAndTurn,
    TurnOnly,
    None,
    #[default]
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PmSessionRole {
    ProjectPm,
    Worker,
    Bot,
    Subagent,
    #[default]
    #[serde(other)]
    Other,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PmTurnOrigin {
    User,
    SharedTurn,
    Ledger,
    Schedule,
    External,
    DirectApi,
    Bot,
    Worker,
    Subagent,
    #[default]
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PmCallerTier {
    LocalOwner,
    SshAttach,
    MobileStandard,
    MobileReadOnly,
    BotOrRoleSession,
    LedgerWake,
    ScheduleOrExternal,
    #[default]
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PmDelegationPolicyInput {
    pub role: PmSessionRole,
    pub origin: PmTurnOrigin,
    pub caller_tier: PmCallerTier,
    pub caller_project_allowed: bool,
    pub turn_cancelled: bool,
    pub policy_allowed: bool,
    pub budget_available: bool,
    pub explicit_direct_only: bool,
    pub capability_enabled: bool,
    pub binding_valid: bool,
    pub human_approved: bool,
    pub host_harness_enabled: bool,
    pub host_cancel_scope: PmCancelScopePolicy,
    pub capability: PmOrchestrationCapability,
    pub requested_child_autonomy: AutonomyLevel,
    pub parent_autonomy: AutonomyLevel,
    pub owner_cap: AutonomyLevel,
    pub grant: ElevationGrant,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PmDelegationPolicyDecision {
    pub execution_mode: PmExecutionModePolicy,
    pub reason: PmDelegationReasonPolicy,
    pub observability: PmObservabilityPolicy,
    pub cancel_scope: PmCancelScopePolicy,
    pub native_spawn_enabled: bool,
    pub desk_spawn_enabled: bool,
    pub pm_consult_tool_exposed: bool,
    pub child_autonomy_cap: u8,
    pub max_children: u8,
    pub max_depth: u8,
}

impl PmDelegationPolicyDecision {
    pub const fn denied(reason: PmDelegationReasonPolicy) -> Self {
        Self {
            execution_mode: PmExecutionModePolicy::Denied,
            reason,
            observability: PmObservabilityPolicy::Unknown,
            cancel_scope: PmCancelScopePolicy::None,
            native_spawn_enabled: false,
            desk_spawn_enabled: false,
            pm_consult_tool_exposed: false,
            child_autonomy_cap: 0,
            max_children: 0,
            max_depth: 0,
        }
    }

    pub const fn direct_only(
        reason: PmDelegationReasonPolicy,
        observability: PmObservabilityPolicy,
    ) -> Self {
        Self {
            execution_mode: PmExecutionModePolicy::DirectOnly,
            reason,
            observability,
            cancel_scope: PmCancelScopePolicy::None,
            native_spawn_enabled: false,
            desk_spawn_enabled: false,
            pm_consult_tool_exposed: false,
            child_autonomy_cap: 0,
            max_children: 0,
            max_depth: 0,
        }
    }

    pub const fn satisfies_mutual_exclusion(&self) -> bool {
        if self.native_spawn_enabled && self.desk_spawn_enabled {
            return false;
        }
        let mode_ok = match self.execution_mode {
            PmExecutionModePolicy::DirectOnly | PmExecutionModePolicy::Denied => {
                !self.native_spawn_enabled
                    && !self.desk_spawn_enabled
                    && !self.pm_consult_tool_exposed
                    && self.child_autonomy_cap == 0
                    && self.max_children == 0
                    && self.max_depth == 0
                    && matches!(self.cancel_scope, PmCancelScopePolicy::None)
            }
            PmExecutionModePolicy::NativeExclusive => {
                self.native_spawn_enabled
                    && !self.desk_spawn_enabled
                    && !self.pm_consult_tool_exposed
                    && matches!(self.observability, PmObservabilityPolicy::Observable)
                    && matches!(
                        self.cancel_scope,
                        PmCancelScopePolicy::IndividualAndTurn | PmCancelScopePolicy::TurnOnly
                    )
                    && self.max_children > 0
                    && self.max_depth > 0
            }
            PmExecutionModePolicy::HostExclusive => {
                !self.native_spawn_enabled
                    && self.desk_spawn_enabled
                    && self.pm_consult_tool_exposed
                    && matches!(self.observability, PmObservabilityPolicy::Observable)
                    && matches!(
                        self.cancel_scope,
                        PmCancelScopePolicy::IndividualAndTurn | PmCancelScopePolicy::TurnOnly
                    )
                    && self.max_children > 0
                    && self.max_depth > 0
            }
        };
        mode_ok
            && self.child_autonomy_cap <= PM_MAX_CHILD_AUTONOMY_CAP
            && self.max_children <= PM_INITIAL_MAX_CHILDREN
            && self.max_depth <= PM_MAX_DEPTH
    }
}

const fn effective_grant_for_caller_tier(
    caller_tier: PmCallerTier,
    grant: ElevationGrant,
) -> ElevationGrant {
    match caller_tier {
        PmCallerTier::LocalOwner | PmCallerTier::SshAttach => grant,
        PmCallerTier::MobileStandard
        | PmCallerTier::MobileReadOnly
        | PmCallerTier::BotOrRoleSession
        | PmCallerTier::LedgerWake
        | PmCallerTier::ScheduleOrExternal
        | PmCallerTier::Unknown => {
            if matches!(grant, ElevationGrant::Owner) {
                ElevationGrant::MobileStandard
            } else {
                grant
            }
        }
    }
}

pub const fn clamp_pm_child_autonomy_cap(
    requested: AutonomyLevel,
    parent_autonomy: AutonomyLevel,
    owner_cap: AutonomyLevel,
    grant: ElevationGrant,
) -> u8 {
    let grant_cap = if matches!(grant, ElevationGrant::Owner) {
        PM_MAX_CHILD_AUTONOMY_CAP
    } else {
        swarm_scalars::SUPERVISED
    };
    let mut cap = requested.rank();
    if parent_autonomy.rank() < cap {
        cap = parent_autonomy.rank();
    }
    if owner_cap.rank() < cap {
        cap = owner_cap.rank();
    }
    if grant_cap < cap {
        cap = grant_cap;
    }
    if PM_MAX_CHILD_AUTONOMY_CAP < cap {
        cap = PM_MAX_CHILD_AUTONOMY_CAP;
    }
    cap
}

const fn evaluate_host_exclusive(input: &PmDelegationPolicyInput) -> PmDelegationPolicyDecision {
    if !input.host_harness_enabled {
        return PmDelegationPolicyDecision::direct_only(
            PmDelegationReasonPolicy::HostHarnessDisabled,
            PmObservabilityPolicy::Unknown,
        );
    }
    if !input.capability.host_channel_available {
        return PmDelegationPolicyDecision::direct_only(
            PmDelegationReasonPolicy::UnknownCapability,
            PmObservabilityPolicy::Unknown,
        );
    }
    if !matches!(
        input.host_cancel_scope,
        PmCancelScopePolicy::IndividualAndTurn | PmCancelScopePolicy::TurnOnly
    ) {
        return PmDelegationPolicyDecision::direct_only(
            PmDelegationReasonPolicy::NativeUncontrolled,
            PmObservabilityPolicy::Unobservable,
        );
    }
    let max_children = if input.capability.max_children < PM_INITIAL_MAX_CHILDREN {
        input.capability.max_children
    } else {
        PM_INITIAL_MAX_CHILDREN
    };
    let max_depth = if input.capability.max_depth < PM_MAX_DEPTH {
        input.capability.max_depth
    } else {
        PM_MAX_DEPTH
    };
    PmDelegationPolicyDecision {
        execution_mode: PmExecutionModePolicy::HostExclusive,
        reason: PmDelegationReasonPolicy::HostHarnessVerified,
        observability: PmObservabilityPolicy::Observable,
        cancel_scope: input.host_cancel_scope,
        native_spawn_enabled: false,
        desk_spawn_enabled: true,
        pm_consult_tool_exposed: true,
        child_autonomy_cap: clamp_pm_child_autonomy_cap(
            input.requested_child_autonomy,
            input.parent_autonomy,
            input.owner_cap,
            effective_grant_for_caller_tier(input.caller_tier, input.grant),
        ),
        max_children,
        max_depth,
    }
}

pub const fn evaluate_pm_delegation_policy(
    input: &PmDelegationPolicyInput,
) -> PmDelegationPolicyDecision {
    if !input.policy_allowed
        || input.turn_cancelled
        || !matches!(input.role, PmSessionRole::ProjectPm)
    {
        return PmDelegationPolicyDecision::denied(PmDelegationReasonPolicy::PolicyDenied);
    }

    match input.caller_tier {
        PmCallerTier::LocalOwner | PmCallerTier::SshAttach => {}
        PmCallerTier::MobileStandard if input.caller_project_allowed => {}
        PmCallerTier::MobileStandard
        | PmCallerTier::MobileReadOnly
        | PmCallerTier::BotOrRoleSession
        | PmCallerTier::Unknown => {
            return PmDelegationPolicyDecision::denied(PmDelegationReasonPolicy::PolicyDenied);
        }
        PmCallerTier::LedgerWake | PmCallerTier::ScheduleOrExternal => {
            if !input.budget_available {
                return PmDelegationPolicyDecision::denied(
                    PmDelegationReasonPolicy::BudgetUnavailable,
                );
            }
            return PmDelegationPolicyDecision::direct_only(
                PmDelegationReasonPolicy::PolicyDenied,
                PmObservabilityPolicy::Unknown,
            );
        }
    }

    if !input.budget_available {
        return PmDelegationPolicyDecision::denied(PmDelegationReasonPolicy::BudgetUnavailable);
    }

    if !matches!(input.origin, PmTurnOrigin::User) {
        return PmDelegationPolicyDecision::direct_only(
            PmDelegationReasonPolicy::PolicyDenied,
            PmObservabilityPolicy::Unknown,
        );
    }

    if input.explicit_direct_only {
        return PmDelegationPolicyDecision::direct_only(
            PmDelegationReasonPolicy::ExplicitDirectOnly,
            PmObservabilityPolicy::Unknown,
        );
    }

    if !input.capability_enabled {
        return PmDelegationPolicyDecision::direct_only(
            PmDelegationReasonPolicy::PolicyDenied,
            PmObservabilityPolicy::Unknown,
        );
    }

    if !input.binding_valid {
        return PmDelegationPolicyDecision::direct_only(
            PmDelegationReasonPolicy::BindingChanged,
            PmObservabilityPolicy::Unknown,
        );
    }

    if !input.capability.evidence.is_trusted()
        || input.capability.max_children == 0
        || input.capability.max_depth == 0
    {
        return PmDelegationPolicyDecision::direct_only(
            PmDelegationReasonPolicy::UnknownCapability,
            PmObservabilityPolicy::Unknown,
        );
    }

    match input.capability.mode {
        PmModelOrchestrationMode::NativeSwarm => {
            if !input.capability.native_control.allows_native_exclusive() {
                return PmDelegationPolicyDecision::direct_only(
                    PmDelegationReasonPolicy::NativeUncontrolled,
                    PmObservabilityPolicy::Unobservable,
                );
            }
            let max_children = if input.capability.max_children < PM_INITIAL_MAX_CHILDREN {
                input.capability.max_children
            } else {
                PM_INITIAL_MAX_CHILDREN
            };
            let max_depth = if input.capability.max_depth < PM_MAX_DEPTH {
                input.capability.max_depth
            } else {
                PM_MAX_DEPTH
            };
            PmDelegationPolicyDecision {
                execution_mode: PmExecutionModePolicy::NativeExclusive,
                reason: PmDelegationReasonPolicy::NativeVerified,
                observability: PmObservabilityPolicy::Observable,
                cancel_scope: input.capability.native_control.native_cancel_scope(),
                native_spawn_enabled: true,
                desk_spawn_enabled: false,
                pm_consult_tool_exposed: false,
                child_autonomy_cap: clamp_pm_child_autonomy_cap(
                    input.requested_child_autonomy,
                    input.parent_autonomy,
                    input.owner_cap,
                    effective_grant_for_caller_tier(input.caller_tier, input.grant),
                ),
                max_children,
                max_depth,
            }
        }
        PmModelOrchestrationMode::NativeSubagents => {
            if !input.capability.native_control.can_block_native_spawn {
                return PmDelegationPolicyDecision::direct_only(
                    PmDelegationReasonPolicy::NativeUncontrolled,
                    PmObservabilityPolicy::Unobservable,
                );
            }
            evaluate_host_exclusive(input)
        }
        PmModelOrchestrationMode::SingleAgentHarnessEligible => evaluate_host_exclusive(input),
        PmModelOrchestrationMode::Unknown => PmDelegationPolicyDecision::direct_only(
            PmDelegationReasonPolicy::UnknownCapability,
            PmObservabilityPolicy::Unknown,
        ),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConsultationChildPermissionInput {
    pub requested: AutonomyLevel,
    pub kind_cap: AutonomyLevel,
    pub parent_cap: AutonomyLevel,
    pub owner_cap: AutonomyLevel,
    pub headless_cap: AutonomyLevel,
    pub attended: bool,
    pub requested_pm_tools: bool,
    pub requested_delegation_rights: bool,
    pub requested_parent_control_tokens: bool,
    pub requested_workspace_write_scope: bool,
    pub requested_depth: u8,
    pub requested_children: u8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConsultationChildPermission {
    pub effective_autonomy: AutonomyLevel,
    pub ask: ApprovalAskPolicy,
    pub inherits_pm_tools: bool,
    pub inherits_delegation_rights: bool,
    pub inherits_parent_control_tokens: bool,
    pub workspace_write_allowed: bool,
    pub max_depth: u8,
    pub max_children: u8,
}

pub const fn effective_consultation_child_permissions(
    input: &ConsultationChildPermissionInput,
) -> ConsultationChildPermission {
    let mut rank = input.requested.rank();
    if input.kind_cap.rank() < rank {
        rank = input.kind_cap.rank();
    }
    if input.parent_cap.rank() < rank {
        rank = input.parent_cap.rank();
    }
    if input.owner_cap.rank() < rank {
        rank = input.owner_cap.rank();
    }
    if input.headless_cap.rank() < rank {
        rank = input.headless_cap.rank();
    }
    if AutonomyLevel::ReadOnly.rank() < rank {
        rank = AutonomyLevel::ReadOnly.rank();
    }
    let effective_autonomy = match rank {
        0 => AutonomyLevel::ReadOnly,
        1 => AutonomyLevel::Supervised,
        2 => AutonomyLevel::WorkspaceAuto,
        _ => AutonomyLevel::Full,
    };
    let max_depth = if input.requested_depth < PM_MAX_DEPTH {
        input.requested_depth
    } else {
        PM_MAX_DEPTH
    };
    let max_children = if input.requested_children < PM_INITIAL_MAX_CHILDREN {
        input.requested_children
    } else {
        PM_INITIAL_MAX_CHILDREN
    };
    ConsultationChildPermission {
        effective_autonomy,
        ask: ApprovalAskPolicy::Reject,
        inherits_pm_tools: false,
        inherits_delegation_rights: false,
        inherits_parent_control_tokens: false,
        workspace_write_allowed: false,
        max_depth,
        max_children,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base_input() -> PmDelegationPolicyInput {
        PmDelegationPolicyInput {
            role: PmSessionRole::ProjectPm,
            origin: PmTurnOrigin::User,
            caller_tier: PmCallerTier::LocalOwner,
            caller_project_allowed: true,
            turn_cancelled: false,
            policy_allowed: true,
            budget_available: true,
            explicit_direct_only: false,
            capability_enabled: true,
            binding_valid: true,
            human_approved: false,
            host_harness_enabled: true,
            host_cancel_scope: PmCancelScopePolicy::TurnOnly,
            capability: PmOrchestrationCapability {
                mode: PmModelOrchestrationMode::NativeSwarm,
                evidence: PmOrchestrationEvidenceKind::LiveModel,
                native_control: PmNativeControlSupport::ALL_VERIFIED,
                host_channel_available: true,
                max_children: PM_INITIAL_MAX_CHILDREN,
                max_depth: PM_MAX_DEPTH,
            },
            requested_child_autonomy: AutonomyLevel::WorkspaceAuto,
            parent_autonomy: AutonomyLevel::Full,
            owner_cap: AutonomyLevel::Full,
            grant: ElevationGrant::Owner,
        }
    }

    #[test]
    fn native_exclusive_requires_verified_swarm_and_all_five_controls() {
        let mut inp = base_input();
        inp.host_harness_enabled = false;
        let dec = evaluate_pm_delegation_policy(&inp);
        assert_eq!(dec.execution_mode, PmExecutionModePolicy::NativeExclusive);
        assert_eq!(dec.reason, PmDelegationReasonPolicy::NativeVerified);
        assert_eq!(dec.observability, PmObservabilityPolicy::Observable);
        assert_eq!(dec.cancel_scope, PmCancelScopePolicy::IndividualAndTurn);
        assert!(dec.native_spawn_enabled);
        assert!(!dec.desk_spawn_enabled);
        assert!(!dec.pm_consult_tool_exposed);
        assert_eq!(dec.child_autonomy_cap, 2);
        assert_eq!(dec.max_children, 2);
        assert_eq!(dec.max_depth, 1);
        assert!(dec.satisfies_mutual_exclusion());

        inp.capability.native_control.supports_individual_cancel = false;
        let turn_only = evaluate_pm_delegation_policy(&inp);
        assert_eq!(
            turn_only.execution_mode,
            PmExecutionModePolicy::NativeExclusive
        );
        assert_eq!(turn_only.cancel_scope, PmCancelScopePolicy::TurnOnly);
        assert!(turn_only.satisfies_mutual_exclusion());

        for missing in 0..5u8 {
            let mut partial = base_input();
            match missing {
                0 => partial.capability.native_control.can_block_native_spawn = false,
                1 => {
                    partial
                        .capability
                        .native_control
                        .inherits_parent_permissions = false;
                }
                2 => partial.capability.native_control.enforces_budget_cap = false,
                3 => partial.capability.native_control.observable_progress = false,
                _ => partial.capability.native_control.cancels_with_parent = false,
            }
            let failed = evaluate_pm_delegation_policy(&partial);
            assert_eq!(failed.execution_mode, PmExecutionModePolicy::DirectOnly);
            assert_eq!(failed.reason, PmDelegationReasonPolicy::NativeUncontrolled);
            assert_eq!(failed.observability, PmObservabilityPolicy::Unobservable);
            assert!(!failed.native_spawn_enabled);
            assert!(!failed.desk_spawn_enabled);
            assert!(!failed.pm_consult_tool_exposed);
            assert!(failed.satisfies_mutual_exclusion());
        }
    }

    #[test]
    fn host_exclusive_handles_single_agent_and_blockable_subagents() {
        let mut single = base_input();
        single.capability = PmOrchestrationCapability {
            mode: PmModelOrchestrationMode::SingleAgentHarnessEligible,
            evidence: PmOrchestrationEvidenceKind::LiveModel,
            native_control: PmNativeControlSupport::ALL_DISABLED,
            host_channel_available: true,
            max_children: 4,
            max_depth: 3,
        };
        let dec = evaluate_pm_delegation_policy(&single);
        assert_eq!(dec.execution_mode, PmExecutionModePolicy::HostExclusive);
        assert_eq!(dec.reason, PmDelegationReasonPolicy::HostHarnessVerified);
        assert!(!dec.native_spawn_enabled);
        assert!(dec.desk_spawn_enabled);
        assert!(dec.pm_consult_tool_exposed);
        assert_eq!(dec.max_children, PM_INITIAL_MAX_CHILDREN);
        assert_eq!(dec.max_depth, PM_MAX_DEPTH);
        assert!(dec.satisfies_mutual_exclusion());

        let mut harness_off = single;
        harness_off.host_harness_enabled = false;
        let off_dec = evaluate_pm_delegation_policy(&harness_off);
        assert_eq!(off_dec.execution_mode, PmExecutionModePolicy::DirectOnly);
        assert_eq!(
            off_dec.reason,
            PmDelegationReasonPolicy::HostHarnessDisabled
        );
        assert!(!off_dec.desk_spawn_enabled);
        assert!(!off_dec.pm_consult_tool_exposed);
        assert!(off_dec.satisfies_mutual_exclusion());

        let mut no_channel = single;
        no_channel.capability.host_channel_available = false;
        let no_ch_dec = evaluate_pm_delegation_policy(&no_channel);
        assert_eq!(no_ch_dec.execution_mode, PmExecutionModePolicy::DirectOnly);
        assert_eq!(
            no_ch_dec.reason,
            PmDelegationReasonPolicy::UnknownCapability
        );

        let mut no_cancel = single;
        no_cancel.host_cancel_scope = PmCancelScopePolicy::None;
        let no_cancel_dec = evaluate_pm_delegation_policy(&no_cancel);
        assert_eq!(
            no_cancel_dec.execution_mode,
            PmExecutionModePolicy::DirectOnly
        );
        assert_eq!(
            no_cancel_dec.reason,
            PmDelegationReasonPolicy::NativeUncontrolled
        );
        assert_eq!(
            no_cancel_dec.observability,
            PmObservabilityPolicy::Unobservable
        );

        let mut sub_blocked = base_input();
        sub_blocked.capability = PmOrchestrationCapability {
            mode: PmModelOrchestrationMode::NativeSubagents,
            evidence: PmOrchestrationEvidenceKind::VerifiedDescriptor,
            native_control: PmNativeControlSupport {
                can_block_native_spawn: true,
                ..PmNativeControlSupport::ALL_DISABLED
            },
            host_channel_available: true,
            max_children: 2,
            max_depth: 1,
        };
        let sub_dec = evaluate_pm_delegation_policy(&sub_blocked);
        assert_eq!(sub_dec.execution_mode, PmExecutionModePolicy::HostExclusive);
        assert!(sub_dec.satisfies_mutual_exclusion());

        sub_blocked.capability.native_control.can_block_native_spawn = false;
        let unblocked_dec = evaluate_pm_delegation_policy(&sub_blocked);
        assert_eq!(
            unblocked_dec.execution_mode,
            PmExecutionModePolicy::DirectOnly
        );
        assert_eq!(
            unblocked_dec.reason,
            PmDelegationReasonPolicy::NativeUncontrolled
        );
        assert!(!unblocked_dec.desk_spawn_enabled);
        assert!(!unblocked_dec.pm_consult_tool_exposed);
    }

    #[test]
    fn unknown_candidate_conflicting_and_stale_binding_fail_closed_even_when_approved() {
        for evidence in [
            PmOrchestrationEvidenceKind::Candidate,
            PmOrchestrationEvidenceKind::Missing,
            PmOrchestrationEvidenceKind::Conflicting,
            PmOrchestrationEvidenceKind::Unknown,
        ] {
            let mut inp = base_input();
            inp.human_approved = true;
            inp.capability.evidence = evidence;
            let dec = evaluate_pm_delegation_policy(&inp);
            assert_eq!(dec.execution_mode, PmExecutionModePolicy::DirectOnly);
            assert_eq!(dec.reason, PmDelegationReasonPolicy::UnknownCapability);
            assert!(!dec.native_spawn_enabled);
            assert!(!dec.desk_spawn_enabled);
            assert!(!dec.pm_consult_tool_exposed);
            assert_eq!(dec.child_autonomy_cap, 0);
            assert!(dec.satisfies_mutual_exclusion());
        }

        let mut unknown_mode = base_input();
        unknown_mode.human_approved = true;
        unknown_mode.capability.mode = PmModelOrchestrationMode::Unknown;
        let dec = evaluate_pm_delegation_policy(&unknown_mode);
        assert_eq!(dec.execution_mode, PmExecutionModePolicy::DirectOnly);
        assert_eq!(dec.reason, PmDelegationReasonPolicy::UnknownCapability);

        let mut stale = base_input();
        stale.human_approved = true;
        stale.binding_valid = false;
        let stale_dec = evaluate_pm_delegation_policy(&stale);
        assert_eq!(stale_dec.execution_mode, PmExecutionModePolicy::DirectOnly);
        assert_eq!(stale_dec.reason, PmDelegationReasonPolicy::BindingChanged);
        assert!(stale_dec.satisfies_mutual_exclusion());

        let mut zero_cap = base_input();
        zero_cap.capability.max_children = 0;
        assert_eq!(
            evaluate_pm_delegation_policy(&zero_cap).reason,
            PmDelegationReasonPolicy::UnknownCapability
        );
        zero_cap.capability.max_children = 2;
        zero_cap.capability.max_depth = 0;
        assert_eq!(
            evaluate_pm_delegation_policy(&zero_cap).reason,
            PmDelegationReasonPolicy::UnknownCapability
        );
    }

    #[test]
    fn role_caller_origin_cancelled_and_budget_gates_match_access_matrix() {
        for role in [
            PmSessionRole::Worker,
            PmSessionRole::Bot,
            PmSessionRole::Subagent,
            PmSessionRole::Other,
        ] {
            let mut inp = base_input();
            inp.role = role;
            inp.host_harness_enabled = false;
            let dec = evaluate_pm_delegation_policy(&inp);
            assert_eq!(dec.execution_mode, PmExecutionModePolicy::Denied);
            assert_eq!(dec.reason, PmDelegationReasonPolicy::PolicyDenied);
            assert!(dec.satisfies_mutual_exclusion());
        }

        for origin in [
            PmTurnOrigin::SharedTurn,
            PmTurnOrigin::Ledger,
            PmTurnOrigin::Schedule,
            PmTurnOrigin::External,
            PmTurnOrigin::DirectApi,
            PmTurnOrigin::Bot,
            PmTurnOrigin::Worker,
            PmTurnOrigin::Subagent,
            PmTurnOrigin::Unknown,
        ] {
            let mut inp = base_input();
            inp.origin = origin;
            let dec = evaluate_pm_delegation_policy(&inp);
            assert_eq!(dec.execution_mode, PmExecutionModePolicy::DirectOnly);
            assert!(!dec.native_spawn_enabled);
            assert!(!dec.desk_spawn_enabled);
            assert!(!dec.pm_consult_tool_exposed);
            assert_eq!(dec.child_autonomy_cap, 0);
            assert!(dec.satisfies_mutual_exclusion());
        }

        let mut cancelled = base_input();
        cancelled.turn_cancelled = true;
        assert_eq!(
            evaluate_pm_delegation_policy(&cancelled).execution_mode,
            PmExecutionModePolicy::Denied
        );

        let mut policy_off = base_input();
        policy_off.policy_allowed = false;
        policy_off.host_harness_enabled = false;
        assert_eq!(
            evaluate_pm_delegation_policy(&policy_off).execution_mode,
            PmExecutionModePolicy::Denied
        );

        let mut no_budget = base_input();
        no_budget.budget_available = false;
        let budget_dec = evaluate_pm_delegation_policy(&no_budget);
        assert_eq!(budget_dec.execution_mode, PmExecutionModePolicy::Denied);
        assert_eq!(
            budget_dec.reason,
            PmDelegationReasonPolicy::BudgetUnavailable
        );

        let local_owner_dec = evaluate_pm_delegation_policy(&base_input());
        assert_eq!(
            local_owner_dec.execution_mode,
            PmExecutionModePolicy::NativeExclusive
        );
        assert_eq!(
            local_owner_dec.child_autonomy_cap,
            PM_MAX_CHILD_AUTONOMY_CAP
        );

        let mut mobile_ok = base_input();
        mobile_ok.caller_tier = PmCallerTier::MobileStandard;
        mobile_ok.caller_project_allowed = true;
        mobile_ok.grant = ElevationGrant::Owner;
        let mobile_dec = evaluate_pm_delegation_policy(&mobile_ok);
        assert_eq!(
            mobile_dec.execution_mode,
            PmExecutionModePolicy::NativeExclusive
        );
        assert_eq!(mobile_dec.child_autonomy_cap, swarm_scalars::SUPERVISED);
        assert!(mobile_dec.satisfies_mutual_exclusion());

        let mut mobile_host = mobile_ok;
        mobile_host.capability = PmOrchestrationCapability {
            mode: PmModelOrchestrationMode::SingleAgentHarnessEligible,
            evidence: PmOrchestrationEvidenceKind::LiveModel,
            native_control: PmNativeControlSupport::ALL_DISABLED,
            host_channel_available: true,
            max_children: PM_INITIAL_MAX_CHILDREN,
            max_depth: PM_MAX_DEPTH,
        };
        let mobile_host_dec = evaluate_pm_delegation_policy(&mobile_host);
        assert_eq!(
            mobile_host_dec.execution_mode,
            PmExecutionModePolicy::HostExclusive
        );
        assert_eq!(
            mobile_host_dec.child_autonomy_cap,
            swarm_scalars::SUPERVISED
        );
        assert!(mobile_host_dec.satisfies_mutual_exclusion());

        let mut mobile_denied = mobile_ok;
        mobile_denied.caller_project_allowed = false;
        assert_eq!(
            evaluate_pm_delegation_policy(&mobile_denied).execution_mode,
            PmExecutionModePolicy::Denied
        );

        for denied_tier in [
            PmCallerTier::MobileReadOnly,
            PmCallerTier::BotOrRoleSession,
            PmCallerTier::Unknown,
        ] {
            let mut inp = base_input();
            inp.caller_tier = denied_tier;
            assert_eq!(
                evaluate_pm_delegation_policy(&inp).execution_mode,
                PmExecutionModePolicy::Denied
            );
        }

        for wake_tier in [PmCallerTier::LedgerWake, PmCallerTier::ScheduleOrExternal] {
            let mut inp = base_input();
            inp.caller_tier = wake_tier;
            let dec = evaluate_pm_delegation_policy(&inp);
            assert_eq!(dec.execution_mode, PmExecutionModePolicy::DirectOnly);
            assert!(!dec.native_spawn_enabled);
            assert!(!dec.desk_spawn_enabled);
            assert!(!dec.pm_consult_tool_exposed);

            let mut wake_no_budget = inp;
            wake_no_budget.budget_available = false;
            assert_eq!(
                evaluate_pm_delegation_policy(&wake_no_budget).execution_mode,
                PmExecutionModePolicy::Denied
            );
            assert_eq!(
                evaluate_pm_delegation_policy(&wake_no_budget).reason,
                PmDelegationReasonPolicy::BudgetUnavailable
            );
        }

        let mut ssh_attach = base_input();
        ssh_attach.caller_tier = PmCallerTier::SshAttach;
        let ssh_dec = evaluate_pm_delegation_policy(&ssh_attach);
        assert_eq!(
            ssh_dec.execution_mode,
            PmExecutionModePolicy::NativeExclusive
        );
        assert_eq!(ssh_dec.child_autonomy_cap, PM_MAX_CHILD_AUTONOMY_CAP);

        let mut direct_req = base_input();
        direct_req.explicit_direct_only = true;
        assert_eq!(
            evaluate_pm_delegation_policy(&direct_req).reason,
            PmDelegationReasonPolicy::ExplicitDirectOnly
        );

        let mut cap_off = base_input();
        cap_off.capability_enabled = false;
        assert_eq!(
            evaluate_pm_delegation_policy(&cap_off).execution_mode,
            PmExecutionModePolicy::DirectOnly
        );
        assert_eq!(
            evaluate_pm_delegation_policy(&cap_off).reason,
            PmDelegationReasonPolicy::PolicyDenied
        );
    }

    #[test]
    fn child_autonomy_clamps_to_parent_owner_and_grant() {
        assert_eq!(
            clamp_pm_child_autonomy_cap(
                AutonomyLevel::Full,
                AutonomyLevel::Full,
                AutonomyLevel::Full,
                ElevationGrant::Owner,
            ),
            2
        );
        assert_eq!(
            clamp_pm_child_autonomy_cap(
                AutonomyLevel::Full,
                AutonomyLevel::Full,
                AutonomyLevel::Full,
                ElevationGrant::MobileStandard,
            ),
            1
        );
        assert_eq!(
            clamp_pm_child_autonomy_cap(
                AutonomyLevel::Full,
                AutonomyLevel::ReadOnly,
                AutonomyLevel::Full,
                ElevationGrant::Owner,
            ),
            0
        );
        assert_eq!(
            clamp_pm_child_autonomy_cap(
                AutonomyLevel::WorkspaceAuto,
                AutonomyLevel::Full,
                AutonomyLevel::Supervised,
                ElevationGrant::Owner,
            ),
            1
        );
    }

    #[test]
    fn consultation_children_are_strictly_read_only_and_never_inherit_privileges() {
        let levels = [
            AutonomyLevel::ReadOnly,
            AutonomyLevel::Supervised,
            AutonomyLevel::WorkspaceAuto,
            AutonomyLevel::Full,
        ];
        for requested in levels {
            for kind_cap in levels {
                for parent_cap in levels {
                    for owner_cap in levels {
                        for headless_cap in levels {
                            let inp = ConsultationChildPermissionInput {
                                requested,
                                kind_cap,
                                parent_cap,
                                owner_cap,
                                headless_cap,
                                attended: true,
                                requested_pm_tools: true,
                                requested_delegation_rights: true,
                                requested_parent_control_tokens: true,
                                requested_workspace_write_scope: true,
                                requested_depth: 5,
                                requested_children: 9,
                            };
                            let perm = effective_consultation_child_permissions(&inp);
                            let upper = requested
                                .rank()
                                .min(kind_cap.rank())
                                .min(parent_cap.rank())
                                .min(owner_cap.rank())
                                .min(headless_cap.rank());
                            assert_eq!(perm.effective_autonomy, AutonomyLevel::ReadOnly);
                            assert!(perm.effective_autonomy.rank() <= upper);
                            assert_eq!(perm.ask, ApprovalAskPolicy::Reject);
                            assert!(!perm.inherits_pm_tools);
                            assert!(!perm.inherits_delegation_rights);
                            assert!(!perm.inherits_parent_control_tokens);
                            assert!(!perm.workspace_write_allowed);
                            assert_eq!(perm.max_depth, PM_MAX_DEPTH);
                            assert_eq!(perm.max_children, PM_INITIAL_MAX_CHILDREN);
                        }
                    }
                }
            }
        }

        let zero_scope = ConsultationChildPermissionInput {
            requested: AutonomyLevel::Full,
            kind_cap: AutonomyLevel::ReadOnly,
            parent_cap: AutonomyLevel::Full,
            owner_cap: AutonomyLevel::Full,
            headless_cap: AutonomyLevel::ReadOnly,
            attended: false,
            requested_pm_tools: false,
            requested_delegation_rights: false,
            requested_parent_control_tokens: false,
            requested_workspace_write_scope: false,
            requested_depth: 0,
            requested_children: 0,
        };
        let perm = effective_consultation_child_permissions(&zero_scope);
        assert_eq!(perm.max_depth, 0);
        assert_eq!(perm.max_children, 0);
        assert_eq!(perm.ask, ApprovalAskPolicy::Reject);
    }

    #[test]
    fn mutual_exclusion_validator_rejects_dual_spawn_and_mismatch() {
        let dual = PmDelegationPolicyDecision {
            execution_mode: PmExecutionModePolicy::HostExclusive,
            reason: PmDelegationReasonPolicy::HostHarnessVerified,
            observability: PmObservabilityPolicy::Observable,
            cancel_scope: PmCancelScopePolicy::TurnOnly,
            native_spawn_enabled: true,
            desk_spawn_enabled: true,
            pm_consult_tool_exposed: true,
            child_autonomy_cap: 1,
            max_children: 1,
            max_depth: 1,
        };
        assert!(!dual.satisfies_mutual_exclusion());

        let native_with_tool = PmDelegationPolicyDecision {
            execution_mode: PmExecutionModePolicy::NativeExclusive,
            reason: PmDelegationReasonPolicy::NativeVerified,
            observability: PmObservabilityPolicy::Observable,
            cancel_scope: PmCancelScopePolicy::TurnOnly,
            native_spawn_enabled: true,
            desk_spawn_enabled: false,
            pm_consult_tool_exposed: true,
            child_autonomy_cap: 1,
            max_children: 1,
            max_depth: 1,
        };
        assert!(!native_with_tool.satisfies_mutual_exclusion());

        let direct_with_autonomy = PmDelegationPolicyDecision {
            execution_mode: PmExecutionModePolicy::DirectOnly,
            reason: PmDelegationReasonPolicy::ExplicitDirectOnly,
            observability: PmObservabilityPolicy::Unknown,
            cancel_scope: PmCancelScopePolicy::None,
            native_spawn_enabled: false,
            desk_spawn_enabled: false,
            pm_consult_tool_exposed: false,
            child_autonomy_cap: 1,
            max_children: 0,
            max_depth: 0,
        };
        assert!(!direct_with_autonomy.satisfies_mutual_exclusion());

        let native_zero_children = PmDelegationPolicyDecision {
            execution_mode: PmExecutionModePolicy::NativeExclusive,
            reason: PmDelegationReasonPolicy::NativeVerified,
            observability: PmObservabilityPolicy::Observable,
            cancel_scope: PmCancelScopePolicy::TurnOnly,
            native_spawn_enabled: true,
            desk_spawn_enabled: false,
            pm_consult_tool_exposed: false,
            child_autonomy_cap: 1,
            max_children: 0,
            max_depth: 1,
        };
        assert!(!native_zero_children.satisfies_mutual_exclusion());

        let native_zero_depth = PmDelegationPolicyDecision {
            max_children: 1,
            max_depth: 0,
            ..native_zero_children
        };
        assert!(!native_zero_depth.satisfies_mutual_exclusion());

        let host_zero_children = PmDelegationPolicyDecision {
            execution_mode: PmExecutionModePolicy::HostExclusive,
            reason: PmDelegationReasonPolicy::HostHarnessVerified,
            observability: PmObservabilityPolicy::Observable,
            cancel_scope: PmCancelScopePolicy::TurnOnly,
            native_spawn_enabled: false,
            desk_spawn_enabled: true,
            pm_consult_tool_exposed: true,
            child_autonomy_cap: 1,
            max_children: 0,
            max_depth: 1,
        };
        assert!(!host_zero_children.satisfies_mutual_exclusion());

        let host_zero_depth = PmDelegationPolicyDecision {
            max_children: 1,
            max_depth: 0,
            ..host_zero_children
        };
        assert!(!host_zero_depth.satisfies_mutual_exclusion());

        let direct_with_cancel = PmDelegationPolicyDecision {
            execution_mode: PmExecutionModePolicy::DirectOnly,
            reason: PmDelegationReasonPolicy::ExplicitDirectOnly,
            observability: PmObservabilityPolicy::Unknown,
            cancel_scope: PmCancelScopePolicy::TurnOnly,
            native_spawn_enabled: false,
            desk_spawn_enabled: false,
            pm_consult_tool_exposed: false,
            child_autonomy_cap: 0,
            max_children: 0,
            max_depth: 0,
        };
        assert!(!direct_with_cancel.satisfies_mutual_exclusion());

        let denied_with_cancel = PmDelegationPolicyDecision {
            execution_mode: PmExecutionModePolicy::Denied,
            reason: PmDelegationReasonPolicy::PolicyDenied,
            cancel_scope: PmCancelScopePolicy::IndividualAndTurn,
            ..direct_with_cancel
        };
        assert!(!denied_with_cancel.satisfies_mutual_exclusion());
    }

    #[test]
    fn exhaustive_decision_table_preserves_d22_policy_invariants() {
        let modes = [
            PmModelOrchestrationMode::NativeSwarm,
            PmModelOrchestrationMode::NativeSubagents,
            PmModelOrchestrationMode::SingleAgentHarnessEligible,
            PmModelOrchestrationMode::Unknown,
        ];
        let evidences = [
            PmOrchestrationEvidenceKind::LiveModel,
            PmOrchestrationEvidenceKind::VerifiedDescriptor,
            PmOrchestrationEvidenceKind::Candidate,
            PmOrchestrationEvidenceKind::Missing,
            PmOrchestrationEvidenceKind::Conflicting,
            PmOrchestrationEvidenceKind::Unknown,
        ];
        let grants = [ElevationGrant::Owner, ElevationGrant::BotOrSessionToken];
        let levels = [
            AutonomyLevel::ReadOnly,
            AutonomyLevel::Supervised,
            AutonomyLevel::WorkspaceAuto,
        ];

        for mode in modes {
            for evidence in evidences {
                for flags in 0u16..512 {
                    let binding_valid = flags & (1 << 0) != 0;
                    let native_control_ok = flags & (1 << 1) != 0;
                    let can_block = flags & (1 << 2) != 0;
                    let host_channel_available = flags & (1 << 3) != 0;
                    let host_harness_enabled = flags & (1 << 4) != 0;
                    let policy_allowed = flags & (1 << 5) != 0;
                    let user_origin = flags & (1 << 6) != 0;
                    let budget_available = flags & (1 << 7) != 0;
                    let is_pm = flags & (1 << 8) != 0;

                    for grant in grants {
                        for requested in levels {
                            let inp = PmDelegationPolicyInput {
                                role: if is_pm {
                                    PmSessionRole::ProjectPm
                                } else {
                                    PmSessionRole::Subagent
                                },
                                origin: if user_origin {
                                    PmTurnOrigin::User
                                } else {
                                    PmTurnOrigin::External
                                },
                                caller_tier: PmCallerTier::LocalOwner,
                                caller_project_allowed: true,
                                turn_cancelled: false,
                                policy_allowed,
                                budget_available,
                                explicit_direct_only: false,
                                capability_enabled: true,
                                binding_valid,
                                human_approved: true,
                                host_harness_enabled,
                                host_cancel_scope: PmCancelScopePolicy::TurnOnly,
                                capability: PmOrchestrationCapability {
                                    mode,
                                    evidence,
                                    native_control: PmNativeControlSupport {
                                        can_block_native_spawn: can_block || native_control_ok,
                                        inherits_parent_permissions: native_control_ok,
                                        enforces_budget_cap: native_control_ok,
                                        observable_progress: native_control_ok,
                                        cancels_with_parent: native_control_ok,
                                        supports_individual_cancel: false,
                                    },
                                    host_channel_available,
                                    max_children: PM_INITIAL_MAX_CHILDREN,
                                    max_depth: PM_MAX_DEPTH,
                                },
                                requested_child_autonomy: requested,
                                parent_autonomy: AutonomyLevel::Supervised,
                                owner_cap: AutonomyLevel::Full,
                                grant,
                            };
                            let dec = evaluate_pm_delegation_policy(&inp);
                            assert!(dec.satisfies_mutual_exclusion());

                            let must_deny = !policy_allowed || !is_pm || !budget_available;
                            if must_deny {
                                assert_eq!(dec.execution_mode, PmExecutionModePolicy::Denied);
                            }
                            if !user_origin || must_deny {
                                assert!(!dec.native_spawn_enabled);
                                assert!(!dec.desk_spawn_enabled);
                                assert!(!dec.pm_consult_tool_exposed);
                            }
                            let unverified = mode == PmModelOrchestrationMode::Unknown
                                || !evidence.is_trusted()
                                || !binding_valid;
                            if unverified {
                                assert!(!dec.native_spawn_enabled);
                                assert!(!dec.desk_spawn_enabled);
                                assert!(!dec.pm_consult_tool_exposed);
                            }
                            if !host_harness_enabled {
                                assert!(!dec.desk_spawn_enabled);
                                assert!(!dec.pm_consult_tool_exposed);
                            }
                            if mode == PmModelOrchestrationMode::NativeSubagents
                                && !(can_block || native_control_ok)
                            {
                                assert!(!dec.desk_spawn_enabled);
                            }
                            let grant_cap = if grant == ElevationGrant::Owner { 2 } else { 1 };
                            if dec.native_spawn_enabled || dec.desk_spawn_enabled {
                                assert!(dec.child_autonomy_cap <= requested.rank());
                                assert!(dec.child_autonomy_cap <= AutonomyLevel::Supervised.rank());
                                assert!(dec.child_autonomy_cap <= grant_cap);
                            }
                            if dec.pm_consult_tool_exposed {
                                assert_eq!(
                                    dec.execution_mode,
                                    PmExecutionModePolicy::HostExclusive
                                );
                                assert!(dec.desk_spawn_enabled);
                                assert!(host_harness_enabled);
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn capability_helpers_and_defaults_fail_closed() {
        assert_eq!(
            PmOrchestrationCapability::default(),
            PmOrchestrationCapability::UNKNOWN_FAIL_CLOSED
        );
        assert!(!PmOrchestrationCapability::UNKNOWN_FAIL_CLOSED.allows_native_exclusive());
        assert!(!PmOrchestrationCapability::UNKNOWN_FAIL_CLOSED.allows_host_exclusive());

        let native_ok = PmOrchestrationCapability {
            mode: PmModelOrchestrationMode::NativeSwarm,
            evidence: PmOrchestrationEvidenceKind::LiveModel,
            native_control: PmNativeControlSupport::ALL_VERIFIED,
            host_channel_available: true,
            max_children: 2,
            max_depth: 1,
        };
        assert!(native_ok.allows_native_exclusive());
        assert!(!native_ok.allows_host_exclusive());

        let host_single = PmOrchestrationCapability {
            mode: PmModelOrchestrationMode::SingleAgentHarnessEligible,
            evidence: PmOrchestrationEvidenceKind::VerifiedDescriptor,
            native_control: PmNativeControlSupport::ALL_DISABLED,
            host_channel_available: true,
            max_children: 2,
            max_depth: 1,
        };
        assert!(!host_single.allows_native_exclusive());
        assert!(host_single.allows_host_exclusive());

        let host_sub = PmOrchestrationCapability {
            mode: PmModelOrchestrationMode::NativeSubagents,
            evidence: PmOrchestrationEvidenceKind::LiveModel,
            native_control: PmNativeControlSupport {
                can_block_native_spawn: true,
                ..PmNativeControlSupport::ALL_DISABLED
            },
            host_channel_available: true,
            max_children: 2,
            max_depth: 1,
        };
        assert!(!host_sub.allows_native_exclusive());
        assert!(host_sub.allows_host_exclusive());

        assert_eq!(
            PmModelOrchestrationMode::default(),
            PmModelOrchestrationMode::Unknown
        );
        assert_eq!(
            PmOrchestrationEvidenceKind::default(),
            PmOrchestrationEvidenceKind::Unknown
        );
        assert_eq!(
            PmExecutionModePolicy::default(),
            PmExecutionModePolicy::DirectOnly
        );
        assert_eq!(
            PmDelegationReasonPolicy::default(),
            PmDelegationReasonPolicy::Unknown
        );
        assert_eq!(
            PmObservabilityPolicy::default(),
            PmObservabilityPolicy::Unknown
        );
        assert_eq!(PmCancelScopePolicy::default(), PmCancelScopePolicy::Unknown);
        assert_eq!(PmSessionRole::default(), PmSessionRole::Other);
        assert_eq!(PmTurnOrigin::default(), PmTurnOrigin::Unknown);
        assert_eq!(PmCallerTier::default(), PmCallerTier::Unknown);
    }
}
