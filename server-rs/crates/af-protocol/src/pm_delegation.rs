use std::collections::BTreeSet;
use std::fmt;

use serde::{Deserialize, Serialize};

pub const PM_ORCHESTRATION_CONTRACT_SCHEMA: u32 = 1;
pub const PM_AUTO_DELEGATION_CAPABILITY_ID: &str = "sessions.pm_auto_delegation";
pub const PM_CONSULT_TOOL_NAME: &str = "consult_read_only";
pub const PM_INITIAL_MAX_CHILDREN: u8 = 2;
pub const PM_MAX_DEPTH: u8 = 1;
pub const PM_MAX_CHILD_AUTONOMY_CAP: u8 = 2;
pub const CONSULT_MAX_QUESTIONS: usize = 2;
pub const CONSULT_MAX_REF_BYTES: usize = 64;
pub const CONSULT_MAX_QUESTION_BYTES: usize = 2_000;
pub const CONSULT_MAX_SCOPE_REFS: usize = 16;
pub const CONSULT_MAX_SCOPE_REF_BYTES: usize = 256;
pub const CONSULT_MAX_EXPECTED_BENEFIT_BYTES: usize = 500;
pub const CONSULT_MAX_RESPONSE_BYTES: usize = 4_096;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModelOrchestrationMode {
    NativeSwarm,
    NativeSubagents,
    SingleAgentHarnessEligible,
    #[default]
    #[serde(other)]
    Unknown,
}

impl ModelOrchestrationMode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::NativeSwarm => "native_swarm",
            Self::NativeSubagents => "native_subagents",
            Self::SingleAgentHarnessEligible => "single_agent_harness_eligible",
            Self::Unknown => "unknown",
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OrchestrationEvidenceKind {
    LiveModel,
    VerifiedDescriptor,
    Candidate,
    #[default]
    #[serde(other)]
    Unknown,
}

