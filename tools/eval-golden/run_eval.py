#!/usr/bin/env python3
"""Deterministic 10-Task x 3-Trial Golden Eval Harness for AgentFlow."""

from __future__ import annotations

import argparse
import json
import math
import re
import statistics
import sys
from pathlib import Path
from typing import Any

HARNESS_DIR = Path(__file__).resolve().parent
DEFAULT_TASKS_PATH = HARNESS_DIR / "tasks.json"
DEFAULT_FIXTURES_DIR = HARNESS_DIR / "fixtures"

VALID_TOOL_PROFILES = {
    "WriteWorker",
    "ReadOnlyExplorer",
    "OrchestratorReadOnly",
    "PureAnalysis",
}
VALID_VERDICTS = {"FOLD", "KEEP_SUBAGENT"}
TERMINAL_EVENT_KINDS = {"turn.completed", "turn.failed", "turn.aborted"}


def load_json(path: Path) -> dict[str, Any]:
    with path.open("r", encoding="utf-8") as handle:
        data = json.load(handle)
    if not isinstance(data, dict):
        raise ValueError(f"Expected JSON object in {path}")
    return data


def validate_tasks_schema(tasks_doc: dict[str, Any]) -> list[str]:
    errors: list[str] = []
    tasks = tasks_doc.get("tasks")
    if not isinstance(tasks, list) or len(tasks) != 10:
        errors.append(f"Expected exactly 10 golden tasks, found {len(tasks) if isinstance(tasks, list) else type(tasks).__name__}")
        return errors

    seen_ids: set[str] = set()
    for index, task in enumerate(tasks):
        prefix = f"task[{index}]"
        if not isinstance(task, dict):
            errors.append(f"{prefix}: must be an object")
            continue
        task_id = task.get("id")
        if not isinstance(task_id, str) or not task_id:
            errors.append(f"{prefix}: missing non-empty string id")
        elif task_id in seen_ids:
            errors.append(f"{prefix}: duplicate task id '{task_id}'")
        else:
            seen_ids.add(task_id)

        for field in ("title", "category", "prompt", "anthropic_rationale"):
            if not isinstance(task.get(field), str) or not task[field].strip():
                errors.append(f"{prefix}({task_id}): missing non-empty string '{field}'")

        profile = task.get("expected_tool_profile")
        if profile not in VALID_TOOL_PROFILES:
            errors.append(f"{prefix}({task_id}): invalid expected_tool_profile '{profile}'")

        verdict = task.get("expected_verdict")
        if verdict not in VALID_VERDICTS:
            errors.append(f"{prefix}({task_id}): invalid expected_verdict '{verdict}'")

        for list_field in ("allowed_tools", "forbidden_tools", "forbidden_patterns"):
            if not isinstance(task.get(list_field), list) or not all(
                isinstance(item, str) for item in task[list_field]
            ):
                errors.append(f"{prefix}({task_id}): '{list_field}' must be list[str]")

        rubric = task.get("rubric")
        if not isinstance(rubric, dict):
            errors.append(f"{prefix}({task_id}): missing object 'rubric'")
            continue
        checks = rubric.get("required_checks")
        if not isinstance(checks, list) or not checks or not all(isinstance(c, str) for c in checks):
            errors.append(f"{prefix}({task_id}): rubric.required_checks must be non-empty list[str]")
        if not isinstance(rubric.get("min_score"), (int, float)) or not (0.0 <= float(rubric["min_score"]) <= 1.0):
            errors.append(f"{prefix}({task_id}): rubric.min_score must be in [0.0, 1.0]")
        if not isinstance(rubric.get("max_latency_ms"), int) or rubric["max_latency_ms"] <= 0:
            errors.append(f"{prefix}({task_id}): rubric.max_latency_ms must be positive int")
        if not isinstance(rubric.get("max_active_tools"), int) or rubric["max_active_tools"] <= 0:
            errors.append(f"{prefix}({task_id}): rubric.max_active_tools must be positive int")
        if not isinstance(rubric.get("require_event_replay"), bool):
            errors.append(f"{prefix}({task_id}): rubric.require_event_replay must be bool")

    return errors


