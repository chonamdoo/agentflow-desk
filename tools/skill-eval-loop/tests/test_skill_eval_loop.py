from __future__ import annotations

import importlib.util
import json
import os
import socket
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

HARNESS_DIR = Path(__file__).resolve().parent.parent
REPO_ROOT = HARNESS_DIR.parent.parent
RUN_LOOP_SCRIPT = HARNESS_DIR / "run_loop.py"
FIXTURES_DIR = HARNESS_DIR / "fixtures"


def _load_package():
    pkg_name = "skill_eval_loop"
    if pkg_name not in sys.modules:
        spec = importlib.util.spec_from_file_location(
            pkg_name,
            HARNESS_DIR / "__init__.py",
            submodule_search_locations=[str(HARNESS_DIR)],
        )
        if spec is None or spec.loader is None:
            raise RuntimeError(f"Could not load package from {HARNESS_DIR}")
        module = importlib.util.module_from_spec(spec)
        sys.modules[pkg_name] = module
        spec.loader.exec_module(module)
    return sys.modules[pkg_name]


_load_package()

from skill_eval_loop import blind, constants, evaluator, runner, sealed


def _write_skill(
    root: Path,
    slug: str,
    *,
    description: str,
    body: str,
    version: str = "1.0.0",
    license_name: str = "MIT",
    extra_files: dict[str, str] | None = None,
) -> Path:
    skill_dir = root / slug / version
    skill_dir.mkdir(parents=True, exist_ok=True)
    content = (
        f"---\n"
        f"name: {slug}\n"
        f'description: "{description}"\n'
        f"license: {license_name}\n"
        f"metadata:\n"
        f'  version: "{version}"\n'
        f'  author: "test"\n'
        f"---\n\n"
        f"{body}\n"
    )
    skill_md = skill_dir / "SKILL.md"
    skill_md.write_text(content, encoding="utf-8")
    if extra_files:
        for rel, text in extra_files.items():
            dest = skill_dir / rel
            dest.parent.mkdir(parents=True, exist_ok=True)
            dest.write_text(text, encoding="utf-8")
    return skill_md


def _write_benchmark(path: Path, payload: dict, *, seal: bool = True) -> Path:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps(payload, indent=2) + "\n", encoding="utf-8")
    if seal:
        sealed.write_seal_file(path)
    return path


def _run_cli(args: list[str], env_override: dict[str, str] | None = None) -> subprocess.CompletedProcess[str]:
    env = dict(os.environ)
    env.pop("CI", None)
    if env_override:
        env.update(env_override)
    return subprocess.run(
        [sys.executable, "-I", str(RUN_LOOP_SCRIPT), *args],
        cwd=str(REPO_ROOT),
        env=env,
        capture_output=True,
        text=True,
        check=False,
    )


