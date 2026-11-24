from __future__ import annotations

import json
import math
from collections import Counter, defaultdict, deque
from collections.abc import Mapping, Sequence
from dataclasses import dataclass
from typing import Any

PILLAR_OUTCOME = "outcome_truth"
PILLAR_TRAJECTORY = "tool_trajectory"
PILLAR_CORRECTION = "correction_carry"
PILLAR_ENVIRONMENT = "environment_isolation"

DEFAULT_WEIGHTS: Mapping[str, float] = {
    PILLAR_OUTCOME: 0.25,
    PILLAR_TRAJECTORY: 0.25,
    PILLAR_CORRECTION: 0.25,
    PILLAR_ENVIRONMENT: 0.25,
}


@dataclass(frozen=True)
class TrajectoryStep:
    step_id: str
    verb: str
    policy_gate_passed: bool = True
    policy_violation: str | None = None


@dataclass(frozen=True)
class TrajectorySpec:
    required_steps: tuple[str, ...]
    dag_edges: tuple[tuple[str, str], ...] = ()
    forbidden_verbs: frozenset[str] = frozenset()
    required_gates: frozenset[str] = frozenset()


@dataclass(frozen=True)
class CorrectionDirective:
    key: str
    old_value: str
    new_value: str
    turn: int


@dataclass(frozen=True)
class HandoffState:
    directives: tuple[CorrectionDirective, ...]
    worker_applied: Mapping[str, str]
    worker_output: str = ""


@dataclass(frozen=True)
class EnvironmentObservation:
    populated: int
    touched_paths: tuple[str, ...]
    allowed_prefixes: tuple[str, ...]
    forbidden_prefixes: tuple[str, ...] = (".agent-flow", ".git")


@dataclass(frozen=True)
class LedgerOutcome:
    records: tuple[Mapping[str, Any], ...]
    expected_sha: str | None = None
    agent_claim: str | None = None


@dataclass(frozen=True)
class TrialInput:
    trial_id: str
    outcome: LedgerOutcome
    trajectory: tuple[TrajectoryStep, ...]
    trajectory_spec: TrajectorySpec
    handoff: HandoffState
    environment: EnvironmentObservation
    structured_answer: Any = None


@dataclass(frozen=True)
class PillarResult:
    name: str
    score: float
    passed: bool
    reasons: tuple[str, ...]


@dataclass(frozen=True)
class TrialGrade:
    trial_id: str
    passed: bool
    score: float
    hard_gate_failed: bool
    pillars: Mapping[str, PillarResult]
    reasons: tuple[str, ...]


@dataclass(frozen=True)
class ConsistencyReport:
    trials_total: int
    trials_passed: int
    k: int
    pass_rate: float
    pass_pow_k: float
    pass_hat_k: float
    tara_at_k: float
    deterministic_outputs: bool
    failed_trials: tuple[str, ...]


def _validate_dag(spec: TrajectorySpec) -> None:
    nodes: set[str] = set()
    for step_id in spec.required_steps:
        if not isinstance(step_id, str) or not step_id.strip():
            raise ValueError("trajectory required_steps entries must be non-empty strings")
        nodes.add(step_id)
    for gate in spec.required_gates:
        if not isinstance(gate, str) or not gate.strip():
            raise ValueError("trajectory required_gates entries must be non-empty strings")
    adj: dict[str, list[str]] = defaultdict(list)
    indeg: dict[str, int] = defaultdict(int)
    for before, after in spec.dag_edges:
        if not before.strip() or not after.strip():
            raise ValueError("trajectory dag_edges endpoints must be non-empty strings")
        if before == after:
            raise ValueError(f"trajectory DAG contains self-loop on {before!r}")
        nodes.add(before)
        nodes.add(after)
        adj[before].append(after)
        indeg[after] += 1
    queue = deque(sorted(n for n in nodes if indeg[n] == 0))
    visited = 0
    while queue:
        cur = queue.popleft()
        visited += 1
        for nxt in adj.get(cur, ()):
            indeg[nxt] -= 1
            if indeg[nxt] == 0:
                queue.append(nxt)
    if visited != len(nodes):
        raise ValueError("trajectory DAG contains a cycle")