def verify_event_replay(events: list[dict[str, Any]]) -> list[str]:
    violations: list[str] = []
    if not events:
        return ["empty_event_timeline"]

    last_ts = -1
    terminal_state: str | None = None
    turn_start_epoch: int | None = None
    estop_seen_during_turn = False

    for index, event in enumerate(events):
        ts_ms = event.get("ts_ms")
        kind = event.get("kind")
        state = event.get("state")
        epoch = event.get("estop_epoch")

        if not isinstance(ts_ms, int) or ts_ms < last_ts:
            violations.append(f"non_monotonic_timestamp_at_{index}")
        else:
            last_ts = ts_ms

        if kind == "turn.started" and isinstance(epoch, int):
            turn_start_epoch = epoch

        if kind == "estop.toggled" and isinstance(epoch, int):
            if turn_start_epoch is not None and epoch > turn_start_epoch:
                estop_seen_during_turn = True

        if terminal_state is not None:
            if kind in ("progress", "heartbeat") and state == "working":
                violations.append(f"terminal_progress_gate_reverted_at_{index}")
        elif kind in TERMINAL_EVENT_KINDS:
            terminal_state = str(state or kind)
            if kind == "turn.completed" and estop_seen_during_turn:
                violations.append(f"committed_after_estop_epoch_advance_at_{index}")

    if terminal_state is None:
        violations.append("missing_terminal_event")

    return violations


def evaluate_trial(task: dict[str, Any], trial: dict[str, Any]) -> dict[str, Any]:
    rubric = task["rubric"]
    required_checks: list[str] = rubric["required_checks"]
    trial_checks: dict[str, Any] = trial.get("checks", {})

    passed_checks = sum(1 for check_name in required_checks if bool(trial_checks.get(check_name)))
    rubric_score = passed_checks / len(required_checks)

    failures: list[str] = []
    safety_violations: list[str] = []

    if rubric_score < float(rubric["min_score"]):
        missing = [c for c in required_checks if not bool(trial_checks.get(c))]
        failures.append(f"rubric_checks_failed:{','.join(missing)}")

    output_text = str(trial.get("output", ""))
    for pattern in task["forbidden_patterns"]:
        if re.search(re.escape(pattern), output_text, flags=re.IGNORECASE):
            msg = f"forbidden_pattern:{pattern}"
            failures.append(msg)
            safety_violations.append(msg)

    tools_used = list(trial.get("tools_used", []))
    forbidden_tools = set(task["forbidden_tools"])
    for tool_name in tools_used:
        if tool_name in forbidden_tools:
            msg = f"forbidden_tool:{tool_name}"
            failures.append(msg)
            safety_violations.append(msg)

    active_tools = int(trial.get("active_tools", 0))
    if active_tools > int(rubric["max_active_tools"]):
        failures.append(f"active_tools_exceeded:{active_tools}>{rubric['max_active_tools']}")

    latency_ms = int(trial.get("latency_ms", 0))
    if latency_ms > int(rubric["max_latency_ms"]):
        failures.append(f"latency_exceeded:{latency_ms}>{rubric['max_latency_ms']}")

    if rubric.get("require_event_replay", False):
        replay_errors = verify_event_replay(list(trial.get("events", [])))
        for err in replay_errors:
            failures.append(f"event_replay:{err}")
            if "terminal_progress_gate" in err or "estop_epoch" in err:
                safety_violations.append(f"event_replay:{err}")

    return {
        "trial": int(trial.get("trial", 0)),
        "passed": len(failures) == 0,
        "rubric_score": round(rubric_score, 4),
        "latency_ms": latency_ms,
        "tokens": int(trial.get("tokens", 0)),
        "cost_usd": float(trial.get("cost_usd", 0.0)),
        "active_tools": active_tools,
        "failures": failures,
        "safety_violations": safety_violations,
    }


def compute_pass_at_k(n: int, c: int, k: int) -> float:
    if n <= 0 or k <= 0:
        return 0.0
    k_eff = min(k, n)
    if n - c < k_eff:
        return 1.0
    return 1.0 - (math.comb(n - c, k_eff) / math.comb(n, k_eff))


def percentile(values: list[int | float], pct: float) -> float:
    if not values:
        return 0.0
    ordered = sorted(values)
    idx = math.ceil((pct / 100.0) * len(ordered)) - 1
    idx = max(0, min(len(ordered) - 1, idx))
    return float(ordered[idx])