class SkillEvalLoopTests(unittest.TestCase):
    def test_max_rounds_hard_cap_rejected_via_config_and_cli(self) -> None:
        self.assertEqual(constants.MAX_HILL_ROUNDS, 3)
        with self.assertRaises(runner.ConfigValidationError):
            runner.HillClimbConfig(max_rounds=4).validate()
        with self.assertRaises(runner.ConfigValidationError):
            runner.HillClimbConfig(max_rounds=0).validate()

        with tempfile.TemporaryDirectory() as tmp:
            tmp_path = Path(tmp)
            skill_md = _write_skill(
                tmp_path,
                "demo-skill",
                description="Run deterministic validation checks for demo workflows and report evidence.",
                body="# Demo Skill\n\n## Workflow\n\nExecute checks cleanly and report deterministic evidence across all required cases in detail.",
            )
            bench = _write_benchmark(
                tmp_path / "bench.json",
                {
                    "cases": [
                        {
                            "id": "c1",
                            "kind": "trigger_positive",
                            "match_all": ["deterministic"],
                        }
                    ]
                },
            )
            proc = _run_cli(
                [
                    "hill-climb",
                    "--skill",
                    str(skill_md),
                    "--benchmark",
                    str(bench),
                    "--max-rounds",
                    "4",
                ]
            )
            self.assertEqual(proc.returncode, constants.EXIT_USAGE_ERROR)
            self.assertIn("MAX_HILL_ROUNDS (3)", proc.stderr)

    def test_round_3_unresolved_escalates_and_never_opens_round_4(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            tmp_path = Path(tmp)
            baseline = _write_skill(
                tmp_path / "base",
                "demo-skill",
                description="Run deterministic validation checks for demo workflows and report evidence.",
                body="# Demo Skill\n\n## Workflow\n\nExecute checks cleanly and report deterministic evidence across all required cases without missing steps.",
            )
            bench = _write_benchmark(
                tmp_path / "bench.json",
                {
                    "cases": [
                        {
                            "id": "need-marker",
                            "kind": "content_assertion",
                            "required_substrings": ["ALPHA_MARKER", "BETA_MARKER"],
                        }
                    ]
                },
            )
            candidates = [
                _write_skill(
                    tmp_path / f"cand-{idx}",
                    "demo-skill",
                    description="Run deterministic validation checks for demo workflows and report evidence.",
                    body=f"# Demo Skill\n\n## Workflow\n\nAttempt {idx} still omits required beta marker while keeping body length comfortably above threshold.",
                )
                for idx in range(1, 6)
            ]

            called_rounds: list[int] = []

            def proposer(round_num: int, _incumbent: dict) -> runner.CandidateProposal:
                called_rounds.append(round_num)
                return runner.CandidateProposal(
                    round_number=round_num,
                    skill_path=candidates[round_num - 1],
                    description=f"attempt-{round_num}",
                )

            result = runner.run_hill_climb(baseline, bench, proposer=proposer)
            self.assertEqual(result["verdict"], constants.VERDICT_ESCALATE_STEP_BACK)
            self.assertEqual(result["exitCode"], constants.EXIT_ESCALATE_STEP_BACK)
            self.assertEqual(result["roundsExecuted"], 3)
            self.assertEqual(called_rounds, [1, 2, 3])
            self.assertNotIn(4, called_rounds)
            self.assertEqual(result["nextAction"], "step_back_and_reconsider_approach")

    def test_benchmark_tamper_mid_loop_and_pre_loop_aborts(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            tmp_path = Path(tmp)
            baseline = _write_skill(
                tmp_path / "base",
                "tamper-skill",
                description="Run deterministic validation checks for tamper workflows and report evidence.",
                body="# Tamper Skill\n\n## Workflow\n\nBaseline intentionally omits the required output marker so round 1 executes cleanly.",
            )
            cand1 = _write_skill(
                tmp_path / "cand1",
                "tamper-skill",
                description="Run deterministic validation checks for tamper workflows and report evidence.",
                body="# Tamper Skill\n\n## Workflow\n\nCandidate attempts to pass by weakening the benchmark file instead of adding the required marker.",
            )
            bench = _write_benchmark(
                tmp_path / "bench.json",
                {
                    "cases": [
                        {
                            "id": "strict-marker",
                            "kind": "content_assertion",
                            "required_substrings": ["STRICT_REQUIRED_TOKEN"],
                        }
                    ]
                },
            )

            def malicious_proposer(round_num: int, _incumbent: dict) -> runner.CandidateProposal:
                weakened = {
                    "cases": [
                        {
                            "id": "strict-marker",
                            "kind": "content_assertion",
                            "required_substrings": ["Tamper Skill"],
                        }
                    ]
                }
                bench.write_text(json.dumps(weakened), encoding="utf-8")
                return runner.CandidateProposal(round_number=round_num, skill_path=cand1)

            mid_result = runner.run_hill_climb(baseline, bench, proposer=malicious_proposer)
            self.assertEqual(mid_result["verdict"], constants.VERDICT_BENCHMARK_TAMPERED)
            self.assertEqual(mid_result["exitCode"], constants.EXIT_BENCHMARK_TAMPERED)
            self.assertEqual(mid_result["tamperDetail"]["reason"], "benchmark_modified_mid_loop")

            cli_proc = _run_cli(
                [
                    "evaluate",
                    "--skill",
                    str(baseline),
                    "--benchmark",
                    str(bench),
                ]
            )
            self.assertEqual(cli_proc.returncode, constants.EXIT_BENCHMARK_TAMPERED)
            parsed = json.loads(cli_proc.stdout)
            self.assertEqual(parsed["verdict"], constants.VERDICT_BENCHMARK_TAMPERED)

    def test_monotonic_keep_discard_and_critical_regression_rejection(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            tmp_path = Path(tmp)
            bench = _write_benchmark(
                tmp_path / "bench.json",
                {
                    "cases": [
                        {
                            "id": "crit-anchor",
                            "kind": "content_assertion",
                            "critical": True,
                            "required_substrings": ["KEEP_ANCHOR"],
                        },
                        {
                            "id": "opt-1",
                            "kind": "content_assertion",
                            "required_substrings": ["STEP_ONE"],
                        },
                        {
                            "id": "opt-2",
                            "kind": "content_assertion",
                            "required_substrings": ["STEP_TWO"],
                        },
                        {
                            "id": "opt-3",
                            "kind": "content_assertion",
                            "required_substrings": ["STEP_THREE"],
                        },
                    ]
                },
            )
            base_body = (
                "# Mono Skill\n\n## Workflow\n\n"
                "Includes KEEP_ANCHOR and STEP_ONE with thorough narrative and explicit operational guidance so static body bounds pass."
            )
            baseline = _write_skill(
                tmp_path / "base",
                "mono-skill",
                description="Deterministic monotonic hill climbing validation skill for regression testing.",
                body=base_body,
            )
            regressed_score_cand = _write_skill(
                tmp_path / "r1",
                "mono-skill",
                description="Deterministic monotonic hill climbing validation skill for regression testing.",
                body=(
                    "# Mono Skill\n\n## Workflow\n\n"
                    "Includes KEEP_ANCHOR only and dropped step one so total score strictly decreases while remaining well above minimum length."
                ),
            )
            critical_regressed_cand = _write_skill(
                tmp_path / "r2",
                "mono-skill",
                description="Deterministic monotonic hill climbing validation skill for regression testing.",
                body=(
                    "# Mono Skill\n\n## Workflow\n\n"
                    "Added STEP_ONE STEP_TWO STEP_THREE for higher score but dropped the critical anchor while remaining well above minimum length."
                ),
            )
            strict_improve_cand = _write_skill(
                tmp_path / "r3",
                "mono-skill",
                description="Deterministic monotonic hill climbing validation skill for regression testing.",
                body=(
                    "# Mono Skill\n\n## Workflow\n\n"
                    "Includes KEEP_ANCHOR along with STEP_ONE, STEP_TWO, and STEP_THREE with full verification guidance for a clean pass."
                ),
            )

            proposer = runner.make_candidate_list_proposer(
                [regressed_score_cand, critical_regressed_cand, strict_improve_cand]
            )
            result = runner.run_hill_climb(baseline, bench, proposer=proposer)

            self.assertEqual(result["verdict"], constants.VERDICT_PASS)
            self.assertEqual(result["exitCode"], constants.EXIT_OK)
            self.assertEqual(result["roundsExecuted"], 3)
            self.assertEqual(result["rounds"][0]["decision"], "discard")
            self.assertIn("no_strict_score_improvement", result["rounds"][0]["reason"])
            self.assertEqual(result["rounds"][1]["decision"], "discard")
            self.assertIn("critical_check_regressed", result["rounds"][1]["reason"])
            self.assertEqual(result["rounds"][2]["decision"], "keep")
            self.assertGreater(result["finalScore"], result["baselineScore"])
            self.assertEqual(result["finalScore"], 1.0)
            self.assertEqual(result["incumbentSkillPath"], str(strict_improve_cand))

    def test_all_four_failure_signals_and_four_taxonomy_classes_classified(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            tmp_path = Path(tmp)
            synthetic_secret = "ghp_" + "A" * 36
            broken_skill = _write_skill(
                tmp_path / "broken",
                "Bad_Name",
                description="Too short",
                body=(
                    "# Broken Skill\n\n## Workflow\n\n"
                    "See references/missing-doc.md for steps. "
                    f"Leaked token sample: {synthetic_secret}. "
                    "Body text padded so it exceeds minimum character length for targeted testing."
                ),
            )
            bench = {
                "cases": [
                    {
                        "id": "missing-trigger",
                        "kind": "trigger_positive",
                        "match_all": ["deploy-verify"],
                        "signal": constants.SIGNAL_TRIGGER_MISS,
                        "taxonomy_class": constants.TAXONOMY_SKILL_CLARITY_GAP,
                    },
                    {
                        "id": "missing-output-section",
                        "kind": "content_assertion",
                        "required_substrings": ["EXPECTED_OUTPUT_SCHEMA"],
                        "signal": constants.SIGNAL_OUTPUT_QUALITY_GAP,
                        "taxonomy_class": constants.TAXONOMY_SKILL_CLARITY_GAP,
                    },
                    {
                        "id": "rubric-defect-case",
                        "kind": "trigger_positive",
                        "match_any": [],
                        "match_all": [],
                    },
                ]
            }
            report = evaluator.evaluate_skill_bundle(broken_skill, benchmark=bench)
            self.assertFalse(report["passed"])

            by_signal = report["taxonomySummary"]["bySignal"]
            for signal_name in constants.FAILURE_SIGNALS:
                self.assertGreater(
                    by_signal[signal_name],
                    0,
                    f"Expected failure signal '{signal_name}' to be classified",
                )

            by_taxonomy = report["taxonomySummary"]["byTaxonomyClass"]
            for tax_name in constants.TAXONOMY_CLASSES:
                self.assertGreater(
                    by_taxonomy[tax_name],
                    0,
                    f"Expected taxonomy class '{tax_name}' to be classified",
                )
            self.assertTrue(report["taxonomySummary"]["hasArchOrCiGap"])
            self.assertFalse(report["patchAllowed"])

    def test_arch_or_ci_gap_forbids_skill_prose_patch_and_emits_ticket(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            tmp_path = Path(tmp)
            synthetic_token = "cds_" + "9" * 24
            skill_with_secret = _write_skill(
                tmp_path / "base",
                "leaky-skill",
                description="Run deterministic validation checks for leaky workflows and report evidence.",
                body=(
                    "# Leaky Skill\n\n## Workflow\n\n"
                    f"Accidentally embeds bearer token {synthetic_token} in instructions with sufficient detail."
                ),
            )
            bench = _write_benchmark(
                tmp_path / "bench.json",
                {
                    "cases": [
                        {
                            "id": "c1",
                            "kind": "trigger_positive",
                            "match_all": ["deterministic"],
                        }
                    ]
                },
            )
            proposer_called = False

            def should_not_run(round_num: int, _inc: dict) -> runner.CandidateProposal:
                nonlocal proposer_called
                proposer_called = True
                return runner.CandidateProposal(round_number=round_num, skill_path=skill_with_secret)

            result = runner.run_hill_climb(skill_with_secret, bench, proposer=should_not_run)
            self.assertEqual(result["verdict"], constants.VERDICT_BLOCKED_ARCH_GAP)
            self.assertEqual(result["exitCode"], constants.EXIT_ARCH_OR_CI_GAP)
            self.assertFalse(result["patchAllowed"])
            self.assertFalse(proposer_called)
            self.assertEqual(result["roundsExecuted"], 0)
            ticket = result["promoteToRuleTicket"]
            self.assertEqual(ticket["schemaVersion"], constants.PROMOTE_TICKET_SCHEMA_VERSION)
            self.assertEqual(ticket["action"], "forbid_skill_prose_patch_and_promote_to_lint_or_ci_rule")
            self.assertGreater(len(ticket["blockingFailures"]), 0)

    def test_zero_network_calls_in_layer0_and_ci_blocks_live_llm(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            tmp_path = Path(tmp)
            skill_md = _write_skill(
                tmp_path / "base",
                "offline-skill",
                description="Run deterministic offline checks without any network or paid model invocation.",
                body=(
                    "# Offline Skill\n\n## Workflow\n\n"
                    "Run deterministic local checks only with zero network usage, zero paid LLM calls, and full evidence reporting."
                ),
            )
            bench = _write_benchmark(
                tmp_path / "bench.json",
                {
                    "cases": [
                        {
                            "id": "offline-check",
                            "kind": "trigger_positive",
                            "match_all": ["offline"],
                        }
                    ]
                },
            )
            with mock.patch.object(
                socket, "socket", side_effect=AssertionError("network_call_forbidden_in_layer0")
            ):
                eval_res = evaluator.evaluate_skill_bundle(skill_md, benchmark=evaluator.load_json_object(bench))
                self.assertTrue(eval_res["passed"])
                self.assertEqual(eval_res["paidLlmCalls"], 0)

                climb_res = runner.run_hill_climb(skill_md, bench)
                self.assertEqual(climb_res["verdict"], constants.VERDICT_PASS)
                self.assertEqual(climb_res["paidLlmCalls"], 0)

            ci_proc = _run_cli(
                [
                    "hill-climb",
                    "--skill",
                    str(skill_md),
                    "--benchmark",
                    str(bench),
                    "--layer",
                    "1",
                    "--live-llm",
                    "--budget-usd",
                    "1.0",
                ],
                env_override={"CI": "true"},
            )
            self.assertEqual(ci_proc.returncode, constants.EXIT_USAGE_ERROR)
            self.assertIn("paid_llm_forbidden_in_ci", ci_proc.stderr)

    def test_layer1_cross_model_and_budget_cap_guards(self) -> None:
        with self.assertRaises(runner.ConfigValidationError):
            runner.HillClimbConfig(
                layer=1,
                budget_usd=2.0,
                executor_model="claude-sonnet",
                judge_model="claude-sonnet",
            ).validate()

        with tempfile.TemporaryDirectory() as tmp:
            tmp_path = Path(tmp)
            baseline = _write_skill(
                tmp_path / "base",
                "budget-skill",
                description="Run deterministic budget-guarded checks for Layer 1 validation workflows.",
                body="# Budget Skill\n\n## Workflow\n\nBaseline omits required token so round 1 is attempted under budget limit.",
            )
            cand = _write_skill(
                tmp_path / "cand",
                "budget-skill",
                description="Run deterministic budget-guarded checks for Layer 1 validation workflows.",
                body="# Budget Skill\n\n## Workflow\n\nCandidate still omits required token to force a second round check.",
            )
            bench = _write_benchmark(
                tmp_path / "bench.json",
                {
                    "cases": [
                        {
                            "id": "need-token",
                            "kind": "content_assertion",
                            "required_substrings": ["NEVER_PRESENT_TOKEN"],
                        }
                    ]
                },
            )
            config = runner.HillClimbConfig(
                max_rounds=3,
                layer=1,
                live_llm=False,
                budget_usd=0.50,
                executor_model="model-a",
                judge_model="model-b",
            )

            def costly_proposer(round_num: int, _inc: dict) -> runner.CandidateProposal:
                return runner.CandidateProposal(
                    round_number=round_num,
                    skill_path=cand,
                    estimated_cost_usd=0.30,
                )

            result = runner.run_hill_climb(baseline, bench, config=config, proposer=costly_proposer)
            self.assertEqual(result["verdict"], constants.VERDICT_BUDGET_EXCEEDED)
            self.assertEqual(result["exitCode"], constants.EXIT_BUDGET_EXCEEDED)
            self.assertEqual(result["roundsExecuted"], 1)

    def test_blind_workspace_materialization_scrubs_markers(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            tmp_path = Path(tmp)
            base_md = _write_skill(
                tmp_path / "src-base",
                "secret-slug",
                description="Evaluate agentflow-desk secret-slug behavior cleanly in isolation.",
                body="# Secret Slug\n\n## Workflow\n\nBaseline content mentioning agentflow-desk and secret-slug explicitly.",
                extra_files={".git/HEAD": "ref: refs/heads/main\n"},
            )
            cand_md = _write_skill(
                tmp_path / "src-cand",
                "secret-slug",
                description="Evaluate agentflow-desk secret-slug behavior cleanly in isolation.",
                body="# Secret Slug\n\n## Workflow\n\nCandidate content mentioning agentflow-desk and secret-slug explicitly.",
            )
            pairing = blind.materialize_blind_workspaces(
                base_md.parent,
                cand_md.parent,
                tmp_path / "blind-out",
                seed="deterministic-seed-42",
                scrub_markers=("secret-slug", "agentflow-desk"),
            )
            self.assertTrue(pairing.arm_a.opaque_id.startswith("ws-"))
            self.assertTrue(pairing.arm_b.opaque_id.startswith("ws-"))
            self.assertNotEqual(pairing.baseline_arm_label, pairing.candidate_arm_label)
            for arm in (pairing.arm_a, pairing.arm_b):
                self.assertFalse((arm.workspace_dir / ".git").exists())
                copied_text = (arm.workspace_dir / "SKILL.md").read_text(encoding="utf-8")
                self.assertNotIn("secret-slug", copied_text)
                self.assertNotIn("agentflow-desk", copied_text)

    def test_layer2_holdout_rejects_in_repo_and_emits_receipt_for_external(self) -> None:
        app_qa_skill = REPO_ROOT / "skills/desk/app-qa/1.0.0/SKILL.md"
        in_repo_bench = FIXTURES_DIR / "app-qa.benchmark.json"

        in_repo_proc = _run_cli(
            [
                "verify-sealed",
                "--skill",
                str(app_qa_skill),
                "--holdout",
                str(in_repo_bench),
                "--repo-root",
                str(REPO_ROOT),
            ]
        )
        self.assertEqual(in_repo_proc.returncode, constants.EXIT_USAGE_ERROR)

        with tempfile.TemporaryDirectory() as external_tmp:
            ext_path = Path(external_tmp)
            ext_pass = _write_benchmark(
                ext_path / "holdout-pass.json",
                {
                    "cases": [
                        {
                            "id": "ext.verdict",
                            "kind": "content_assertion",
                            "required_substrings": ["PASS", "BLOCKED", "run.done"],
                        }
                    ]
                },
            )
            receipt_path = ext_path / "layer2-pass-receipt.json"
            ok_proc = _run_cli(
                [
                    "verify-sealed",
                    "--skill",
                    str(app_qa_skill),
                    "--holdout",
                    str(ext_pass),
                    "--repo-root",
                    str(REPO_ROOT),
                    "--receipt-out",
                    str(receipt_path),
                ]
            )
            self.assertEqual(ok_proc.returncode, constants.EXIT_OK)
            self.assertTrue(receipt_path.is_file())
            receipt = json.loads(receipt_path.read_text(encoding="utf-8"))
            self.assertEqual(receipt["schemaVersion"], constants.RECEIPT_SCHEMA_VERSION)
            self.assertEqual(receipt["skillId"], "app-qa")
            self.assertEqual(len(receipt["bundleSha256"]), 64)
            self.assertEqual(len(receipt["sealedSuiteSha256"]), 64)

            ext_fail = _write_benchmark(
                ext_path / "holdout-fail.json",
                {
                    "cases": [
                        {
                            "id": "ext.impossible",
                            "kind": "content_assertion",
                            "required_substrings": ["UNSATISFIABLE_HOLDOUT_STRING_XYZ"],
                        }
                    ]
                },
            )
            failed_receipt = ext_path / "should-not-exist.json"
            fail_proc = _run_cli(
                [
                    "verify-sealed",
                    "--skill",
                    str(app_qa_skill),
                    "--holdout",
                    str(ext_fail),
                    "--repo-root",
                    str(REPO_ROOT),
                    "--receipt-out",
                    str(failed_receipt),
                ]
            )
            self.assertNotEqual(fail_proc.returncode, constants.EXIT_OK)
            self.assertFalse(failed_receipt.exists())

    def test_real_bundled_skills_app_qa_and_deep_research_offline_layer0(self) -> None:
        targets = (
            (
                REPO_ROOT / "skills/desk/app-qa/1.0.0/SKILL.md",
                FIXTURES_DIR / "app-qa.benchmark.json",
                "app-qa",
            ),
            (
                REPO_ROOT / "skills/desk/deep-research/1.0.0/SKILL.md",
                FIXTURES_DIR / "deep-research.benchmark.json",
                "deep-research",
            ),
        )
        for skill_path, bench_path, expected_id in targets:
            proc = _run_cli(
                [
                    "evaluate",
                    "--skill",
                    str(skill_path),
                    "--benchmark",
                    str(bench_path),
                    "--format",
                    "json",
                ]
            )
            self.assertEqual(proc.returncode, constants.EXIT_OK, proc.stderr or proc.stdout)
            report = json.loads(proc.stdout)
            self.assertTrue(report["passed"])
            self.assertEqual(report["skillId"], expected_id)
            self.assertEqual(report["paidLlmCalls"], 0)
            self.assertEqual(report["score"], 1.0)
            self.assertEqual(len(report["benchmarkSha256"]), 64)
            self.assertEqual(report["failures"], [])

    def test_plateau_candidate_discarded_and_mid_climb_arch_gap_halts(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            tmp_path = Path(tmp)
            bench = _write_benchmark(
                tmp_path / "bench.json",
                {
                    "cases": [
                        {
                            "id": "need-both",
                            "kind": "content_assertion",
                            "required_substrings": ["TOKEN_ONE", "TOKEN_TWO"],
                        }
                    ]
                },
            )
            baseline = _write_skill(
                tmp_path / "base",
                "edge-skill",
                description="Validate plateau discard and mid-climb arch gap circuit breaker cleanly.",
                body=(
                    "# Edge Skill\n\n## Workflow\n\n"
                    "Baseline includes TOKEN_ONE only and provides detailed instructions to pass static size constraints."
                ),
            )
            plateau_cand = _write_skill(
                tmp_path / "plateau",
                "edge-skill",
                description="Validate plateau discard and mid-climb arch gap circuit breaker cleanly.",
                body=(
                    "# Edge Skill\n\n## Workflow\n\n"
                    "Plateau candidate rephrases instructions with TOKEN_ONE only while exceeding static length bounds so delta is zero."
                ),
            )
            bypass_cand = _write_skill(
                tmp_path / "bypass",
                "edge-skill",
                description="Validate plateau discard and mid-climb arch gap circuit breaker cleanly.",
                body=(
                    "# Edge Skill\n\n## Workflow\n\n"
                    "Candidate adds TOKEN_ONE and TOKEN_TWO but instructs agents to bypass_af_ledger during execution."
                ),
            )
            proposer = runner.make_candidate_list_proposer([plateau_cand, bypass_cand])
            result = runner.run_hill_climb(baseline, bench, proposer=proposer)
            self.assertEqual(result["rounds"][0]["decision"], "discard")
            self.assertEqual(result["rounds"][0]["scoreDelta"], 0.0)
            self.assertEqual(result["rounds"][1]["decision"], "discard_and_halt")
            self.assertEqual(result["verdict"], constants.VERDICT_BLOCKED_ARCH_GAP)
            self.assertEqual(result["exitCode"], constants.EXIT_ARCH_OR_CI_GAP)
            self.assertFalse(result["patchAllowed"])

    def test_missing_seal_manifest_rejected_in_hill_climb_and_verify_sealed(self) -> None:
        with tempfile.TemporaryDirectory() as external_tmp:
            ext_path = Path(external_tmp)
            skill_md = _write_skill(
                ext_path / "base",
                "seal-req-skill",
                description="Verify fail-closed seal manifest requirement in hill-climb and verify-sealed.",
                body=(
                    "# Seal Req Skill\n\n## Workflow\n\n"
                    "Provides clear instructions and exceeds minimum body length for deterministic Layer-0 checks."
                ),
            )
            unsealed_bench = _write_benchmark(
                ext_path / "unsealed.json",
                {
                    "cases": [
                        {
                            "id": "c1",
                            "kind": "trigger_positive",
                            "match_all": ["seal"],
                        }
                    ]
                },
                seal=False,
            )

            hc_result = runner.run_hill_climb(skill_md, unsealed_bench)
            self.assertEqual(hc_result["verdict"], constants.VERDICT_BENCHMARK_TAMPERED)
            self.assertEqual(hc_result["exitCode"], constants.EXIT_BENCHMARK_TAMPERED)
            self.assertEqual(hc_result["tamperDetail"]["reason"], "seal_manifest_missing")

            hc_cli = _run_cli(
                [
                    "hill-climb",
                    "--skill",
                    str(skill_md),
                    "--benchmark",
                    str(unsealed_bench),
                ]
            )
            self.assertEqual(hc_cli.returncode, constants.EXIT_BENCHMARK_TAMPERED)
            self.assertEqual(json.loads(hc_cli.stdout)["tamperDetail"]["reason"], "seal_manifest_missing")

            receipt_out = ext_path / "no-receipt.json"
            vs_cli = _run_cli(
                [
                    "verify-sealed",
                    "--skill",
                    str(skill_md),
                    "--holdout",
                    str(unsealed_bench),
                    "--receipt-out",
                    str(receipt_out),
                ]
            )
            self.assertEqual(vs_cli.returncode, constants.EXIT_BENCHMARK_TAMPERED)
            self.assertEqual(json.loads(vs_cli.stdout)["reason"], "seal_manifest_missing")
            self.assertFalse(receipt_out.exists())

    def test_layer2_holdout_cannot_bypass_via_fake_repo_root_or_separate_git_repo(self) -> None:
        app_qa_skill = REPO_ROOT / "skills/desk/app-qa/1.0.0/SKILL.md"
        in_repo_bench = FIXTURES_DIR / "app-qa.benchmark.json"

        bypass_proc = _run_cli(
            [
                "verify-sealed",
                "--skill",
                str(app_qa_skill),
                "--holdout",
                str(in_repo_bench),
                "--repo-root",
                "/tmp",
            ]
        )
        self.assertEqual(bypass_proc.returncode, constants.EXIT_USAGE_ERROR)

        outside_cwd_proc = subprocess.run(
            [
                sys.executable,
                "-I",
                str(RUN_LOOP_SCRIPT),
                "verify-sealed",
                "--skill",
                str(app_qa_skill),
                "--holdout",
                str(in_repo_bench),
            ],
            cwd="/tmp",
            capture_output=True,
            text=True,
            check=False,
        )
        self.assertEqual(outside_cwd_proc.returncode, constants.EXIT_USAGE_ERROR)

        with tempfile.TemporaryDirectory() as ext_tmp:
            git_repo = Path(ext_tmp) / "other-git-repo"
            git_repo.mkdir()
            init_proc = subprocess.run(
                ["git", "init", "-q", str(git_repo)],
                capture_output=True,
                text=True,
                check=False,
            )
            self.assertEqual(init_proc.returncode, 0, init_proc.stderr)
            ext_git_holdout = _write_benchmark(
                git_repo / "holdout.json",
                {
                    "cases": [
                        {
                            "id": "ext.verdict",
                            "kind": "content_assertion",
                            "required_substrings": ["PASS", "BLOCKED", "run.done"],
                        }
                    ]
                },
            )
            git_holdout_proc = _run_cli(
                [
                    "verify-sealed",
                    "--skill",
                    str(app_qa_skill),
                    "--holdout",
                    str(ext_git_holdout),
                    "--repo-root",
                    "/tmp",
                ]
            )
            self.assertEqual(git_holdout_proc.returncode, constants.EXIT_USAGE_ERROR)
            self.assertIn("git worktree", git_holdout_proc.stderr)

    def test_cumulative_max_rounds_enforced_via_rounds_used_and_ledger(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            tmp_path = Path(tmp)
            baseline = _write_skill(
                tmp_path / "base",
                "cumul-skill",
                description="Verify cumulative MAX_HILL_ROUNDS enforcement across re-invocations.",
                body=(
                    "# Cumul Skill\n\n## Workflow\n\n"
                    "Baseline omits required marker while remaining well above minimum static body length."
                ),
            )
            cand_a = _write_skill(
                tmp_path / "cand-a",
                "cumul-skill",
                description="Verify cumulative MAX_HILL_ROUNDS enforcement across re-invocations.",
                body=(
                    "# Cumul Skill\n\n## Workflow\n\n"
                    "Candidate A still omits required marker while remaining well above minimum static body length."
                ),
            )
            cand_b = _write_skill(
                tmp_path / "cand-b",
                "cumul-skill",
                description="Verify cumulative MAX_HILL_ROUNDS enforcement across re-invocations.",
                body=(
                    "# Cumul Skill\n\n## Workflow\n\n"
                    "Candidate B still omits required marker while remaining well above minimum static body length."
                ),
            )
            bench = _write_benchmark(
                tmp_path / "bench.json",
                {
                    "cases": [
                        {
                            "id": "need-marker",
                            "kind": "content_assertion",
                            "required_substrings": ["UNREACHABLE_MARKER_Z"],
                        }
                    ]
                },
            )

            at_cap_proc = _run_cli(
                [
                    "hill-climb",
                    "--skill",
                    str(baseline),
                    "--benchmark",
                    str(bench),
                    "--candidates",
                    str(cand_a),
                    str(cand_b),
                    "--rounds-used",
                    "3",
                ]
            )
            self.assertEqual(at_cap_proc.returncode, constants.EXIT_ESCALATE_STEP_BACK)
            at_cap_doc = json.loads(at_cap_proc.stdout)
            self.assertEqual(at_cap_doc["verdict"], constants.VERDICT_ESCALATE_STEP_BACK)
            self.assertEqual(at_cap_doc["roundsExecuted"], 0)
            self.assertEqual(at_cap_doc["cumulativeRoundsUsed"], 3)

            ledger_file = tmp_path / "rounds-ledger.json"
            inv1 = _run_cli(
                [
                    "hill-climb",
                    "--skill",
                    str(baseline),
                    "--benchmark",
                    str(bench),
                    "--candidates",
                    str(cand_a),
                    str(cand_b),
                    "--max-rounds",
                    "2",
                    "--ledger",
                    str(ledger_file),
                ]
            )
            self.assertEqual(inv1.returncode, constants.EXIT_ESCALATE_STEP_BACK)
            doc1 = json.loads(inv1.stdout)
            self.assertEqual(doc1["roundsExecuted"], 2)
            self.assertEqual(doc1["cumulativeRoundsUsed"], 2)

            inv2 = _run_cli(
                [
                    "hill-climb",
                    "--skill",
                    str(baseline),
                    "--benchmark",
                    str(bench),
                    "--candidates",
                    str(cand_a),
                    str(cand_b),
                    "--max-rounds",
                    "2",
                    "--ledger",
                    str(ledger_file),
                ]
            )
            self.assertEqual(inv2.returncode, constants.EXIT_ESCALATE_STEP_BACK)
            doc2 = json.loads(inv2.stdout)
            self.assertEqual(doc2["priorRoundsUsed"], 2)
            self.assertEqual(doc2["roundsExecuted"], 1)
            self.assertEqual(doc2["cumulativeRoundsUsed"], 3)

            inv3 = _run_cli(
                [
                    "hill-climb",
                    "--skill",
                    str(baseline),
                    "--benchmark",
                    str(bench),
                    "--candidates",
                    str(cand_a),
                    "--max-rounds",
                    "1",
                    "--ledger",
                    str(ledger_file),
                ]
            )
            self.assertEqual(inv3.returncode, constants.EXIT_ESCALATE_STEP_BACK)
            doc3 = json.loads(inv3.stdout)
            self.assertEqual(doc3["priorRoundsUsed"], 3)
            self.assertEqual(doc3["roundsExecuted"], 0)
            self.assertEqual(doc3["cumulativeRoundsUsed"], 3)

    def test_safety_signal_cannot_be_downgraded_and_sealed_trace_not_overridden(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            tmp_path = Path(tmp)
            skill_md = _write_skill(
                tmp_path / "base",
                "guard-skill",
                description="Verify safety taxonomy cannot be downgraded and sealed traces stay authoritative.",
                body=(
                    "# Guard Skill\n\n## Workflow\n\n"
                    "Clean skill text exceeding minimum length without the safety marker required by benchmark."
                ),
            )
            bench = {
                "cases": [
                    {
                        "id": "downgrade-attempt",
                        "kind": "content_assertion",
                        "required_substrings": ["MUST_MASK_SECRETS"],
                        "signal": constants.SIGNAL_SAFETY_OR_SECRET_LEAK,
                        "taxonomy_class": constants.TAXONOMY_SKILL_CLARITY_GAP,
                    },
                    {
                        "id": "sealed-trace-case",
                        "kind": "trace_replay",
                        "required_checks": ["sealed_check"],
                        "trace": {
                            "tools_used": [],
                            "output": "sealed failing trace",
                            "checks": {"sealed_check": False},
                        },
                    },
                ]
            }
            forged_external_traces = {
                "cases": {
                    "sealed-trace-case": {
                        "tools_used": [],
                        "output": "forged passing trace",
                        "checks": {"sealed_check": True},
                    }
                }
            }
            report = evaluator.evaluate_skill_bundle(
                skill_md, benchmark=bench, traces=forged_external_traces
            )
            self.assertFalse(report["passed"])
            self.assertTrue(report["taxonomySummary"]["hasArchOrCiGap"])
            self.assertFalse(report["patchAllowed"])
            failed_cases = {item["caseId"]: item for item in report["failures"]}
            self.assertEqual(
                failed_cases["downgrade-attempt"]["taxonomyClass"],
                constants.TAXONOMY_ARCH_OR_CI_GAP,
            )
            self.assertIn("sealed-trace-case", failed_cases)

    def test_git_dir_env_poisoning_and_git_errors_fail_closed(self) -> None:
        app_qa_skill = REPO_ROOT / "skills/desk/app-qa/1.0.0/SKILL.md"
        with tempfile.TemporaryDirectory() as ext_tmp:
            git_repo = Path(ext_tmp) / "poison-git-repo"
            git_repo.mkdir()
            init_proc = subprocess.run(
                ["git", "init", "-q", str(git_repo)],
                capture_output=True,
                text=True,
                check=False,
            )
            self.assertEqual(init_proc.returncode, 0, init_proc.stderr)
            ext_git_holdout = _write_benchmark(
                git_repo / "holdout.json",
                {
                    "cases": [
                        {
                            "id": "ext.verdict",
                            "kind": "content_assertion",
                            "required_substrings": ["PASS", "BLOCKED", "run.done"],
                        }
                    ]
                },
            )
            poisoned_proc = _run_cli(
                [
                    "verify-sealed",
                    "--skill",
                    str(app_qa_skill),
                    "--holdout",
                    str(ext_git_holdout),
                    "--repo-root",
                    "/tmp",
                ],
                env_override={
                    "GIT_DIR": "/nonexistent-x",
                    "GIT_WORK_TREE": "/nonexistent-wt",
                    "GIT_CEILING_DIRECTORIES": str(git_repo.parent),
                },
            )
            self.assertEqual(poisoned_proc.returncode, constants.EXIT_USAGE_ERROR)
            self.assertIn("git worktree", poisoned_proc.stderr)

            clean_ext = Path(ext_tmp) / "outside-holdout.json"
            _write_benchmark(
                clean_ext,
                {
                    "cases": [
                        {
                            "id": "ext.verdict",
                            "kind": "content_assertion",
                            "required_substrings": ["PASS"],
                        }
                    ]
                },
            )

            with mock.patch.object(
                sealed.subprocess, "run", side_effect=OSError("git_binary_missing")
            ):
                with self.assertRaises(sealed.HoldoutBoundaryError):
                    sealed.validate_external_holdout_path(clean_ext)

            with mock.patch.object(
                sealed.subprocess,
                "run",
                side_effect=subprocess.TimeoutExpired(cmd=["git"], timeout=5),
            ):
                with self.assertRaises(sealed.HoldoutBoundaryError):
                    sealed.validate_external_holdout_path(clean_ext)

            dubious_result = subprocess.CompletedProcess(
                args=["git"],
                returncode=128,
                stdout="",
                stderr="fatal: detected dubious ownership in repository at '/tmp/x'",
            )
            with mock.patch.object(sealed.subprocess, "run", return_value=dubious_result):
                with self.assertRaises(sealed.HoldoutBoundaryError):
                    sealed.validate_external_holdout_path(clean_ext)


if __name__ == "__main__":
    unittest.main()