impl OrchestrationEvidenceKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::LiveModel => "live_model",
            Self::VerifiedDescriptor => "verified_descriptor",
            Self::Candidate => "candidate",
            Self::Unknown => "unknown",
        }
    }

    pub const fn is_trusted(self) -> bool {
        matches!(self, Self::LiveModel | Self::VerifiedDescriptor)
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NativeControlSupport {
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

impl NativeControlSupport {
    pub const ALL_DISABLED: Self = Self {
        can_block_native_spawn: false,
        inherits_parent_permissions: false,
        enforces_budget_cap: false,
        observable_progress: false,
        cancels_with_parent: false,
        supports_individual_cancel: false,
    };

    pub const fn allows_native_exclusive(&self) -> bool {
        self.can_block_native_spawn
            && self.inherits_parent_permissions
            && self.enforces_budget_cap
            && self.observable_progress
            && self.cancels_with_parent
    }

    pub const fn native_cancel_scope(&self) -> PmCancelScope {
        if !self.cancels_with_parent {
            PmCancelScope::None
        } else if self.supports_individual_cancel {
            PmCancelScope::IndividualAndTurn
        } else {
            PmCancelScope::TurnOnly
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationCapability {
    #[serde(default)]
    pub mode: ModelOrchestrationMode,
    #[serde(default)]
    pub evidence: OrchestrationEvidenceKind,
    #[serde(default)]
    pub native_control: NativeControlSupport,
    #[serde(default)]
    pub host_channel_available: bool,
    #[serde(default)]
    pub max_children: u8,
    #[serde(default)]
    pub max_depth: u8,
}

impl OrchestrationCapability {
    pub const UNKNOWN_FAIL_CLOSED: Self = Self {
        mode: ModelOrchestrationMode::Unknown,
        evidence: OrchestrationEvidenceKind::Unknown,
        native_control: NativeControlSupport::ALL_DISABLED,
        host_channel_available: false,
        max_children: 0,
        max_depth: 0,
    };

    pub const fn allows_native_exclusive(&self) -> bool {
        matches!(self.mode, ModelOrchestrationMode::NativeSwarm)
            && self.evidence.is_trusted()
            && self.native_control.allows_native_exclusive()
    }

    pub const fn allows_host_exclusive(&self) -> bool {
        if !self.evidence.is_trusted() || !self.host_channel_available {
            return false;
        }
        match self.mode {
            ModelOrchestrationMode::SingleAgentHarnessEligible => true,
            ModelOrchestrationMode::NativeSubagents => self.native_control.can_block_native_spawn,
            ModelOrchestrationMode::NativeSwarm | ModelOrchestrationMode::Unknown => false,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PmExecutionMode {
    #[default]
    DirectOnly,
    NativeExclusive,
    HostExclusive,
    Denied,
}

impl PmExecutionMode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::DirectOnly => "direct_only",
            Self::NativeExclusive => "native_exclusive",
            Self::HostExclusive => "host_exclusive",
            Self::Denied => "denied",
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PmDelegationReason {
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

impl PmDelegationReason {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::NativeVerified => "native_verified",
            Self::HostHarnessVerified => "host_harness_verified",
            Self::UnknownCapability => "unknown_capability",
            Self::BindingChanged => "binding_changed",
            Self::NativeUncontrolled => "native_uncontrolled",
            Self::BudgetUnavailable => "budget_unavailable",
            Self::PolicyDenied => "policy_denied",
            Self::HostHarnessDisabled => "host_harness_disabled",
            Self::ExplicitDirectOnly => "explicit_direct_only",
            Self::Unknown => "unknown",
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PmObservability {
    Observable,
    Unobservable,
    #[default]
    #[serde(other)]
    Unknown,
}

impl PmObservability {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Observable => "observable",
            Self::Unobservable => "unobservable",
            Self::Unknown => "unknown",
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PmCancelScope {
    IndividualAndTurn,
    TurnOnly,
    None,
    #[default]
    #[serde(other)]
    Unknown,
}

impl PmCancelScope {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::IndividualAndTurn => "individual_and_turn",
            Self::TurnOnly => "turn_only",
            Self::None => "none",
            Self::Unknown => "unknown",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PmDelegationValidationError {
    MutualExclusionViolated,
    ChildAutonomyCapExceeded,
    NonZeroAutonomyWithoutSpawn,
    ActiveChildrenWithoutSpawn,
    ActiveChildrenExceeded,
    ExecutionModeMismatch,
    EmptyQuestions,
    TooManyQuestions,
    InvalidQuestionRef,
    DuplicateQuestionRef,
    EmptyQuestionText,
    QuestionTooLong,
    QuestionContainsNul,
    EmptyScopeRefs,
    TooManyScopeRefs,
    InvalidScopeRef,
    EmptyExpectedBenefit,
    ExpectedBenefitTooLong,
    ExpectedBenefitContainsNul,
}

impl PmDelegationValidationError {
    pub const fn code(self) -> &'static str {
        match self {
            Self::MutualExclusionViolated => "mutual_exclusion_violated",
            Self::ChildAutonomyCapExceeded => "child_autonomy_cap_exceeded",
            Self::NonZeroAutonomyWithoutSpawn => "non_zero_autonomy_without_spawn",
            Self::ActiveChildrenWithoutSpawn => "active_children_without_spawn",
            Self::ActiveChildrenExceeded => "active_children_exceeded",
            Self::ExecutionModeMismatch => "execution_mode_mismatch",
            Self::EmptyQuestions => "empty_questions",
            Self::TooManyQuestions => "too_many_questions",
            Self::InvalidQuestionRef => "invalid_question_ref",
            Self::DuplicateQuestionRef => "duplicate_question_ref",
            Self::EmptyQuestionText => "empty_question_text",
            Self::QuestionTooLong => "question_too_long",
            Self::QuestionContainsNul => "question_contains_nul",
            Self::EmptyScopeRefs => "empty_scope_refs",
            Self::TooManyScopeRefs => "too_many_scope_refs",
            Self::InvalidScopeRef => "invalid_scope_ref",
            Self::EmptyExpectedBenefit => "empty_expected_benefit",
            Self::ExpectedBenefitTooLong => "expected_benefit_too_long",
            Self::ExpectedBenefitContainsNul => "expected_benefit_contains_nul",
        }
    }
}

impl fmt::Display for PmDelegationValidationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.code())
    }
}

impl std::error::Error for PmDelegationValidationError {}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PmTurnDelegationSummary {
    #[serde(default)]
    pub execution_mode: PmExecutionMode,
    #[serde(default)]
    pub reason: PmDelegationReason,
    #[serde(default)]
    pub observability: PmObservability,
    #[serde(default)]
    pub cancel_scope: PmCancelScope,
    #[serde(default)]
    pub native_spawn_enabled: bool,
    #[serde(default)]
    pub desk_spawn_enabled: bool,
    #[serde(default)]
    pub child_autonomy_cap: u8,
    #[serde(default)]
    pub active_children: u8,
}

impl PmTurnDelegationSummary {
    pub const fn direct_only(reason: PmDelegationReason) -> Self {
        Self {
            execution_mode: PmExecutionMode::DirectOnly,
            reason,
            observability: PmObservability::Unknown,
            cancel_scope: PmCancelScope::None,
            native_spawn_enabled: false,
            desk_spawn_enabled: false,
            child_autonomy_cap: 0,
            active_children: 0,
        }
    }

    pub fn validate(&self) -> Result<(), PmDelegationValidationError> {
        if self.native_spawn_enabled && self.desk_spawn_enabled {
            return Err(PmDelegationValidationError::MutualExclusionViolated);
        }
        let expected_match = match self.execution_mode {
            PmExecutionMode::DirectOnly | PmExecutionMode::Denied => {
                !self.native_spawn_enabled && !self.desk_spawn_enabled
            }
            PmExecutionMode::NativeExclusive => {
                self.native_spawn_enabled && !self.desk_spawn_enabled
            }
            PmExecutionMode::HostExclusive => !self.native_spawn_enabled && self.desk_spawn_enabled,
        };
        if !expected_match {
            return Err(PmDelegationValidationError::ExecutionModeMismatch);
        }
        if self.child_autonomy_cap > PM_MAX_CHILD_AUTONOMY_CAP {
            return Err(PmDelegationValidationError::ChildAutonomyCapExceeded);
        }
        if !self.native_spawn_enabled && !self.desk_spawn_enabled {
            if self.child_autonomy_cap != 0 {
                return Err(PmDelegationValidationError::NonZeroAutonomyWithoutSpawn);
            }
            if self.active_children != 0 {
                return Err(PmDelegationValidationError::ActiveChildrenWithoutSpawn);
            }
        }
        if self.active_children > PM_INITIAL_MAX_CHILDREN {
            return Err(PmDelegationValidationError::ActiveChildrenExceeded);
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ConsultReadOnlyQuestion {
    #[serde(rename = "ref")]
    pub ref_id: String,
    pub question: String,
    pub scope_refs: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ConsultReadOnlyRequest {
    pub questions: Vec<ConsultReadOnlyQuestion>,
    pub expected_benefit: String,
}

fn is_valid_ref_id(raw: &str) -> bool {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed != raw || trimmed.len() > CONSULT_MAX_REF_BYTES {
        return false;
    }
    trimmed
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b':'))
}

impl ConsultReadOnlyRequest {
    pub fn validate(&self) -> Result<(), PmDelegationValidationError> {
        if self.questions.is_empty() {
            return Err(PmDelegationValidationError::EmptyQuestions);
        }
        if self.questions.len() > CONSULT_MAX_QUESTIONS {
            return Err(PmDelegationValidationError::TooManyQuestions);
        }
        let mut seen_refs = BTreeSet::new();
        for item in &self.questions {
            if !is_valid_ref_id(&item.ref_id) {
                return Err(PmDelegationValidationError::InvalidQuestionRef);
            }
            if !seen_refs.insert(item.ref_id.as_str()) {
                return Err(PmDelegationValidationError::DuplicateQuestionRef);
            }
            let question = item.question.trim();
            if question.is_empty() {
                return Err(PmDelegationValidationError::EmptyQuestionText);
            }
            if item.question.contains('\0') {
                return Err(PmDelegationValidationError::QuestionContainsNul);
            }
            if item.question.len() > CONSULT_MAX_QUESTION_BYTES {
                return Err(PmDelegationValidationError::QuestionTooLong);
            }
            if item.scope_refs.is_empty() {
                return Err(PmDelegationValidationError::EmptyScopeRefs);
            }
            if item.scope_refs.len() > CONSULT_MAX_SCOPE_REFS {
                return Err(PmDelegationValidationError::TooManyScopeRefs);
            }
            for scope_ref in &item.scope_refs {
                let trimmed = scope_ref.trim();
                if trimmed.is_empty()
                    || scope_ref.contains('\0')
                    || scope_ref.len() > CONSULT_MAX_SCOPE_REF_BYTES
                {
                    return Err(PmDelegationValidationError::InvalidScopeRef);
                }
            }
        }
        let benefit = self.expected_benefit.trim();
        if benefit.is_empty() {
            return Err(PmDelegationValidationError::EmptyExpectedBenefit);
        }
        if self.expected_benefit.contains('\0') {
            return Err(PmDelegationValidationError::ExpectedBenefitContainsNul);
        }
        if self.expected_benefit.len() > CONSULT_MAX_EXPECTED_BENEFIT_BYTES {
            return Err(PmDelegationValidationError::ExpectedBenefitTooLong);
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConsultReadOnlyOutcome {
    Completed,
    Cancelled,
    TimedOut,
    Denied,
    Failed,
    #[default]
    #[serde(other)]
    Unknown,
}

impl ConsultReadOnlyOutcome {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Completed => "completed",
            Self::Cancelled => "cancelled",
            Self::TimedOut => "timed_out",
            Self::Denied => "denied",
            Self::Failed => "failed",
            Self::Unknown => "unknown",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConsultReadOnlyResponse {
    pub outcome: ConsultReadOnlyOutcome,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub unverified_marker: String,
    #[serde(default)]
    pub child_count: u8,
    #[serde(default)]
    pub truncated: bool,
    #[serde(default)]
    pub persistent_card_created: bool,
    #[serde(default)]
    pub worktree_created: bool,
    #[serde(default)]
    pub coding_run_started: bool,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    const CAPABILITY_FIXTURE: &str = include_str!(
        "../../../../design/fixtures/pm-orchestration/v1/01-model-orchestration-capability.json"
    );
    const DECISION_FIXTURE: &str =
        include_str!("../../../../design/fixtures/pm-orchestration/v1/02-pm-turn-decision.json");
    const CONSULT_FIXTURE: &str = include_str!(
        "../../../../design/fixtures/pm-orchestration/v1/03-consult-read-only-tool.json"
    );
    const EXCLUSIVITY_FIXTURE: &str = include_str!(
        "../../../../design/fixtures/pm-orchestration/v1/04-native-vs-host-exclusivity.json"
    );
    const ACCESS_FIXTURE: &str = include_str!(
        "../../../../design/fixtures/pm-orchestration/v1/05-access-control-and-unknown.json"
    );

    #[test]
    fn all_fixtures_share_schema_and_capability_constants() {
        for (name, raw) in [
            ("01-model-orchestration-capability.json", CAPABILITY_FIXTURE),
            ("02-pm-turn-decision.json", DECISION_FIXTURE),
            ("03-consult-read-only-tool.json", CONSULT_FIXTURE),
            ("04-native-vs-host-exclusivity.json", EXCLUSIVITY_FIXTURE),
            ("05-access-control-and-unknown.json", ACCESS_FIXTURE),
        ] {
            let doc: Value = serde_json::from_str(raw).expect("fixture json");
            assert_eq!(
                doc["schema"].as_u64(),
                Some(u64::from(PM_ORCHESTRATION_CONTRACT_SCHEMA)),
                "schema mismatch in {name}"
            );
        }
    }

    #[test]
    fn model_orchestration_capability_fixture_and_fallbacks() {
        let doc: Value = serde_json::from_str(CAPABILITY_FIXTURE).expect("cap fixture");
        assert_eq!(
            doc["capabilityId"].as_str(),
            Some(PM_AUTO_DELEGATION_CAPABILITY_ID)
        );
        assert_eq!(doc["defaultCapabilityState"].as_str(), Some("disabled"));
        assert_eq!(
            OrchestrationCapability::default(),
            OrchestrationCapability::UNKNOWN_FAIL_CLOSED
        );
        assert!(!OrchestrationCapability::UNKNOWN_FAIL_CLOSED.allows_native_exclusive());
        assert!(!OrchestrationCapability::UNKNOWN_FAIL_CLOSED.allows_host_exclusive());

        let profiles = doc["profiles"].as_array().expect("profiles");
        assert!(profiles.len() >= 8);
        for profile in profiles {
            let name = profile["name"].as_str().expect("profile name");
            let cap: OrchestrationCapability =
                serde_json::from_value(profile["capability"].clone()).expect("cap parse");
            let roundtrip = serde_json::to_value(cap).expect("cap serialize");
            assert_eq!(roundtrip, profile["capability"], "roundtrip {name}");
            assert_eq!(
                cap.allows_native_exclusive(),
                profile["expectedAllowsNativeExclusive"]
                    .as_bool()
                    .expect("expected native"),
                "native check {name}"
            );
            assert_eq!(
                cap.allows_host_exclusive(),
                profile["expectedAllowsHostExclusive"]
                    .as_bool()
                    .expect("expected host"),
                "host check {name}"
            );
            if let Some(expected_scope) = profile["expectedCancelScope"].as_str() {
                assert_eq!(
                    cap.native_control.native_cancel_scope().as_str(),
                    expected_scope,
                    "cancel scope {name}"
                );
            }
        }

        let missing: OrchestrationCapability =
            serde_json::from_value(doc["missingAndFutureFallback"]["emptyObject"].clone())
                .expect("empty object parse");
        assert_eq!(missing, OrchestrationCapability::UNKNOWN_FAIL_CLOSED);
        assert!(!missing.allows_native_exclusive());
        assert!(!missing.allows_host_exclusive());

        let future: OrchestrationCapability =
            serde_json::from_value(doc["missingAndFutureFallback"]["futureUnknown"].clone())
                .expect("future unknown parse");
        assert_eq!(future.mode, ModelOrchestrationMode::Unknown);
        assert_eq!(future.evidence, OrchestrationEvidenceKind::Unknown);
        assert!(!future.allows_native_exclusive());
        assert!(!future.allows_host_exclusive());
    }

    #[test]
    fn pm_turn_decision_fixture_roundtrips_and_validates() {
        let doc: Value = serde_json::from_str(DECISION_FIXTURE).expect("decision fixture");
        let valid = doc["valid"].as_array().expect("valid array");
        assert!(valid.len() >= 10);
        for case in valid {
            let name = case["name"].as_str().expect("case name");
            let summary: PmTurnDelegationSummary =
                serde_json::from_value(case["summary"].clone()).expect("summary parse");
            assert!(summary.validate().is_ok(), "validate {name}");
            let roundtrip = serde_json::to_value(&summary).expect("summary serialize");
            assert_eq!(roundtrip, case["summary"], "roundtrip {name}");
        }

        let fwd = &doc["forwardCompat"];
        let reason: PmDelegationReason =
            serde_json::from_value(fwd["unknownReason"].clone()).expect("reason");
        assert_eq!(reason, PmDelegationReason::Unknown);
        let obs: PmObservability =
            serde_json::from_value(fwd["unknownObservability"].clone()).expect("obs");
        assert_eq!(obs, PmObservability::Unknown);
        let cancel: PmCancelScope =
            serde_json::from_value(fwd["unknownCancelScope"].clone()).expect("cancel");
        assert_eq!(cancel, PmCancelScope::Unknown);
    }

    #[test]
    fn consult_read_only_fixture_validates_positive_and_rejected_cases() {
        let doc: Value = serde_json::from_str(CONSULT_FIXTURE).expect("consult fixture");
        assert_eq!(doc["toolName"].as_str(), Some(PM_CONSULT_TOOL_NAME));
        assert_eq!(doc["maxDepth"].as_u64(), Some(u64::from(PM_MAX_DEPTH)));
        assert_eq!(
            doc["maxChildren"].as_u64(),
            Some(u64::from(PM_INITIAL_MAX_CHILDREN))
        );
        assert_eq!(
            doc["maxResponseBytes"].as_u64(),
            Some(CONSULT_MAX_RESPONSE_BYTES as u64)
        );
        assert_eq!(doc["annotations"]["readOnlyHint"].as_bool(), Some(false));
        assert_eq!(doc["annotations"]["destructiveHint"].as_bool(), Some(false));
        assert_eq!(doc["annotations"]["idempotentHint"].as_bool(), Some(false));
        assert_eq!(doc["annotations"]["openWorldHint"].as_bool(), Some(false));

        for case in doc["valid"].as_array().expect("valid array") {
            let name = case["name"].as_str().expect("case name");
            let req: ConsultReadOnlyRequest =
                serde_json::from_value(case["request"].clone()).expect("valid request parse");
            assert!(req.validate().is_ok(), "valid request {name}");
            assert_eq!(
                serde_json::to_value(&req).expect("req serialize"),
                case["request"],
                "req roundtrip {name}"
            );

            let resp: ConsultReadOnlyResponse =
                serde_json::from_value(case["response"].clone()).expect("valid response parse");
            assert!(!resp.persistent_card_created, "{name}");
            assert!(!resp.worktree_created, "{name}");
            assert!(!resp.coding_run_started, "{name}");
            assert!(resp.child_count <= PM_INITIAL_MAX_CHILDREN, "{name}");
            let serialized = serde_json::to_value(&resp).expect("resp serialize");
            assert_eq!(serialized, case["response"], "resp roundtrip {name}");
            assert!(
                serde_json::to_vec(&resp).expect("resp bytes").len() <= CONSULT_MAX_RESPONSE_BYTES,
                "resp byte limit {name}"
            );
        }

        for case in doc["rejected"].as_array().expect("rejected array") {
            let name = case["name"].as_str().expect("case name");
            let expected = case["expectedError"].as_str().expect("expectedError");
            if expected == "unknown_field" {
                let err = serde_json::from_value::<ConsultReadOnlyRequest>(case["request"].clone());
                assert!(err.is_err(), "expected unknown_field rejection for {name}");
            } else {
                let req: ConsultReadOnlyRequest =
                    serde_json::from_value(case["request"].clone()).expect("parseable request");
                let err = req.validate().unwrap_err();
                assert_eq!(err.code(), expected, "error code mismatch for {name}");
            }
        }

        let unknown_outcome: ConsultReadOnlyOutcome =
            serde_json::from_value(doc["outcomeForwardCompat"]["unknownOutcome"].clone())
                .expect("outcome parse");
        assert_eq!(unknown_outcome, ConsultReadOnlyOutcome::Unknown);

        let too_long_benefit = ConsultReadOnlyRequest {
            questions: vec![ConsultReadOnlyQuestion {
                ref_id: "q1".to_owned(),
                question: "Check boundary".to_owned(),
                scope_refs: vec!["file:a.rs".to_owned()],
            }],
            expected_benefit: "b".repeat(CONSULT_MAX_EXPECTED_BENEFIT_BYTES + 1),
        };
        assert_eq!(
            too_long_benefit.validate(),
            Err(PmDelegationValidationError::ExpectedBenefitTooLong)
        );

        let too_many_scopes = ConsultReadOnlyRequest {
            questions: vec![ConsultReadOnlyQuestion {
                ref_id: "q1".to_owned(),
                question: "Check boundary".to_owned(),
                scope_refs: (0..=CONSULT_MAX_SCOPE_REFS)
                    .map(|idx| format!("file:s{idx}.rs"))
                    .collect(),
            }],
            expected_benefit: "Verify scope limit".to_owned(),
        };
        assert_eq!(
            too_many_scopes.validate(),
            Err(PmDelegationValidationError::TooManyScopeRefs)
        );
    }

    #[test]
    fn exclusivity_fixture_rejects_violations_and_fails_closed_on_unknown() {
        let doc: Value = serde_json::from_str(EXCLUSIVITY_FIXTURE).expect("exclusivity fixture");
        assert_eq!(
            doc["modelVerification"]["totalMutationsDetected"].as_u64(),
            Some(53)
        );
        assert_eq!(
            doc["modelVerification"]["totalMutations"].as_u64(),
            Some(53)
        );
        assert_eq!(
            doc["modelVerification"]["totalCounterexamples"].as_u64(),
            Some(0)
        );
        assert_eq!(
            doc["managedCodingTasksUnchanged"]["minSlicesForApproval"].as_u64(),
            Some(2)
        );
        assert_eq!(
            doc["managedCodingTasksUnchanged"]["nativeDelegationAllowedForCodingWrites"].as_bool(),
            Some(false)
        );

        let invalid = doc["invalidSummaries"]
            .as_array()
            .expect("invalidSummaries");
        assert!(invalid.len() >= 11);
        for case in invalid {
            let name = case["name"].as_str().expect("name");
            let expected = case["expectedError"].as_str().expect("expectedError");
            let summary: PmTurnDelegationSummary =
                serde_json::from_value(case["summary"].clone()).expect("summary parse");
            let err = summary.validate().unwrap_err();
            assert_eq!(err.code(), expected, "code mismatch for {name}");
        }

        let unknown_cases = doc["unknownFailClosedEvenWhenHumanApproved"]
            .as_array()
            .expect("unknown cases");
        assert!(!unknown_cases.is_empty());
        for case in unknown_cases {
            let name = case["name"].as_str().expect("name");
            let cap: OrchestrationCapability =
                serde_json::from_value(case["capability"].clone()).expect("cap parse");
            assert!(!cap.allows_native_exclusive(), "{name}");
            assert!(!cap.allows_host_exclusive(), "{name}");
            let expected: PmTurnDelegationSummary =
                serde_json::from_value(case["expectedSummary"].clone()).expect("expected summary");
            assert!(expected.validate().is_ok(), "{name}");
            assert_eq!(
                expected.execution_mode,
                PmExecutionMode::DirectOnly,
                "{name}"
            );
            assert!(!expected.native_spawn_enabled, "{name}");
            assert!(!expected.desk_spawn_enabled, "{name}");
            assert_eq!(expected.child_autonomy_cap, 0, "{name}");
            assert_eq!(expected.active_children, 0, "{name}");
            assert_eq!(
                case["expectedPmMcpAttached"].as_bool(),
                Some(false),
                "{name}"
            );
        }
    }

    #[test]
    fn access_control_fixture_enforces_class_b_isolation_and_signal_boundaries() {
        let doc: Value = serde_json::from_str(ACCESS_FIXTURE).expect("access fixture");
        assert_eq!(
            doc["capabilityId"].as_str(),
            Some(PM_AUTO_DELEGATION_CAPABILITY_ID)
        );
        assert_eq!(doc["separateFrom"].as_str(), Some("sessions.pm_work_tasks"));
        assert_eq!(doc["defaultCapabilityState"].as_str(), Some("disabled"));
        assert_eq!(doc["routes"].as_array().expect("routes").len(), 0);

        let callers = doc["callerMatrix"].as_array().expect("callerMatrix");
        assert_eq!(callers.len(), 7);
        for row in callers {
            let caller = row["caller"].as_str().expect("caller");
            if matches!(
                caller,
                "mobile_readonly" | "bot_or_role_session" | "ledger_wake" | "schedule_or_external"
            ) {
                assert_eq!(row["canSpawn"].as_bool(), Some(false), "{caller}");
            }
        }

        let b_cases = doc["classBIsolation"]["cases"].as_array().expect("b cases");
        assert_eq!(b_cases.len(), 3);
        for case in b_cases {
            let name = case["name"].as_str().expect("name");
            assert_eq!(case["pmToolCount"].as_u64(), Some(0), "{name}");
            assert_eq!(
                case["consultReadOnlyExposed"].as_bool(),
                Some(false),
                "{name}"
            );
            let summary: PmTurnDelegationSummary =
                serde_json::from_value(case["expectedSummary"].clone()).expect("summary parse");
            assert!(summary.validate().is_ok(), "{name}");
            assert!(!summary.desk_spawn_enabled, "{name}");
        }

        let signals = &doc["observabilitySignalsNonAuthoritative"];
        assert_eq!(
            signals["liveSubagentStreamDoesNotGrantDelegation"].as_bool(),
            Some(true)
        );
        assert_eq!(
            signals["subagentStopDoesNotGrantDelegation"].as_bool(),
            Some(true)
        );
        assert_eq!(
            signals["hideIndividualStopButtonWhenUnsupported"].as_bool(),
            Some(true)
        );

        let exposure = doc["pmToolExposure"].as_array().expect("pmToolExposure");
        for row in exposure {
            let scenario = row["scenario"].as_str().expect("scenario");
            let count = row["toolCount"].as_u64().expect("toolCount");
            let consult = row["consultReadOnlyExposed"].as_bool().expect("consult");
            if scenario == "host_exclusive_enabled" {
                assert_eq!(count, 6);
                assert!(consult);
            } else {
                assert_eq!(count, 0, "{scenario}");
                assert!(!consult, "{scenario}");
            }
        }

        let unknown_summary: PmTurnDelegationSummary =
            serde_json::from_value(json!({})).expect("empty summary defaults fail-closed");
        assert_eq!(
            unknown_summary,
            PmTurnDelegationSummary {
                execution_mode: PmExecutionMode::DirectOnly,
                reason: PmDelegationReason::Unknown,
                observability: PmObservability::Unknown,
                cancel_scope: PmCancelScope::Unknown,
                native_spawn_enabled: false,
                desk_spawn_enabled: false,
                child_autonomy_cap: 0,
                active_children: 0,
            }
        );
        assert!(unknown_summary.validate().is_ok());
    }
}