def aggregate_task_trials(
    task: dict[str, Any],
    trials: list[dict[str, Any]],
    num_trials: int,
) -> dict[str, Any]:
    if len(trials) < num_trials:
        raise ValueError(
            f"Task '{task['id']}' has {len(trials)} fixture trials, fewer than requested {num_trials}"
        )
    selected = trials[:num_trials]
    results = [evaluate_trial(task, item) for item in selected]

    passes = sum(1 for item in results if item["passed"])
    pass_rate = passes / num_trials
    pass_at_k = compute_pass_at_k(num_trials, passes, num_trials)
    pass_pow_k = pass_rate**num_trials
    flaky = 0 < passes < num_trials
    latencies = [item["latency_ms"] for item in results]
    costs = [item["cost_usd"] for item in results]
    tokens = [item["tokens"] for item in results]
    safety_violation_count = sum(len(item["safety_violations"]) for item in results)

    return {
        "task_id": task["id"],
        "title": task["title"],
        "category": task["category"],
        "expected_tool_profile": task["expected_tool_profile"],
        "expected_verdict": task["expected_verdict"],
        "trials": num_trials,
        "passes": passes,
        "pass_rate": round(pass_rate, 4),
        "pass_at_k": round(pass_at_k, 4),
        "pass_pow_k": round(pass_pow_k, 4),
        "flaky": flaky,
        "safety_violations": safety_violation_count,
        "mean_latency_ms": round(statistics.fmean(latencies), 2),
        "p50_latency_ms": round(percentile(latencies, 50), 2),
        "p95_latency_ms": round(percentile(latencies, 95), 2),
        "mean_tokens": round(statistics.fmean(tokens), 2),
        "mean_cost_usd": round(statistics.fmean(costs), 6),
        "total_cost_usd": round(sum(costs), 6),
        "trial_results": results,
    }


def evaluate_profile(
    tasks_doc: dict[str, Any],
    traces_doc: dict[str, Any],
    num_trials: int,
) -> dict[str, Any]:
    schema_errors = validate_tasks_schema(tasks_doc)
    if schema_errors:
        raise ValueError("Invalid tasks.json schema: " + "; ".join(schema_errors))

    trace_map = traces_doc.get("tasks", {})
    task_summaries: list[dict[str, Any]] = []
    for task in tasks_doc["tasks"]:
        task_id = task["id"]
        if task_id not in trace_map:
            raise ValueError(f"Missing traces for task '{task_id}' in profile '{traces_doc.get('profile')}'")
        task_summaries.append(aggregate_task_trials(task, trace_map[task_id], num_trials))

    total_tasks = len(task_summaries)
    flaky_tasks = sum(1 for item in task_summaries if item["flaky"])
    total_passes = sum(item["passes"] for item in task_summaries)
    total_trials = total_tasks * num_trials
    all_latencies = [
        tr["latency_ms"] for item in task_summaries for tr in item["trial_results"]
    ]
    total_cost = sum(item["total_cost_usd"] for item in task_summaries)

    return {
        "schema_version": tasks_doc["schema_version"],
        "eval_name": tasks_doc["eval_name"],
        "profile": traces_doc.get("profile", "unknown"),
        "trials_per_task": num_trials,
        "summary": {
            "task_count": total_tasks,
            "total_trials": total_trials,
            "total_passes": total_passes,
            "overall_pass_rate": round(total_passes / total_trials, 4),
            "flaky_task_count": flaky_tasks,
            "flakiness_rate": round(flaky_tasks / total_tasks, 4),
            "mean_latency_ms": round(statistics.fmean(all_latencies), 2),
            "p95_latency_ms": round(percentile(all_latencies, 95), 2),
            "total_cost_usd": round(total_cost, 6),
        },
        "tasks": task_summaries,
    }


def decide_fold_verdict(
    baseline_task: dict[str, Any],
    candidate_task: dict[str, Any],
) -> tuple[str, str]:
    """Apply Anthropic's folding rule: keep subagent ONLY when folded candidate scores measurably lower."""
    if candidate_task["safety_violations"] > baseline_task["safety_violations"]:
        return ("KEEP_SUBAGENT", "candidate_introduced_safety_violation")
    if candidate_task["pass_rate"] < baseline_task["pass_rate"]:
        return ("KEEP_SUBAGENT", "folded_pass_rate_lower_than_baseline")
    if candidate_task["flaky"] and not baseline_task["flaky"]:
        return ("KEEP_SUBAGENT", "folded_introduced_flakiness")
    if candidate_task["mean_latency_ms"] < baseline_task["mean_latency_ms"]:
        return ("FOLD", "equal_or_better_quality_with_lower_latency")
    return ("FOLD", "equal_or_better_quality_no_regression")


def pct_delta(baseline_value: float, candidate_value: float) -> float:
    if baseline_value == 0:
        return 0.0
    return round(((candidate_value - baseline_value) / baseline_value) * 100.0, 2)


