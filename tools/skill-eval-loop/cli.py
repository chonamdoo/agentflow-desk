from __future__ import annotations

import argparse
import json
import sys
from pathlib import Path
from typing import Any

from .constants import (
    EXIT_ARCH_OR_CI_GAP,
    EXIT_BENCHMARK_TAMPERED,
    EXIT_FAILED,
    EXIT_OK,
    EXIT_USAGE_ERROR,
    MAX_HILL_ROUNDS,
    VERDICT_BENCHMARK_TAMPERED,
)
from .evaluator import evaluate_skill_bundle, load_json_object, strip_internal_fields
from .runner import (
    ConfigValidationError,
    HillClimbConfig,
    make_candidate_list_proposer,
    run_hill_climb,
)
from .sealed import (
    BenchmarkTamperedError,
    HoldoutBoundaryError,
    build_layer2_pass_receipt,
    capture_benchmark_seal,
    validate_external_holdout_path,
    verify_benchmark_seal,
    write_seal_file,
)


def _format_report(payload: dict[str, Any], fmt: str) -> str:
    if fmt == "json":
        return json.dumps(payload, indent=2, ensure_ascii=False)
    lines: list[str] = []
    verdict = payload.get("verdict")
    if verdict:
        lines.append(
            f"verdict={verdict} exit={payload.get('exitCode')} "
            f"rounds={payload.get('roundsExecuted')}/{payload.get('maxRounds')} "
            f"cumulative={payload.get('cumulativeRoundsUsed', payload.get('roundsExecuted'))}/{MAX_HILL_ROUNDS}"
        )
        if "baselineScore" in payload and "finalScore" in payload:
            lines.append(
                f"score={payload['baselineScore']:.4f}->{payload['finalScore']:.4f}"
            )
    else:
        lines.append(
            f"skill={payload.get('skillId')}@{payload.get('skillVersion')} "
            f"passed={payload.get('passed')} score={payload.get('score', 0.0):.4f} "
            f"checks={payload.get('passedChecks')}/{payload.get('totalChecks')}"
        )
        for failure in payload.get("failures", []):
            lines.append(
                f"  - [{failure['signal']} | {failure['taxonomyClass']}] "
                f"{failure['caseId']}::{failure['checkId']}: {failure['message']}"
            )
    return "\n".join(lines)


def _emit_output(payload: dict[str, Any], fmt: str, output_path: Path | None) -> None:
    rendered = _format_report(payload, fmt)
    print(rendered)
    if output_path is not None:
        output_path.parent.mkdir(parents=True, exist_ok=True)
        output_path.write_text(
            json.dumps(payload, indent=2, ensure_ascii=False) + "\n",
            encoding="utf-8",
        )


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(
        prog="skill-eval-loop",
        description="Offline-first bounded skill evaluation and hill-climbing harness (MAX_HILL_ROUNDS=3)",
    )
    sub = parser.add_subparsers(dest="command", required=True)

    eval_cmd = sub.add_parser("evaluate", help="Run Layer-0 deterministic evaluation on a SKILL.md bundle")
    eval_cmd.add_argument("--skill", type=Path, required=True, help="Path to SKILL.md or skill version directory")
    eval_cmd.add_argument("--benchmark", type=Path, help="Optional sealed benchmark JSON")
    eval_cmd.add_argument("--seal", type=Path, help="Optional explicit .sha256 seal manifest for benchmark")
    eval_cmd.add_argument("--traces", type=Path, help="Optional recorded offline trace fixture JSON")
    eval_cmd.add_argument("--format", choices=["json", "text"], default="json")
    eval_cmd.add_argument("--output", type=Path)

    hill_cmd = sub.add_parser(
        "hill-climb",
        help=f"Run bounded hill-climbing loop (hard cap MAX_HILL_ROUNDS={MAX_HILL_ROUNDS})",
    )
    hill_cmd.add_argument("--skill", type=Path, required=True, help="Baseline SKILL.md or skill version directory")
    hill_cmd.add_argument("--benchmark", type=Path, required=True, help="Sealed benchmark JSON")
    hill_cmd.add_argument("--seal", type=Path, help="Optional explicit .sha256 seal manifest for benchmark")
    hill_cmd.add_argument("--traces", type=Path, help="Optional baseline trace fixture JSON")
    hill_cmd.add_argument("--candidates", type=Path, nargs="*", default=[], help="Ordered candidate skill revisions")
    hill_cmd.add_argument("--max-rounds", type=int, default=MAX_HILL_ROUNDS)
    hill_cmd.add_argument("--rounds-used", type=int, default=0, help="Prior rounds already spent on this skill+benchmark")
    hill_cmd.add_argument("--ledger", type=Path, help="Optional JSON ledger persisting cumulative rounds per (skill_id, benchmark_sha256)")
    hill_cmd.add_argument("--layer", type=int, default=0)
    hill_cmd.add_argument("--live-llm", action="store_true", default=False)
    hill_cmd.add_argument("--budget-usd", type=float, default=0.0)
    hill_cmd.add_argument("--executor-model", type=str, default="")
    hill_cmd.add_argument("--judge-model", type=str, default="")
    hill_cmd.add_argument("--format", choices=["json", "text"], default="json")
    hill_cmd.add_argument("--output", type=Path)

    sealed_cmd = sub.add_parser(
        "verify-sealed",
        help="Verify external Layer-2 sealed holdout suite and emit tamper-evident pass receipt",
    )
    sealed_cmd.add_argument("--skill", type=Path, required=True)
    sealed_cmd.add_argument("--holdout", type=Path, required=True)
    sealed_cmd.add_argument("--seal", type=Path)
    sealed_cmd.add_argument("--repo-root", type=Path, default=None)
    sealed_cmd.add_argument("--receipt-out", type=Path)
    sealed_cmd.add_argument("--format", choices=["json", "text"], default="json")

    seal_cmd = sub.add_parser("seal-benchmark", help="Write SHA-256 seal manifest for a benchmark JSON")
    seal_cmd.add_argument("--benchmark", type=Path, required=True)
    seal_cmd.add_argument("--output", type=Path)

    return parser


