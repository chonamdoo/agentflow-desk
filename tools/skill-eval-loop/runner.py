from __future__ import annotations

import json
import os
from dataclasses import dataclass
from pathlib import Path
from typing import Any, Callable

from .constants import (
    EXIT_ARCH_OR_CI_GAP,
    EXIT_BENCHMARK_TAMPERED,
    EXIT_BUDGET_EXCEEDED,
    EXIT_ESCALATE_STEP_BACK,
    EXIT_OK,
    MAX_HILL_ROUNDS,
    SCHEMA_VERSION,
    VERDICT_BENCHMARK_TAMPERED,
    VERDICT_BLOCKED_ARCH_GAP,
    VERDICT_BUDGET_EXCEEDED,
    VERDICT_ESCALATE_STEP_BACK,
    VERDICT_PASS,
)
from .evaluator import evaluate_skill_bundle, strip_internal_fields
from .sealed import (
    BenchmarkSeal,
    BenchmarkTamperedError,
    capture_benchmark_seal,
    verify_benchmark_seal,
)
from .taxonomy import EvalFailure, build_promote_to_rule_ticket

LEDGER_SCHEMA_VERSION = "skill-eval-rounds-ledger/1"


class ConfigValidationError(ValueError):
    pass


@dataclass(frozen=True)
class CandidateProposal:
    round_number: int
    skill_path: Path
    description: str = ""
    estimated_cost_usd: float = 0.0
    traces: dict[str, Any] | None = None


@dataclass(frozen=True)
class HillClimbConfig:
    max_rounds: int = MAX_HILL_ROUNDS
    rounds_used: int = 0
    ledger_path: Path | None = None
    layer: int = 0
    live_llm: bool = False
    budget_usd: float = 0.0
    executor_model: str = ""
    judge_model: str = ""

    def validate(self) -> None:
        if self.max_rounds < 1 or self.max_rounds > MAX_HILL_ROUNDS:
            raise ConfigValidationError(
                f"max_rounds must be between 1 and MAX_HILL_ROUNDS ({MAX_HILL_ROUNDS}); got {self.max_rounds}"
            )
        if self.rounds_used < 0:
            raise ConfigValidationError(f"rounds_used must be >= 0; got {self.rounds_used}")
        if self.layer not in (0, 1):
            raise ConfigValidationError(f"Unsupported layer: {self.layer} (expected 0 or 1)")
        if self.live_llm and _is_ci_environment():
            raise ConfigValidationError(
                "paid_llm_forbidden_in_ci: --live-llm cannot run when CI is set"
            )
        if self.layer == 0 and self.live_llm:
            raise ConfigValidationError("Layer 0 is strictly offline; --live-llm requires --layer 1")
        if self.budget_usd < 0.0:
            raise ConfigValidationError(f"budget_usd must be >= 0; got {self.budget_usd}")
        if self.layer == 1:
            if self.budget_usd <= 0.0:
                raise ConfigValidationError("Layer 1 requires a positive --budget-usd cap")
            if self.executor_model and self.judge_model:
                if self.executor_model.strip().lower() == self.judge_model.strip().lower():
                    raise ConfigValidationError(
                        "Cross-model judge required: judge_model must differ from executor_model"
                    )


def _is_ci_environment() -> bool:
    raw = os.environ.get("CI", "").strip().lower()
    return raw in ("1", "true", "yes", "on")


def _ledger_key(skill_id: str, benchmark_sha256: str) -> str:
    return f"{skill_id}::{benchmark_sha256}"


def _read_ledger_doc(ledger_path: Path) -> dict[str, Any]:
    if not ledger_path.exists():
        return {"schemaVersion": LEDGER_SCHEMA_VERSION, "entries": {}}
    raw = json.loads(ledger_path.read_text(encoding="utf-8"))
    if not isinstance(raw, dict):
        raise ValueError(f"Invalid rounds ledger JSON in {ledger_path}")
    entries = raw.get("entries")
    if not isinstance(entries, dict):
        raise ValueError(f"Invalid rounds ledger entries in {ledger_path}")
    return {"schemaVersion": LEDGER_SCHEMA_VERSION, "entries": dict(entries)}


def _read_ledger_rounds_used(ledger_path: Path | None, skill_id: str, benchmark_sha256: str) -> int:
    if ledger_path is None:
        return 0
    doc = _read_ledger_doc(ledger_path)
    entry = doc["entries"].get(_ledger_key(skill_id, benchmark_sha256))
    if not isinstance(entry, dict):
        return 0
    raw_count = entry.get("roundsUsed", 0)
    if not isinstance(raw_count, int) or raw_count < 0:
        raise ValueError(f"Corrupt roundsUsed value in ledger {ledger_path}")
    return raw_count