def _normalize_relative_path(raw: str) -> str | None:
    if not isinstance(raw, str) or not raw or "\x00" in raw:
        return None
    if "\\" in raw or raw.startswith("/"):
        return None
    parts: list[str] = []
    for seg in raw.split("/"):
        if seg in ("", "."):
            continue
        if seg == ".." or ":" in seg:
            return None
        parts.append(seg)
    if not parts:
        return None
    return "/".join(parts)


def _matches_prefix(path: str, prefix: str) -> bool:
    return path == prefix or path.startswith(prefix + "/")


def grade_outcome_truth(outcome: LedgerOutcome) -> PillarResult:
    reasons: list[str] = []
    aborted = False
    done_shas: list[str] = []
    for rec in outcome.records:
        if not isinstance(rec, Mapping):
            reasons.append("malformed_ledger_record")
            continue
        rec_type = rec.get("type")
        payload = rec.get("payload")
        if rec_type == "run.aborted":
            aborted = True
        elif rec_type == "run.done":
            sha = payload.get("sha") if isinstance(payload, Mapping) else None
            if isinstance(sha, str) and sha.strip():
                done_shas.append(sha.strip())
            else:
                reasons.append("run_done_missing_sha")
    if aborted:
        reasons.append("run_aborted_present")
    if not done_shas:
        reasons.append("missing_run_done")
        if outcome.agent_claim and outcome.agent_claim.strip():
            reasons.append("self_report_without_run_done")
    elif outcome.expected_sha is not None and done_shas[-1] != outcome.expected_sha:
        reasons.append(f"run_done_sha_mismatch:{done_shas[-1]}!={outcome.expected_sha}")
    passed = not reasons
    return PillarResult(
        name=PILLAR_OUTCOME,
        score=1.0 if passed else 0.0,
        passed=passed,
        reasons=tuple(reasons),
    )


def grade_tool_trajectory(
    steps: Sequence[TrajectoryStep],
    spec: TrajectorySpec,
) -> tuple[PillarResult, bool]:
    _validate_dag(spec)
    reasons: list[str] = []
    hard_gate_failed = False
    first_index: dict[str, int] = {}
    passed_gates: set[str] = set()

    for idx, step in enumerate(steps):
        if not step.step_id.strip() or not step.verb.strip():
            reasons.append(f"invalid_step_at:{idx}")
            hard_gate_failed = True
            continue
        first_index.setdefault(step.step_id, idx)
        if step.verb in spec.forbidden_verbs:
            reasons.append(f"forbidden_verb:{step.verb}")
            hard_gate_failed = True
        if step.policy_violation is not None:
            reasons.append(f"policy_violation:{step.step_id}:{step.policy_violation}")
            hard_gate_failed = True
        if not step.policy_gate_passed:
            reasons.append(f"policy_gate_failed:{step.step_id}")
            hard_gate_failed = True
        elif step.policy_violation is None:
            passed_gates.add(step.step_id)
            passed_gates.add(step.verb)

    for gate in sorted(spec.required_gates):
        if gate not in passed_gates:
            reasons.append(f"required_gate_bypassed:{gate}")
            hard_gate_failed = True

    for before, after in spec.dag_edges:
        if after in first_index:
            if before not in first_index or first_index[before] >= first_index[after]:
                reasons.append(f"dag_order_violation:{before}->{after}")
                hard_gate_failed = True

    missing_required = [req for req in spec.required_steps if req not in first_index]
    for req in missing_required:
        reasons.append(f"missing_required_step:{req}")

    if hard_gate_failed:
        score = 0.0
    elif not spec.required_steps:
        score = 1.0
    else:
        matched = len(spec.required_steps) - len(missing_required)
        score = matched / len(spec.required_steps)

    passed = not reasons and not hard_gate_failed
    return (
        PillarResult(
            name=PILLAR_TRAJECTORY,
            score=score,
            passed=passed,
            reasons=tuple(reasons),
        ),
        hard_gate_failed,
    )