def _handle_evaluate(args: argparse.Namespace) -> int:
    benchmark_doc: dict[str, Any] | None = None
    seal = None
    if args.benchmark is not None:
        try:
            seal = capture_benchmark_seal(
                args.benchmark,
                manifest_path=args.seal,
                require_manifest=args.seal is not None,
            )
            benchmark_doc = seal.benchmark_doc
        except BenchmarkTamperedError as exc:
            payload = {
                "verdict": VERDICT_BENCHMARK_TAMPERED,
                "exitCode": EXIT_BENCHMARK_TAMPERED,
                "detail": str(exc),
                "reason": exc.reason,
            }
            _emit_output(payload, args.format, args.output)
            return EXIT_BENCHMARK_TAMPERED

    traces_doc = load_json_object(args.traces) if args.traces is not None else None
    report = evaluate_skill_bundle(args.skill, benchmark=benchmark_doc, traces=traces_doc)

    if seal is not None:
        try:
            verify_benchmark_seal(seal)
        except BenchmarkTamperedError as exc:
            payload = {
                "verdict": VERDICT_BENCHMARK_TAMPERED,
                "exitCode": EXIT_BENCHMARK_TAMPERED,
                "detail": str(exc),
                "reason": exc.reason,
            }
            _emit_output(payload, args.format, args.output)
            return EXIT_BENCHMARK_TAMPERED
        report["benchmarkPath"] = str(seal.benchmark_path)
        report["benchmarkSha256"] = seal.digest_sha256

    public_report = strip_internal_fields(report)
    _emit_output(public_report, args.format, args.output)
    if public_report["passed"]:
        return EXIT_OK
    if public_report["taxonomySummary"]["hasArchOrCiGap"]:
        return EXIT_ARCH_OR_CI_GAP
    return EXIT_FAILED


def _handle_hill_climb(args: argparse.Namespace) -> int:
    config = HillClimbConfig(
        max_rounds=args.max_rounds,
        rounds_used=args.rounds_used,
        ledger_path=args.ledger,
        layer=args.layer,
        live_llm=args.live_llm,
        budget_usd=args.budget_usd,
        executor_model=args.executor_model,
        judge_model=args.judge_model,
    )
    try:
        config.validate()
    except ConfigValidationError as exc:
        print(f"ERROR: {exc}", file=sys.stderr)
        return EXIT_USAGE_ERROR

    baseline_traces = load_json_object(args.traces) if args.traces is not None else None
    proposer = make_candidate_list_proposer(list(args.candidates)) if args.candidates else None
    result = run_hill_climb(
        args.skill,
        args.benchmark,
        config=config,
        proposer=proposer,
        manifest_path=args.seal,
        baseline_traces=baseline_traces,
    )
    _emit_output(result, args.format, args.output)
    return int(result["exitCode"])


def _handle_verify_sealed(args: argparse.Namespace) -> int:
    try:
        validate_external_holdout_path(args.holdout, extra_repo_root=args.repo_root)
    except HoldoutBoundaryError as exc:
        print(f"ERROR: {exc}", file=sys.stderr)
        return EXIT_USAGE_ERROR

    try:
        seal = capture_benchmark_seal(
            args.holdout,
            manifest_path=args.seal,
            require_manifest=True,
        )
    except BenchmarkTamperedError as exc:
        payload = {
            "verdict": VERDICT_BENCHMARK_TAMPERED,
            "exitCode": EXIT_BENCHMARK_TAMPERED,
            "detail": str(exc),
            "reason": exc.reason,
        }
        _emit_output(payload, args.format, None)
        return EXIT_BENCHMARK_TAMPERED

    report = strip_internal_fields(evaluate_skill_bundle(args.skill, benchmark=seal.benchmark_doc))
    if not report["passed"]:
        _emit_output(report, args.format, None)
        return EXIT_ARCH_OR_CI_GAP if report["taxonomySummary"]["hasArchOrCiGap"] else EXIT_FAILED

    try:
        receipt = build_layer2_pass_receipt(
            skill_path=args.skill,
            holdout_suite_path=args.holdout,
            repo_root=args.repo_root,
            eval_report=report,
            seal=seal,
        )
    except (HoldoutBoundaryError, BenchmarkTamperedError) as exc:
        print(f"ERROR: {exc}", file=sys.stderr)
        return EXIT_BENCHMARK_TAMPERED if isinstance(exc, BenchmarkTamperedError) else EXIT_USAGE_ERROR

    _emit_output(receipt, args.format, args.receipt_out)
    return EXIT_OK


def _handle_seal_benchmark(args: argparse.Namespace) -> int:
    seal_path, digest = write_seal_file(args.benchmark, seal_path=args.output)
    print(json.dumps({"sealPath": str(seal_path), "sha256": digest}, indent=2))
    return EXIT_OK


def main(argv: list[str] | None = None) -> int:
    parser = build_parser()
    args = parser.parse_args(argv)
    if args.command == "evaluate":
        return _handle_evaluate(args)
    if args.command == "hill-climb":
        return _handle_hill_climb(args)
    if args.command == "verify-sealed":
        return _handle_verify_sealed(args)
    if args.command == "seal-benchmark":
        return _handle_seal_benchmark(args)
    return EXIT_USAGE_ERROR
