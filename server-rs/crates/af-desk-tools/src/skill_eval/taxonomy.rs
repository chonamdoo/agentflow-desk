use std::collections::BTreeMap;

use serde::Serialize;
use serde_json::{Map, Value, json};

use super::constants::{
    FAILURE_SIGNALS, PROMOTE_TICKET_SCHEMA_VERSION, SIGNAL_CONTRACT_VIOLATION,
    SIGNAL_OUTPUT_QUALITY_GAP, SIGNAL_SAFETY_OR_SECRET_LEAK, SIGNAL_TRIGGER_MISS,
    TAXONOMY_ARCH_OR_CI_GAP, TAXONOMY_CLASSES, TAXONOMY_EVAL_RUBRIC_DEFECT,
    TAXONOMY_MISSING_REFERENCE, TAXONOMY_SKILL_CLARITY_GAP,
};

pub fn default_taxonomy_for_signal(signal: &str) -> Option<&'static str> {
    match signal {
        SIGNAL_TRIGGER_MISS | SIGNAL_OUTPUT_QUALITY_GAP => Some(TAXONOMY_SKILL_CLARITY_GAP),
        SIGNAL_CONTRACT_VIOLATION | SIGNAL_SAFETY_OR_SECRET_LEAK => Some(TAXONOMY_ARCH_OR_CI_GAP),
        _ => None,
    }
}

pub fn is_patchable_taxonomy(taxonomy_class: &str) -> bool {
    matches!(
        taxonomy_class,
        TAXONOMY_SKILL_CLARITY_GAP | TAXONOMY_MISSING_REFERENCE
    )
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EvalFailure {
    pub case_id: String,
    pub check_id: String,
    pub signal: String,
    pub taxonomy_class: String,
    pub critical: bool,
    pub message: String,
    pub patch_allowed: bool,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub evidence: String,
}

impl EvalFailure {
    pub fn to_json(&self) -> Value {
        let mut map = Map::new();
        map.insert("caseId".to_string(), json!(self.case_id));
        map.insert("checkId".to_string(), json!(self.check_id));
        map.insert("signal".to_string(), json!(self.signal));
        map.insert("taxonomyClass".to_string(), json!(self.taxonomy_class));
        map.insert("critical".to_string(), json!(self.critical));
        map.insert("message".to_string(), json!(self.message));
        map.insert("patchAllowed".to_string(), json!(self.patch_allowed));
        if !self.evidence.is_empty() {
            map.insert("evidence".to_string(), json!(self.evidence));
        }
        Value::Object(map)
    }
}

pub fn classify_failure(
    case_id: &str,
    check_id: &str,
    signal: &str,
    message: &str,
    critical: bool,
    taxonomy_override: Option<&str>,
    evidence: &str,
) -> Result<EvalFailure, String> {
    let default_tax = default_taxonomy_for_signal(signal)
        .ok_or_else(|| format!("Unsupported failure signal: {signal}"))?;
    let taxonomy_class = taxonomy_override.unwrap_or(default_tax);
    if !TAXONOMY_CLASSES.contains(&taxonomy_class) {
        return Err(format!("Unsupported taxonomy class: {taxonomy_class}"));
    }
    let patch_allowed = is_patchable_taxonomy(taxonomy_class);
    Ok(EvalFailure {
        case_id: case_id.to_string(),
        check_id: check_id.to_string(),
        signal: signal.to_string(),
        taxonomy_class: taxonomy_class.to_string(),
        critical,
        message: message.to_string(),
        patch_allowed,
        evidence: evidence.to_string(),
    })
}

pub fn summarize_failures(failures: &[EvalFailure]) -> Value {
    let mut by_signal: BTreeMap<&str, usize> =
        FAILURE_SIGNALS.iter().map(|name| (*name, 0)).collect();
    let mut by_taxonomy: BTreeMap<&str, usize> =
        TAXONOMY_CLASSES.iter().map(|name| (*name, 0)).collect();
    let mut critical_count = 0usize;

    for item in failures {
        if let Some(slot) = by_signal.get_mut(item.signal.as_str()) {
            *slot += 1;
        }
        if let Some(slot) = by_taxonomy.get_mut(item.taxonomy_class.as_str()) {
            *slot += 1;
        }
        if item.critical {
            critical_count += 1;
        }
    }

    let has_arch_gap = by_taxonomy
        .get(TAXONOMY_ARCH_OR_CI_GAP)
        .copied()
        .unwrap_or(0)
        > 0;
    let has_rubric_defect = by_taxonomy
        .get(TAXONOMY_EVAL_RUBRIC_DEFECT)
        .copied()
        .unwrap_or(0)
        > 0;
    let patch_allowed = !has_arch_gap && !has_rubric_defect;

    json!({
        "totalFailures": failures.len(),
        "criticalFailures": critical_count,
        "bySignal": by_signal,
        "byTaxonomyClass": by_taxonomy,
        "hasArchOrCiGap": has_arch_gap,
        "hasEvalRubricDefect": has_rubric_defect,
        "patchAllowed": patch_allowed,
    })
}

pub fn build_promote_to_rule_ticket(
    skill_id: &str,
    skill_version: &str,
    failures: &[EvalFailure],
) -> Value {
    let arch_failures: Vec<Value> = failures
        .iter()
        .filter(|item| item.taxonomy_class == TAXONOMY_ARCH_OR_CI_GAP)
        .map(EvalFailure::to_json)
        .collect();
    json!({
        "schemaVersion": PROMOTE_TICKET_SCHEMA_VERSION,
        "skillId": skill_id,
        "skillVersion": skill_version,
        "enforcementTier": "Tier 1 (Codebase/Types) or Tier 2 (Static Analysis/Lint/CI)",
        "action": "forbid_skill_prose_patch_and_promote_to_lint_or_ci_rule",
        "rationale": "ADR-0001 5-Tier Enforcement Hierarchy forbids covering code, contract, or security defects with skill wording patches.",
        "blockingFailures": arch_failures,
    })
}