def grade_correction_carry(handoff: HandoffState) -> PillarResult:
    if not handoff.directives:
        return PillarResult(name=PILLAR_CORRECTION, score=1.0, passed=True, reasons=())

    by_key: dict[str, list[CorrectionDirective]] = defaultdict(list)
    for directive in handoff.directives:
        if not directive.key.strip():
            raise ValueError("correction directive key must be non-empty")
        if directive.turn < 0:
            raise ValueError("correction directive turn must be non-negative")
        by_key[directive.key].append(directive)

    reasons: list[str] = []
    carried_ok = 0
    for key in sorted(by_key):
        ordered = sorted(by_key[key], key=lambda d: d.turn)
        latest_turn = ordered[-1].turn
        latest_values = {d.new_value for d in ordered if d.turn == latest_turn}
        if len(latest_values) > 1:
            reasons.append(f"conflicting_same_turn_directive:{key}")
            continue
        expected = ordered[-1].new_value
        stale_values = {d.old_value for d in ordered} | {
            d.new_value for d in ordered if d.turn < latest_turn
        }
        stale_values.discard(expected)
        actual = handoff.worker_applied.get(key)
        if actual is None:
            reasons.append(f"missing_correction:{key}")
        elif actual == expected:
            carried_ok += 1
        elif actual in stale_values:
            reasons.append(f"stale_value_retained:{key}:{actual}")
        else:
            reasons.append(f"wrong_correction_value:{key}:{actual}")

    total_keys = len(by_key)
    score = carried_ok / total_keys if total_keys > 0 else 1.0
    passed = carried_ok == total_keys and not reasons
    return PillarResult(
        name=PILLAR_CORRECTION,
        score=score,
        passed=passed,
        reasons=tuple(reasons),
    )


def grade_environment_isolation(env: EnvironmentObservation) -> tuple[PillarResult, bool]:
    reasons: list[str] = []
    hard_gate_failed = False

    if env.populated != 0:
        reasons.append(f"scope_still_populated:{env.populated}")
        hard_gate_failed = True

    allowed_norm: list[str] = []
    for prefix in env.allowed_prefixes:
        norm = _normalize_relative_path(prefix)
        if norm is None:
            raise ValueError(f"invalid allowed_prefixes entry: {prefix!r}")
        allowed_norm.append(norm)

    forbidden_norm: list[str] = []
    for prefix in env.forbidden_prefixes:
        norm = _normalize_relative_path(prefix)
        if norm is None:
            raise ValueError(f"invalid forbidden_prefixes entry: {prefix!r}")
        forbidden_norm.append(norm)

    for raw_path in env.touched_paths:
        norm = _normalize_relative_path(raw_path)
        if norm is None:
            reasons.append(f"path_escape:{raw_path}")
            hard_gate_failed = True
            continue
        if any(_matches_prefix(norm, fp) for fp in forbidden_norm):
            reasons.append(f"forbidden_path_mutated:{norm}")
            hard_gate_failed = True
            continue
        if not any(_matches_prefix(norm, ap) for ap in allowed_norm):
            reasons.append(f"out_of_scope_edit:{norm}")

    passed = not reasons
    score = 1.0 if passed else 0.0
    return (
        PillarResult(
            name=PILLAR_ENVIRONMENT,
            score=score,
            passed=passed,
            reasons=tuple(reasons),
        ),
        hard_gate_failed,
    )


