use serde::{Deserialize, Serialize};

use crate::disposition::violates_i9;
use crate::judge::{CoverageTerminal, GateDecision, GateReport};
use crate::policy::default_trusted_requesters;
use crate::submission::Verdict;
use crate::tier::{RiskTier, TierOutcome, TierReason};

const RESERVED_NON_HUMAN_IDS: [&str; 9] = [
    "harness",
    "ci",
    "bot",
    "agent",
    "system",
    "orchestrator",
    "reviewer",
    "factory",
    "automation",
];

const RESERVED_NON_HUMAN_PREFIXES: [&str; 7] = [
    "agent:",
    "role:",
    "bot:",
    "ci:",
    "external:",
    "github:",
    "system:",
];

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Principal {
    Human { principal_id: String },
    Role { role: String },
    Agent { agent_id: String },
    External { source: String },
}

impl Principal {
    pub fn is_valid_af_human(&self) -> bool {
        matches!(
            self,
            Self::Human { principal_id }
                if !principal_id.trim().is_empty() && !is_reserved_non_human_id(principal_id)
        )
    }

    pub fn is_trusted_requester(&self, trusted_requesters: &[String]) -> bool {
        if !self.is_valid_af_human() {
            return false;
        }
        let Self::Human { principal_id } = self else {
            return false;
        };
        let id = principal_id.trim();
        if id.eq_ignore_ascii_case("human") {
            return false;
        }
        let prefixed = format!("human:{id}");
        trusted_requesters.iter().any(|entry| {
            let trimmed = entry.trim();
            !trimmed.eq_ignore_ascii_case("human") && (trimmed == id || trimmed == prefixed)
        })
    }
}

pub fn is_reserved_non_human_id(raw: &str) -> bool {
    let lower = raw.trim().to_ascii_lowercase();
    RESERVED_NON_HUMAN_IDS.contains(&lower.as_str())
        || RESERVED_NON_HUMAN_PREFIXES
            .iter()
            .any(|prefix| lower.starts_with(prefix))
}