def _write_ledger_rounds_used(
    ledger_path: Path | None,
    skill_id: str,
    benchmark_sha256: str,
    cumulative_rounds: int,
    verdict: str,
) -> None:
    if ledger_path is None:
        return
    doc = _read_ledger_doc(ledger_path)
    key = _ledger_key(skill_id, benchmark_sha256)
    existing = doc["entries"].get(key)
    prior = existing.get("roundsUsed", 0) if isinstance(existing, dict) else 0
    doc["entries"][key] = {
        "skillId": skill_id,
        "benchmarkSha256": benchmark_sha256,
        "roundsUsed": max(int(prior), int(cumulative_rounds)),
        "lastVerdict": verdict,
    }
    ledger_path.parent.mkdir(parents=True, exist_ok=True)
    tmp_path = ledger_path.with_name(f".{ledger_path.name}.{os.getpid()}.tmp")
    tmp_path.write_text(json.dumps(doc, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
    tmp_path.replace(ledger_path)


def is_strict_monotonic_improvement(
    incumbent_eval: dict[str, Any],
    candidate_eval: dict[str, Any],
) -> tuple[bool, str]:
    incumbent_passed_critical = set(incumbent_eval.get("passedCriticalChecks", []))
    candidate_failed_critical = set(candidate_eval.get("failedCriticalChecks", []))
    regressed_critical = sorted(incumbent_passed_critical & candidate_failed_critical)
    if regressed_critical:
        return (False, f"critical_check_regressed:{','.join(regressed_critical)}")

    inc_crit_fail = int(incumbent_eval.get("criticalFailureCount", 0))
    cand_crit_fail = int(candidate_eval.get("criticalFailureCount", 0))
    if cand_crit_fail > inc_crit_fail:
        return (False, f"critical_failure_count_increased:{inc_crit_fail}->{cand_crit_fail}")

    inc_score = float(incumbent_eval.get("score", 0.0))
    cand_score = float(candidate_eval.get("score", 0.0))
    if cand_score <= inc_score:
        return (False, f"no_strict_score_improvement:{inc_score:.4f}->{cand_score:.4f}")

    return (True, f"strict_improvement:{inc_score:.4f}->{cand_score:.4f}")


def _tampered_report(
    skill_path: Path,
    benchmark_path: Path,
    error: BenchmarkTamperedError,
    rounds_history: list[dict[str, Any]],
    max_rounds: int,
    prior_rounds_used: int = 0,
) -> dict[str, Any]:
    return {
        "schemaVersion": SCHEMA_VERSION,
        "verdict": VERDICT_BENCHMARK_TAMPERED,
        "exitCode": EXIT_BENCHMARK_TAMPERED,
        "maxRounds": max_rounds,
        "hardMaxRoundsCap": MAX_HILL_ROUNDS,
        "priorRoundsUsed": prior_rounds_used,
        "roundsExecuted": len(rounds_history),
        "cumulativeRoundsUsed": prior_rounds_used + len(rounds_history),
        "paidLlmCalls": 0,
        "skillPath": str(skill_path),
        "benchmarkPath": str(benchmark_path),
        "tamperDetail": {
            "path": str(error.path),
            "reason": error.reason,
            "expectedSha256": error.expected,
            "actualSha256": error.actual,
        },
        "rounds": rounds_history,
    }


def _arch_gap_report(
    incumbent_eval: dict[str, Any],
    benchmark_path: Path,
    seal: BenchmarkSeal,
    rounds_history: list[dict[str, Any]],
    max_rounds: int,
    blocking_failures: list[EvalFailure],
    prior_rounds_used: int = 0,
) -> dict[str, Any]:
    ticket = build_promote_to_rule_ticket(
        skill_id=incumbent_eval["skillId"],
        skill_version=incumbent_eval["skillVersion"],
        failures=blocking_failures,
    )
    return {
        "schemaVersion": SCHEMA_VERSION,
        "verdict": VERDICT_BLOCKED_ARCH_GAP,
        "exitCode": EXIT_ARCH_OR_CI_GAP,
        "maxRounds": max_rounds,
        "hardMaxRoundsCap": MAX_HILL_ROUNDS,
        "priorRoundsUsed": prior_rounds_used,
        "roundsExecuted": len(rounds_history),
        "cumulativeRoundsUsed": prior_rounds_used + len(rounds_history),
        "paidLlmCalls": 0,
        "patchAllowed": False,
        "benchmarkPath": str(benchmark_path),
        "benchmarkSha256": seal.digest_sha256,
        "incumbent": strip_internal_fields(incumbent_eval),
        "promoteToRuleTicket": ticket,
        "rounds": rounds_history,
    }


ProposerFn = Callable[[int, dict[str, Any]], CandidateProposal | None]


def make_candidate_list_proposer(candidate_paths: list[Path]) -> ProposerFn:
    def _propose(round_number: int, _incumbent_eval: dict[str, Any]) -> CandidateProposal | None:
        index = round_number - 1
        if index < 0 or index >= len(candidate_paths):
            return None
        return CandidateProposal(
            round_number=round_number,
            skill_path=candidate_paths[index],
            description=f"candidate_revision_round_{round_number}",
        )

    return _propose


def run_hill_climb(
    skill_path: Path,
    benchmark_path: Path,
    *,
    config: HillClimbConfig | None = None,
    proposer: ProposerFn | None = None,
    manifest_path: Path | None = None,
    baseline_traces: dict[str, Any] | None = None,
) -> dict[str, Any]:
    effective_config = config or HillClimbConfig()
    effective_config.validate()

    rounds_history: list[dict[str, Any]] = []
    try:
        seal = capture_benchmark_seal(
            benchmark_path,
            manifest_path=manifest_path,
            require_manifest=True,
        )
    except BenchmarkTamperedError as exc:
        return _tampered_report(
            skill_path=skill_path,
            benchmark_path=benchmark_path,
            error=exc,
            rounds_history=rounds_history,
            max_rounds=effective_config.max_rounds,
            prior_rounds_used=effective_config.rounds_used,
        )

    benchmark_doc = seal.benchmark_doc
    incumbent_eval = evaluate_skill_bundle(
        skill_path,
        benchmark=benchmark_doc,
        traces=baseline_traces,
    )
    incumbent_path = skill_path
    baseline_score = incumbent_eval["score"]
    skill_id = incumbent_eval["skillId"]

    ledger_prior = _read_ledger_rounds_used(
        effective_config.ledger_path, skill_id, seal.digest_sha256
    )
    prior_rounds_used = max(effective_config.rounds_used, ledger_prior)

    if incumbent_eval["passed"]:
        return {
            "schemaVersion": SCHEMA_VERSION,
            "verdict": VERDICT_PASS,
            "exitCode": EXIT_OK,
            "maxRounds": effective_config.max_rounds,
            "hardMaxRoundsCap": MAX_HILL_ROUNDS,
            "priorRoundsUsed": prior_rounds_used,
            "roundsExecuted": 0,
            "cumulativeRoundsUsed": prior_rounds_used,
            "paidLlmCalls": 0,
            "patchAllowed": True,
            "benchmarkPath": str(seal.benchmark_path),
            "benchmarkSha256": seal.digest_sha256,
            "baselineScore": baseline_score,
            "finalScore": incumbent_eval["score"],
            "incumbentSkillPath": str(incumbent_path),
            "incumbent": strip_internal_fields(incumbent_eval),
            "rounds": rounds_history,
        }

    if incumbent_eval["taxonomySummary"]["hasArchOrCiGap"]:
        return _arch_gap_report(
            incumbent_eval=incumbent_eval,
            benchmark_path=seal.benchmark_path,
            seal=seal,
            rounds_history=rounds_history,
            max_rounds=effective_config.max_rounds,
            blocking_failures=incumbent_eval["_failureObjects"],
            prior_rounds_used=prior_rounds_used,
        )

    if not incumbent_eval["patchAllowed"]:
        return {
            "schemaVersion": SCHEMA_VERSION,
            "verdict": VERDICT_ESCALATE_STEP_BACK,
            "exitCode": EXIT_ESCALATE_STEP_BACK,
            "maxRounds": effective_config.max_rounds,
            "hardMaxRoundsCap": MAX_HILL_ROUNDS,
            "priorRoundsUsed": prior_rounds_used,
            "roundsExecuted": 0,
            "cumulativeRoundsUsed": prior_rounds_used,
            "paidLlmCalls": 0,
            "patchAllowed": False,
            "nextAction": "fix_eval_rubric_before_patching_skill",
            "benchmarkPath": str(seal.benchmark_path),
            "benchmarkSha256": seal.digest_sha256,
            "baselineScore": baseline_score,
            "finalScore": incumbent_eval["score"],
            "incumbentSkillPath": str(incumbent_path),
            "incumbent": strip_internal_fields(incumbent_eval),
            "rounds": rounds_history,
        }

    remaining_rounds = MAX_HILL_ROUNDS - prior_rounds_used
    if remaining_rounds <= 0:
        _write_ledger_rounds_used(
            effective_config.ledger_path,
            skill_id,
            seal.digest_sha256,
            prior_rounds_used,
            VERDICT_ESCALATE_STEP_BACK,
        )
        return {
            "schemaVersion": SCHEMA_VERSION,
            "verdict": VERDICT_ESCALATE_STEP_BACK,
            "exitCode": EXIT_ESCALATE_STEP_BACK,
            "maxRounds": effective_config.max_rounds,
            "hardMaxRoundsCap": MAX_HILL_ROUNDS,
            "priorRoundsUsed": prior_rounds_used,
            "roundsExecuted": 0,
            "cumulativeRoundsUsed": prior_rounds_used,
            "paidLlmCalls": 0,
            "patchAllowed": False,
            "nextAction": "step_back_and_reconsider_approach",
            "benchmarkPath": str(seal.benchmark_path),
            "benchmarkSha256": seal.digest_sha256,
            "baselineScore": baseline_score,
            "finalScore": incumbent_eval["score"],
            "incumbentSkillPath": str(incumbent_path),
            "incumbent": strip_internal_fields(incumbent_eval),
            "rounds": rounds_history,
        }

    spent_usd = 0.0
    bounded_limit = min(effective_config.max_rounds, remaining_rounds)

    for round_number in range(1, bounded_limit + 1):
        try:
            verify_benchmark_seal(seal)
        except BenchmarkTamperedError as exc:
            return _tampered_report(
                skill_path=incumbent_path,
                benchmark_path=seal.benchmark_path,
                error=exc,
                rounds_history=rounds_history,
                max_rounds=effective_config.max_rounds,
                prior_rounds_used=prior_rounds_used,
            )

        proposal = proposer(round_number, strip_internal_fields(incumbent_eval)) if proposer else None

        try:
            verify_benchmark_seal(seal)
        except BenchmarkTamperedError as exc:
            return _tampered_report(
                skill_path=incumbent_path,
                benchmark_path=seal.benchmark_path,
                error=exc,
                rounds_history=rounds_history,
                max_rounds=effective_config.max_rounds,
                prior_rounds_used=prior_rounds_used,
            )

        if proposal is None:
            rounds_history.append(
                {
                    "round": round_number,
                    "cumulativeRound": prior_rounds_used + round_number,
                    "decision": "no_candidate",
                    "reason": "proposer_returned_no_candidate",
                    "incumbentScore": incumbent_eval["score"],
                }
            )
            continue

        if effective_config.budget_usd > 0.0 and (spent_usd + proposal.estimated_cost_usd) > effective_config.budget_usd:
            cumulative_now = prior_rounds_used + len(rounds_history)
            _write_ledger_rounds_used(
                effective_config.ledger_path,
                skill_id,
                seal.digest_sha256,
                cumulative_now,
                VERDICT_BUDGET_EXCEEDED,
            )
            return {
                "schemaVersion": SCHEMA_VERSION,
                "verdict": VERDICT_BUDGET_EXCEEDED,
                "exitCode": EXIT_BUDGET_EXCEEDED,
                "maxRounds": effective_config.max_rounds,
                "hardMaxRoundsCap": MAX_HILL_ROUNDS,
                "priorRoundsUsed": prior_rounds_used,
                "roundsExecuted": len(rounds_history),
                "cumulativeRoundsUsed": cumulative_now,
                "paidLlmCalls": 0,
                "spentUsd": round(spent_usd, 6),
                "budgetUsd": effective_config.budget_usd,
                "attemptedCostUsd": proposal.estimated_cost_usd,
                "benchmarkPath": str(seal.benchmark_path),
                "benchmarkSha256": seal.digest_sha256,
                "baselineScore": baseline_score,
                "finalScore": incumbent_eval["score"],
                "incumbentSkillPath": str(incumbent_path),
                "incumbent": strip_internal_fields(incumbent_eval),
                "rounds": rounds_history,
            }

        spent_usd += proposal.estimated_cost_usd
        candidate_eval = evaluate_skill_bundle(
            proposal.skill_path,
            benchmark=benchmark_doc,
            traces=proposal.traces if proposal.traces is not None else baseline_traces,
        )

        try:
            verify_benchmark_seal(seal)
        except BenchmarkTamperedError as exc:
            return _tampered_report(
                skill_path=incumbent_path,
                benchmark_path=seal.benchmark_path,
                error=exc,
                rounds_history=rounds_history,
                max_rounds=effective_config.max_rounds,
                prior_rounds_used=prior_rounds_used,
            )

        if candidate_eval["taxonomySummary"]["hasArchOrCiGap"]:
            rounds_history.append(
                {
                    "round": round_number,
                    "cumulativeRound": prior_rounds_used + round_number,
                    "candidateSkillPath": str(proposal.skill_path),
                    "candidateScore": candidate_eval["score"],
                    "incumbentScore": incumbent_eval["score"],
                    "decision": "discard_and_halt",
                    "reason": "candidate_triggered_arch_or_ci_gap",
                }
            )
            _write_ledger_rounds_used(
                effective_config.ledger_path,
                skill_id,
                seal.digest_sha256,
                prior_rounds_used + len(rounds_history),
                VERDICT_BLOCKED_ARCH_GAP,
            )
            return _arch_gap_report(
                incumbent_eval=incumbent_eval,
                benchmark_path=seal.benchmark_path,
                seal=seal,
                rounds_history=rounds_history,
                max_rounds=effective_config.max_rounds,
                blocking_failures=candidate_eval["_failureObjects"],
                prior_rounds_used=prior_rounds_used,
            )

        improved, reason = is_strict_monotonic_improvement(incumbent_eval, candidate_eval)
        round_entry = {
            "round": round_number,
            "cumulativeRound": prior_rounds_used + round_number,
            "candidateSkillPath": str(proposal.skill_path),
            "description": proposal.description,
            "incumbentScoreBefore": incumbent_eval["score"],
            "candidateScore": candidate_eval["score"],
            "scoreDelta": round(candidate_eval["score"] - incumbent_eval["score"], 4),
            "decision": "keep" if improved else "discard",
            "reason": reason,
            "candidatePassed": candidate_eval["passed"],
            "taxonomySummary": candidate_eval["taxonomySummary"],
        }
        rounds_history.append(round_entry)

        if improved:
            incumbent_eval = candidate_eval
            incumbent_path = proposal.skill_path
            if incumbent_eval["passed"]:
                cumulative_now = prior_rounds_used + len(rounds_history)
                _write_ledger_rounds_used(
                    effective_config.ledger_path,
                    skill_id,
                    seal.digest_sha256,
                    cumulative_now,
                    VERDICT_PASS,
                )
                return {
                    "schemaVersion": SCHEMA_VERSION,
                    "verdict": VERDICT_PASS,
                    "exitCode": EXIT_OK,
                    "maxRounds": effective_config.max_rounds,
                    "hardMaxRoundsCap": MAX_HILL_ROUNDS,
                    "priorRoundsUsed": prior_rounds_used,
                    "roundsExecuted": len(rounds_history),
                    "cumulativeRoundsUsed": cumulative_now,
                    "paidLlmCalls": 0,
                    "patchAllowed": True,
                    "spentUsd": round(spent_usd, 6),
                    "benchmarkPath": str(seal.benchmark_path),
                    "benchmarkSha256": seal.digest_sha256,
                    "baselineScore": baseline_score,
                    "finalScore": incumbent_eval["score"],
                    "incumbentSkillPath": str(incumbent_path),
                    "incumbent": strip_internal_fields(incumbent_eval),
                    "rounds": rounds_history,
                }

    cumulative_final = prior_rounds_used + len(rounds_history)
    _write_ledger_rounds_used(
        effective_config.ledger_path,
        skill_id,
        seal.digest_sha256,
        cumulative_final,
        VERDICT_ESCALATE_STEP_BACK,
    )
    return {
        "schemaVersion": SCHEMA_VERSION,
        "verdict": VERDICT_ESCALATE_STEP_BACK,
        "exitCode": EXIT_ESCALATE_STEP_BACK,
        "maxRounds": effective_config.max_rounds,
        "hardMaxRoundsCap": MAX_HILL_ROUNDS,
        "priorRoundsUsed": prior_rounds_used,
        "roundsExecuted": len(rounds_history),
        "cumulativeRoundsUsed": cumulative_final,
        "paidLlmCalls": 0,
        "patchAllowed": False,
        "nextAction": "step_back_and_reconsider_approach",
        "spentUsd": round(spent_usd, 6),
        "benchmarkPath": str(seal.benchmark_path),
        "benchmarkSha256": seal.digest_sha256,
        "baselineScore": baseline_score,
        "finalScore": incumbent_eval["score"],
        "incumbentSkillPath": str(incumbent_path),
        "incumbent": strip_internal_fields(incumbent_eval),
        "rounds": rounds_history,
    }