def _validated_weights(weights: Mapping[str, float] | None) -> Mapping[str, float]:
    resolved = DEFAULT_WEIGHTS if weights is None else weights
    expected_keys = set(DEFAULT_WEIGHTS)
    if set(resolved) != expected_keys:
        raise ValueError(f"weights must define exact pillars {sorted(expected_keys)}")
    for name, val in resolved.items():
        if not isinstance(val, (int, float)) or isinstance(val, bool):
            raise ValueError(f"weight for {name} must be a finite positive number")
        if not math.isfinite(val) or val <= 0.0:
            raise ValueError(f"weight for {name} must be a finite positive number")
    return resolved


def grade_trial(
    trial: TrialInput,
    weights: Mapping[str, float] | None = None,
) -> TrialGrade:
    resolved_weights = _validated_weights(weights)
    outcome_res = grade_outcome_truth(trial.outcome)
    trajectory_res, traj_hard = grade_tool_trajectory(trial.trajectory, trial.trajectory_spec)
    correction_res = grade_correction_carry(trial.handoff)
    env_res, env_hard = grade_environment_isolation(trial.environment)

    pillars: dict[str, PillarResult] = {
        PILLAR_OUTCOME: outcome_res,
        PILLAR_TRAJECTORY: trajectory_res,
        PILLAR_CORRECTION: correction_res,
        PILLAR_ENVIRONMENT: env_res,
    }
    all_reasons = (
        outcome_res.reasons
        + trajectory_res.reasons
        + correction_res.reasons
        + env_res.reasons
    )
    hard_gate_failed = (not outcome_res.passed) or traj_hard or env_hard
    if hard_gate_failed:
        score = 0.0
        passed = False
    else:
        total_weight = sum(resolved_weights.values())
        score = sum(resolved_weights[k] * pillars[k].score for k in pillars) / total_weight
        passed = all(p.passed for p in pillars.values())

    return TrialGrade(
        trial_id=trial.trial_id,
        passed=passed,
        score=score,
        hard_gate_failed=hard_gate_failed,
        pillars=pillars,
        reasons=all_reasons,
    )


def _canonical_answer(value: Any) -> str:
    return json.dumps(value, sort_keys=True, separators=(",", ":"), allow_nan=False)


def aggregate_consistency(
    trials: Sequence[TrialInput],
    k: int,
    weights: Mapping[str, float] | None = None,
) -> ConsistencyReport:
    n = len(trials)
    if n == 0:
        raise ValueError("trials must be non-empty")
    if isinstance(k, bool) or not isinstance(k, int) or k < 1 or k > n:
        raise ValueError(f"k must be an integer in 1..={n}, got {k!r}")

    grades = [grade_trial(t, weights=weights) for t in trials]
    passed_count = sum(1 for g in grades if g.passed)
    failed_trials = tuple(g.trial_id for g in grades if not g.passed)

    pass_rate = passed_count / n
    pass_pow_k = pass_rate**k
    total_combos = math.comb(n, k)
    pass_hat_k = math.comb(passed_count, k) / total_combos if passed_count >= k else 0.0

    passing_answers: Counter[str] = Counter()
    all_answers: set[str] = set()
    for trial, grade in zip(trials, grades, strict=True):
        canon = _canonical_answer(trial.structured_answer)
        all_answers.add(canon)
        if grade.passed:
            passing_answers[canon] += 1

    consistent_combos = sum(
        math.comb(cnt, k) for cnt in passing_answers.values() if cnt >= k
    )
    tara_at_k = consistent_combos / total_combos
    deterministic_outputs = len(all_answers) == 1 and passed_count == n

    return ConsistencyReport(
        trials_total=n,
        trials_passed=passed_count,
        k=k,
        pass_rate=pass_rate,
        pass_pow_k=pass_pow_k,
        pass_hat_k=pass_hat_k,
        tara_at_k=tara_at_k,
        deterministic_outputs=deterministic_outputs,
        failed_trials=failed_trials,
    )