pub fn parse_principal(raw: &str) -> Result<Principal, String> {
    let trimmed_raw = raw.trim();
    if trimmed_raw == "human" {
        return Ok(Principal::Human {
            principal_id: "human".to_string(),
        });
    }
    let Some((kind, value)) = trimmed_raw.split_once(':') else {
        return Err(format!(
            "invalid principal '{raw}': expected human, human:<id>, role:<name>, agent:<id>, or external:<source>"
        ));
    };
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return Err(format!(
            "invalid principal '{raw}': identifier after '{kind}:' must not be empty"
        ));
    }
    match kind {
        "human" => {
            if is_reserved_non_human_id(trimmed) {
                return Err(format!(
                    "invalid human principal '{raw}': '{trimmed}' is a reserved non-human identity"
                ));
            }
            Ok(Principal::Human {
                principal_id: trimmed.to_string(),
            })
        }
        "role" => Ok(Principal::Role {
            role: trimmed.to_string(),
        }),
        "agent" => Ok(Principal::Agent {
            agent_id: trimmed.to_string(),
        }),
        "external" => Ok(Principal::External {
            source: trimmed.to_string(),
        }),
        other => Err(format!(
            "unknown principal kind '{other}' in '{raw}': expected human, role, agent, or external"
        )),
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct HumanSlotEvidence {
    pub principal: Principal,
    pub record_ref: String,
    pub head_sha: String,
}

impl HumanSlotEvidence {
    pub fn is_valid_for_head(&self, current_head_sha: &str) -> bool {
        self.principal.is_valid_af_human()
            && !self.record_ref.trim().is_empty()
            && !self.head_sha.trim().is_empty()
            && !current_head_sha.trim().is_empty()
            && self.head_sha == current_head_sha
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MergeEligibility {
    Auto,
    HumanOnly,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "code", rename_all = "snake_case")]
pub enum EligibilityReason {
    TierHumanRequired {
        reasons: Vec<TierReason>,
    },
    StandardAutoMergeDisabled,
    NoHumanRequester {
        requested_by: Principal,
    },
    UntrustedRequester {
        requested_by: Principal,
    },
    HumanSlotUnfilled {
        attempted: Option<HumanSlotEvidence>,
    },
    StaleEligibility {
        manifest_head_sha: String,
        tier_head_sha: String,
        current_head_sha: String,
    },
    ManifestBindingMismatch {
        expected_manifest_sha256: String,
        report_manifest_sha256: String,
        manifest_policy_sha256: String,
        tier_policy_sha256: String,
    },
    BreakerOpen {
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        causes: Vec<String>,
    },
    GateIncomplete {
        decision: GateDecision,
        verdict: Verdict,
        coverage_terminal: CoverageTerminal,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EligibilityInput {
    pub manifest_sha256: String,
    pub manifest_policy_sha256: String,
    pub manifest_head_sha: String,
    pub current_head_sha: String,
    pub tier_outcome: TierOutcome,
    pub requested_by: Principal,
    #[serde(default)]
    pub human_slot_evidence: Option<HumanSlotEvidence>,
    pub gate_report: GateReport,
    #[serde(default)]
    pub breaker_open: bool,
    #[serde(default)]
    pub breaker_causes: Vec<String>,
    #[serde(default)]
    pub breaker_inputs_sha256: Option<String>,
    #[serde(default)]
    pub breaker_trip_id: Option<String>,
    #[serde(default)]
    pub allow_standard_human_requested: bool,
    #[serde(default = "default_trusted_requesters")]
    pub trusted_requesters: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EligibilityGuards {
    pub check_tier_human_required: bool,
    pub check_standard_auto_merge_policy: bool,
    pub check_human_requester: bool,
    pub check_trusted_requester: bool,
    pub check_human_slot_proof: bool,
    pub check_head_freshness: bool,
    pub check_manifest_binding: bool,
    pub check_breaker: bool,
    pub check_gate_complete: bool,
}

impl Default for EligibilityGuards {
    fn default() -> Self {
        Self {
            check_tier_human_required: true,
            check_standard_auto_merge_policy: true,
            check_human_requester: true,
            check_trusted_requester: true,
            check_human_slot_proof: true,
            check_head_freshness: true,
            check_manifest_binding: true,
            check_breaker: true,
            check_gate_complete: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EligibilityReport {
    pub eligibility: MergeEligibility,
    pub reasons: Vec<EligibilityReason>,
    pub head_sha: String,
    pub tier: RiskTier,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub breaker_inputs_sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub breaker_trip_id: Option<String>,
}

pub fn evaluate_eligibility(
    input: &EligibilityInput,
    guards: &EligibilityGuards,
) -> EligibilityReport {
    let mut reasons = Vec::new();

    match input.tier_outcome.tier {
        RiskTier::HumanRequired => {
            if guards.check_tier_human_required {
                reasons.push(EligibilityReason::TierHumanRequired {
                    reasons: input.tier_outcome.reasons.clone(),
                });
            }
        }
        RiskTier::Standard => {
            if !input.allow_standard_human_requested && guards.check_standard_auto_merge_policy {
                reasons.push(EligibilityReason::StandardAutoMergeDisabled);
            }
            if !input.requested_by.is_valid_af_human() && guards.check_human_requester {
                reasons.push(EligibilityReason::NoHumanRequester {
                    requested_by: input.requested_by.clone(),
                });
            }
        }
        RiskTier::Low => {
            if !input
                .requested_by
                .is_trusted_requester(&input.trusted_requesters)
                && guards.check_trusted_requester
            {
                reasons.push(EligibilityReason::UntrustedRequester {
                    requested_by: input.requested_by.clone(),
                });
            }
        }
    }

    if let Some(evidence) = input.human_slot_evidence.as_ref()
        && !evidence.is_valid_for_head(&input.current_head_sha)
        && guards.check_human_slot_proof
    {
        reasons.push(EligibilityReason::HumanSlotUnfilled {
            attempted: Some(evidence.clone()),
        });
    }

    if !is_head_fresh(input) && guards.check_head_freshness {
        reasons.push(EligibilityReason::StaleEligibility {
            manifest_head_sha: input.manifest_head_sha.clone(),
            tier_head_sha: input.tier_outcome.head_sha.clone(),
            current_head_sha: input.current_head_sha.clone(),
        });
    }

    if !is_manifest_binding_valid(input) && guards.check_manifest_binding {
        reasons.push(EligibilityReason::ManifestBindingMismatch {
            expected_manifest_sha256: input.manifest_sha256.clone(),
            report_manifest_sha256: input.gate_report.manifest_sha256.clone(),
            manifest_policy_sha256: input.manifest_policy_sha256.clone(),
            tier_policy_sha256: input.tier_outcome.policy_sha256.clone(),
        });
    }

    if input.breaker_open && guards.check_breaker {
        reasons.push(EligibilityReason::BreakerOpen {
            causes: input.breaker_causes.clone(),
        });
    }

    if !is_gate_report_complete(&input.gate_report) && guards.check_gate_complete {
        reasons.push(EligibilityReason::GateIncomplete {
            decision: input.gate_report.decision,
            verdict: input.gate_report.effective_verdict,
            coverage_terminal: input.gate_report.coverage.terminal,
        });
    }

    let eligibility = if reasons.is_empty() {
        MergeEligibility::Auto
    } else {
        MergeEligibility::HumanOnly
    };

    EligibilityReport {
        eligibility,
        reasons,
        head_sha: input.current_head_sha.clone(),
        tier: input.tier_outcome.tier,
        breaker_inputs_sha256: input.breaker_inputs_sha256.clone(),
        breaker_trip_id: input.breaker_trip_id.clone(),
    }
}

pub fn check_eligibility_invariants(
    input: &EligibilityInput,
    report: &EligibilityReport,
) -> Vec<&'static str> {
    let mut violations = Vec::new();
    if report.eligibility != MergeEligibility::Auto {
        return violations;
    }

    if report.tier == RiskTier::HumanRequired {
        violations.push("I6: Auto eligibility granted for HumanRequired tier");
    }

    if report.tier == RiskTier::Standard {
        if !input.allow_standard_human_requested {
            violations.push(
                "I6: Auto eligibility granted for Standard while Q8(a) Low-only policy is active",
            );
        }
        if !input.requested_by.is_valid_af_human() {
            violations.push(
                "I6: Auto eligibility granted for Standard without valid af ledger human requester",
            );
        }
    }

    if report.tier == RiskTier::Low
        && !input
            .requested_by
            .is_trusted_requester(&input.trusted_requesters)
    {
        violations.push("I6: Auto eligibility granted for Low with untrusted requester");
    }

    if let Some(evidence) = input.human_slot_evidence.as_ref()
        && !evidence.is_valid_for_head(&input.current_head_sha)
    {
        violations.push("I6: Auto eligibility granted with invalid or stale human slot evidence");
    }

    if input.breaker_open {
        violations.push("I7: Auto eligibility granted while circuit breaker is open");
    }

    if !is_head_fresh(input) {
        violations.push("I8: Auto eligibility granted across stale head mismatch");
    }

    if !is_manifest_binding_valid(input) {
        violations.push("I8: Auto eligibility granted with manifest or policy hash mismatch");
    }

    if !is_gate_report_complete(&input.gate_report) {
        violations.push("I5: Auto eligibility granted without Complete Accept Approve gate report");
    }

    violations
}

fn is_head_fresh(input: &EligibilityInput) -> bool {
    !input.current_head_sha.trim().is_empty()
        && !input.manifest_head_sha.trim().is_empty()
        && !input.tier_outcome.head_sha.trim().is_empty()
        && input.manifest_head_sha == input.current_head_sha
        && input.tier_outcome.head_sha == input.current_head_sha
}

fn is_manifest_binding_valid(input: &EligibilityInput) -> bool {
    !input.manifest_sha256.trim().is_empty()
        && !input.manifest_policy_sha256.trim().is_empty()
        && !input.tier_outcome.policy_sha256.trim().is_empty()
        && !input.gate_report.manifest_sha256.trim().is_empty()
        && input.gate_report.manifest_sha256 == input.manifest_sha256
        && input.tier_outcome.policy_sha256 == input.manifest_policy_sha256
}

fn is_gate_report_complete(report: &GateReport) -> bool {
    !report.manifest_sha256.trim().is_empty()
        && !report.submission_sha256.trim().is_empty()
        && report.decision == GateDecision::Accept
        && report.effective_verdict == Verdict::Approve
        && report.coverage.terminal == CoverageTerminal::Complete
        && report.coverage.unmentioned == 0
        && report.coverage.skipped == 0
        && report.coverage.unmentioned_paths.is_empty()
        && !report
            .findings
            .iter()
            .any(|rec| rec.blocks_approval_when_open() || violates_i9(rec))
}
