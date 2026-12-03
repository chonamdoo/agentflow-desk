from __future__ import annotations

from dataclasses import dataclass
from typing import Any

from .constants import (
    FAILURE_SIGNALS,
    PROMOTE_TICKET_SCHEMA_VERSION,
    SIGNAL_CONTRACT_VIOLATION,
    SIGNAL_OUTPUT_QUALITY_GAP,
    SIGNAL_SAFETY_OR_SECRET_LEAK,
    SIGNAL_TRIGGER_MISS,
    TAXONOMY_ARCH_OR_CI_GAP,
    TAXONOMY_CLASSES,
    TAXONOMY_EVAL_RUBRIC_DEFECT,
    TAXONOMY_MISSING_REFERENCE,
    TAXONOMY_SKILL_CLARITY_GAP,
)

DEFAULT_TAXONOMY_BY_SIGNAL: dict[str, str] = {
    SIGNAL_TRIGGER_MISS: TAXONOMY_SKILL_CLARITY_GAP,
    SIGNAL_OUTPUT_QUALITY_GAP: TAXONOMY_SKILL_CLARITY_GAP,
    SIGNAL_CONTRACT_VIOLATION: TAXONOMY_ARCH_OR_CI_GAP,
    SIGNAL_SAFETY_OR_SECRET_LEAK: TAXONOMY_ARCH_OR_CI_GAP,
}

PATCHABLE_TAXONOMY_CLASSES = frozenset(
    {TAXONOMY_SKILL_CLARITY_GAP, TAXONOMY_MISSING_REFERENCE}
)


@dataclass(frozen=True)
class EvalFailure:
    case_id: str
    check_id: str
    signal: str
    taxonomy_class: str
    critical: bool
    message: str
    patch_allowed: bool
    evidence: str = ""

    def to_dict(self) -> dict[str, Any]:
        payload: dict[str, Any] = {
            "caseId": self.case_id,
            "checkId": self.check_id,
            "signal": self.signal,
            "taxonomyClass": self.taxonomy_class,
            "critical": self.critical,
            "message": self.message,
            "patchAllowed": self.patch_allowed,
        }
        if self.evidence:
            payload["evidence"] = self.evidence
        return payload


def classify_failure(
    case_id: str,
    check_id: str,
    signal: str,
    message: str,
    *,
    critical: bool = False,
    taxonomy_override: str | None = None,
    evidence: str = "",
) -> EvalFailure:
    if signal not in FAILURE_SIGNALS:
        raise ValueError(f"Unsupported failure signal: {signal}")
    taxonomy_class = taxonomy_override or DEFAULT_TAXONOMY_BY_SIGNAL[signal]
    if taxonomy_class not in TAXONOMY_CLASSES:
        raise ValueError(f"Unsupported taxonomy class: {taxonomy_class}")
    patch_allowed = taxonomy_class in PATCHABLE_TAXONOMY_CLASSES
    return EvalFailure(
        case_id=case_id,
        check_id=check_id,
        signal=signal,
        taxonomy_class=taxonomy_class,
        critical=critical,
        message=message,
        patch_allowed=patch_allowed,
        evidence=evidence,
    )


def summarize_failures(failures: list[EvalFailure]) -> dict[str, Any]:
    by_signal = {name: 0 for name in FAILURE_SIGNALS}
    by_taxonomy = {name: 0 for name in TAXONOMY_CLASSES}
    critical_count = 0
    for item in failures:
        by_signal[item.signal] += 1
        by_taxonomy[item.taxonomy_class] += 1
        if item.critical:
            critical_count += 1
    has_arch_gap = by_taxonomy[TAXONOMY_ARCH_OR_CI_GAP] > 0
    has_rubric_defect = by_taxonomy[TAXONOMY_EVAL_RUBRIC_DEFECT] > 0
    patch_allowed = (not has_arch_gap) and (not has_rubric_defect)
    return {
        "totalFailures": len(failures),
        "criticalFailures": critical_count,
        "bySignal": by_signal,
        "byTaxonomyClass": by_taxonomy,
        "hasArchOrCiGap": has_arch_gap,
        "hasEvalRubricDefect": has_rubric_defect,
        "patchAllowed": patch_allowed,
    }


def build_promote_to_rule_ticket(
    skill_id: str,
    skill_version: str,
    failures: list[EvalFailure],
) -> dict[str, Any]:
    arch_failures = [
        item.to_dict()
        for item in failures
        if item.taxonomy_class == TAXONOMY_ARCH_OR_CI_GAP
    ]
    return {
        "schemaVersion": PROMOTE_TICKET_SCHEMA_VERSION,
        "skillId": skill_id,
        "skillVersion": skill_version,
        "enforcementTier": "Tier 1 (Codebase/Types) or Tier 2 (Static Analysis/Lint/CI)",
        "action": "forbid_skill_prose_patch_and_promote_to_lint_or_ci_rule",
        "rationale": "ADR-0001 5-Tier Enforcement Hierarchy forbids covering code, contract, or security defects with skill wording patches.",
        "blockingFailures": arch_failures,
    }