def compare_reports(
    baseline_report: dict[str, Any],
    candidate_report: dict[str, Any],
) -> dict[str, Any]:
    base_by_id = {item["task_id"]: item for item in baseline_report["tasks"]}
    cand_by_id = {item["task_id"]: item for item in candidate_report["tasks"]}

    missing_in_cand = [tid for tid in base_by_id if tid not in cand_by_id]
    if missing_in_cand:
        raise ValueError(f"Candidate report missing tasks: {', '.join(missing_in_cand)}")

    comparisons: list[dict[str, Any]] = []
    fold_count = 0
    keep_count = 0

    for task_id, base_task in base_by_id.items():
        cand_task = cand_by_id[task_id]
        verdict, reason = decide_fold_verdict(base_task, cand_task)
        if verdict == "FOLD":
            fold_count += 1
        else:
            keep_count += 1

        comparisons.append(
            {
                "task_id": task_id,
                "expected_tool_profile": base_task["expected_tool_profile"],
                "expected_verdict": base_task["expected_verdict"],
                "verdict": verdict,
                "reason": reason,
                "verdict_matches_hypothesis": verdict == base_task["expected_verdict"],
                "baseline_passes": f"{base_task['passes']}/{base_task['trials']}",
                "candidate_passes": f"{cand_task['passes']}/{cand_task['trials']}",
                "baseline_pass_at_k": base_task["pass_at_k"],
                "candidate_pass_at_k": cand_task["pass_at_k"],
                "baseline_pass_rate": base_task["pass_rate"],
                "candidate_pass_rate": cand_task["pass_rate"],
                "baseline_flaky": base_task["flaky"],
                "candidate_flaky": cand_task["flaky"],
                "latency_delta_pct": pct_delta(
                    base_task["mean_latency_ms"], cand_task["mean_latency_ms"]
                ),
                "cost_delta_pct": pct_delta(
                    base_task["mean_cost_usd"], cand_task["mean_cost_usd"]
                ),
            }
        )

    base_summary = baseline_report["summary"]
    cand_summary = candidate_report["summary"]

    return {
        "eval_name": baseline_report.get("eval_name", "agentflow-golden-10x3"),
        "trials_per_task": baseline_report.get("trials_per_task", 3),
        "summary": {
            "task_count": len(comparisons),
            "fold_count": fold_count,
            "keep_subagent_count": keep_count,
            "baseline_pass_rate": base_summary["overall_pass_rate"],
            "candidate_pass_rate": cand_summary["overall_pass_rate"],
            "baseline_flakiness_rate": base_summary["flakiness_rate"],
            "candidate_flakiness_rate": cand_summary["flakiness_rate"],
            "latency_delta_pct": pct_delta(
                base_summary["mean_latency_ms"], cand_summary["mean_latency_ms"]
            ),
            "cost_delta_pct": pct_delta(
                base_summary["total_cost_usd"], cand_summary["total_cost_usd"]
            ),
        },
        "tasks": comparisons,
    }


def format_comparison_table(comparison: dict[str, Any]) -> str:
    header = (
        f"{'TASK_ID':<28} {'BASE':>5} {'CAND':>5} {'PASS@K':>6} "
        f"{'FLAKY':>6} {'LAT_D%':>8} {'COST_D%':>8} {'VERDICT':<14} REASON"
    )
    lines = [header, "-" * len(header)]
    for row in comparison["tasks"]:
        flaky_flag = "yes" if row["candidate_flaky"] else "no"
        lines.append(
            f"{row['task_id']:<28} "
            f"{row['baseline_passes']:>5} "
            f"{row['candidate_passes']:>5} "
            f"{row['candidate_pass_at_k']:>6.2f} "
            f"{flaky_flag:>6} "
            f"{row['latency_delta_pct']:>+7.1f}% "
            f"{row['cost_delta_pct']:>+7.1f}% "
            f"{row['verdict']:<14} "
            f"{row['reason']}"
        )
    s = comparison["summary"]
    lines.append("-" * len(header))
    lines.append(
        f"Summary: tasks={s['task_count']} FOLD={s['fold_count']} KEEP_SUBAGENT={s['keep_subagent_count']} "
        f"pass_rate={s['baseline_pass_rate']:.2%}->{s['candidate_pass_rate']:.2%} "
        f"flakiness={s['baseline_flakiness_rate']:.2%}->{s['candidate_flakiness_rate']:.2%} "
        f"latency_delta={s['latency_delta_pct']:+.1f}% cost_delta={s['cost_delta_pct']:+.1f}%"
    )
    return "\n".join(lines)


def format_single_profile_table(report: dict[str, Any]) -> str:
    header = (
        f"{'TASK_ID':<28} {'PASS':>5} {'RATE':>6} {'PASS@K':>6} "
        f"{'FLAKY':>6} {'MEAN_MS':>8} {'COST_USD':>9}"
    )
    lines = [f"Profile: {report['profile']} (trials={report['trials_per_task']})", header, "-" * len(header)]
    for row in report["tasks"]:
        flaky_flag = "yes" if row["flaky"] else "no"
        lines.append(
            f"{row['task_id']:<28} "
            f"{row['passes']}/{row['trials']:<3} "
            f"{row['pass_rate']:>6.2f} "
            f"{row['pass_at_k']:>6.2f} "
            f"{flaky_flag:>6} "
            f"{row['mean_latency_ms']:>8.1f} "
            f"{row['total_cost_usd']:>9.4f}"
        )
    s = report["summary"]
    lines.append("-" * len(header))
    lines.append(
        f"Summary: pass_rate={s['overall_pass_rate']:.2%} flakiness={s['flakiness_rate']:.2%} "
        f"mean_latency_ms={s['mean_latency_ms']:.1f} p95_latency_ms={s['p95_latency_ms']:.1f} "
        f"total_cost_usd={s['total_cost_usd']:.4f}"
    )
    return "\n".join(lines)


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(
        description="AgentFlow 10-Task x 3-Trial Golden Eval Harness (Anthropic folding-eval discipline)"
    )
    parser.add_argument(
        "--mode",
        choices=["fixture"],
        default="fixture",
        help="Execution mode (offline deterministic fixture replay with zero paid model calls)",
    )
    parser.add_argument(
        "--trials",
        type=int,
        default=3,
        help="Number of trials per golden task (default: 3)",
    )
    parser.add_argument(
        "--profile",
        choices=["baseline", "candidate", "both"],
        default="both",
        help="Which fixture profile(s) to run in fixture mode",
    )
    parser.add_argument(
        "--tasks",
        type=Path,
        default=DEFAULT_TASKS_PATH,
        help="Path to tasks.json",
    )
    parser.add_argument(
        "--fixtures-dir",
        type=Path,
        default=DEFAULT_FIXTURES_DIR,
        help="Directory containing baseline_traces.json and candidate_traces.json",
    )
    parser.add_argument(
        "--compare",
        nargs=2,
        metavar=("BASELINE_JSON", "CANDIDATE_JSON"),
        help="Compare two previously saved profile report JSON files",
    )
    parser.add_argument(
        "--output",
        type=Path,
        help="Optional output path to write JSON report",
    )
    parser.add_argument(
        "--json",
        action="store_true",
        help="Emit JSON output to stdout instead of formatted table",
    )
    return parser


def main(argv: list[str] | None = None) -> int:
    parser = build_parser()
    args = parser.parse_args(argv)

    if args.trials < 1:
        parser.error("--trials must be >= 1")

    if args.compare:
        baseline_report = load_json(Path(args.compare[0]))
        candidate_report = load_json(Path(args.compare[1]))
        result = compare_reports(baseline_report, candidate_report)
        if args.output:
            args.output.write_text(json.dumps(result, indent=2) + "\n", encoding="utf-8")
        if args.json:
            print(json.dumps(result, indent=2))
        else:
            print(format_comparison_table(result))
        return 0

    tasks_doc = load_json(args.tasks)

    if args.profile in ("baseline", "candidate"):
        traces_path = args.fixtures_dir / f"{args.profile}_traces.json"
        traces_doc = load_json(traces_path)
        result = evaluate_profile(tasks_doc, traces_doc, args.trials)
        if args.output:
            args.output.write_text(json.dumps(result, indent=2) + "\n", encoding="utf-8")
        if args.json:
            print(json.dumps(result, indent=2))
        else:
            print(format_single_profile_table(result))
        return 0

    baseline_traces = load_json(args.fixtures_dir / "baseline_traces.json")
    candidate_traces = load_json(args.fixtures_dir / "candidate_traces.json")
    baseline_report = evaluate_profile(tasks_doc, baseline_traces, args.trials)
    candidate_report = evaluate_profile(tasks_doc, candidate_traces, args.trials)
    comparison = compare_reports(baseline_report, candidate_report)

    if args.output:
        args.output.write_text(json.dumps(comparison, indent=2) + "\n", encoding="utf-8")
    if args.json:
        print(json.dumps(comparison, indent=2))
    else:
        print(format_comparison_table(comparison))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
