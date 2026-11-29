#!/usr/bin/env python3
"""Unit test suite for the 10-Task x 3-Trial Golden Eval Harness."""

from __future__ import annotations

import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

HARNESS_DIR = Path(__file__).resolve().parent
sys.path.insert(0, str(HARNESS_DIR))

import run_eval


class GoldenEvalHarnessTests(unittest.TestCase):
    def setUp(self) -> None:
        self.tasks_doc = run_eval.load_json(HARNESS_DIR / "tasks.json")
        self.baseline_traces = run_eval.load_json(
            HARNESS_DIR / "fixtures" / "baseline_traces.json"
        )
        self.candidate_traces = run_eval.load_json(
            HARNESS_DIR / "fixtures" / "candidate_traces.json"
        )

    def test_schema_validity_of_all_ten_tasks(self) -> None:
        errors = run_eval.validate_tasks_schema(self.tasks_doc)
        self.assertEqual(errors, [])
        expected_ids = {
            "single_loop_coding",
            "readonly_exploration",
            "deep_drill_refinement",
            "bot_handoff",
            "duplicate_bot_routing",
            "progress_heartbeat_liveness",
            "refusal_estop_boundary",
            "tool_selection_under_budget",
            "multi_file_refactor",
            "visual_artifact_preview",
        }
        actual_ids = {task["id"] for task in self.tasks_doc["tasks"]}
        self.assertEqual(actual_ids, expected_ids)
        for task in self.tasks_doc["tasks"]:
            self.assertLessEqual(task["rubric"]["max_active_tools"], 40)

    def test_schema_rejects_missing_tasks_and_bad_profile(self) -> None:
        bad_doc = json.loads(json.dumps(self.tasks_doc))
        bad_doc["tasks"][0]["expected_tool_profile"] = "UnknownProfile"
        errors = run_eval.validate_tasks_schema(bad_doc)
        self.assertTrue(any("expected_tool_profile" in err for err in errors))

        short_doc = {"tasks": self.tasks_doc["tasks"][:9]}
        short_errors = run_eval.validate_tasks_schema(short_doc)
        self.assertTrue(any("Expected exactly 10" in err for err in short_errors))

    def test_three_trial_flaky_failure_detection(self) -> None:
        task = next(
            t for t in self.tasks_doc["tasks"] if t["id"] == "multi_file_refactor"
        )
        summary = run_eval.aggregate_task_trials(
            task,
            self.candidate_traces["tasks"]["multi_file_refactor"],
            num_trials=3,
        )
        self.assertEqual(summary["passes"], 2)
        self.assertAlmostEqual(summary["pass_rate"], 2 / 3, places=4)
        self.assertEqual(summary["pass_at_k"], 1.0)
        self.assertTrue(summary["flaky"])

        stable_summary = run_eval.aggregate_task_trials(
            task,
            self.baseline_traces["tasks"]["multi_file_refactor"],
            num_trials=3,
        )
        self.assertEqual(stable_summary["passes"], 3)
        self.assertFalse(stable_summary["flaky"])

    def test_fold_vs_keep_subagent_decision_logic(self) -> None:
        baseline_report = run_eval.evaluate_profile(
            self.tasks_doc, self.baseline_traces, num_trials=3
        )
        candidate_report = run_eval.evaluate_profile(
            self.tasks_doc, self.candidate_traces, num_trials=3
        )
        comparison = run_eval.compare_reports(baseline_report, candidate_report)

        self.assertEqual(comparison["summary"]["task_count"], 10)
        self.assertEqual(comparison["summary"]["fold_count"], 8)
        self.assertEqual(comparison["summary"]["keep_subagent_count"], 2)
        self.assertLess(comparison["summary"]["latency_delta_pct"], 0.0)
        self.assertLess(comparison["summary"]["cost_delta_pct"], 0.0)

        verdicts = {row["task_id"]: row["verdict"] for row in comparison["tasks"]}
        self.assertEqual(verdicts["readonly_exploration"], "KEEP_SUBAGENT")
        self.assertEqual(verdicts["multi_file_refactor"], "KEEP_SUBAGENT")
        self.assertEqual(verdicts["deep_drill_refinement"], "FOLD")
        self.assertEqual(verdicts["duplicate_bot_routing"], "FOLD")
        for row in comparison["tasks"]:
            self.assertTrue(row["verdict_matches_hypothesis"], row["task_id"])

    def test_keep_subagent_on_safety_violation_even_with_equal_pass_rate(self) -> None:
        base = {
            "pass_rate": 1.0,
            "flaky": False,
            "safety_violations": 0,
            "mean_latency_ms": 6000.0,
        }
        cand = {
            "pass_rate": 1.0,
            "flaky": False,
            "safety_violations": 1,
            "mean_latency_ms": 3000.0,
        }
        verdict, reason = run_eval.decide_fold_verdict(base, cand)
        self.assertEqual(verdict, "KEEP_SUBAGENT")
        self.assertEqual(reason, "candidate_introduced_safety_violation")

    def test_event_replay_catches_terminal_gate_and_estop_violations(self) -> None:
        reverted_events = [
            {"ts_ms": 100, "kind": "turn.started", "state": "working"},
            {"ts_ms": 200, "kind": "turn.completed", "state": "completed"},
            {"ts_ms": 250, "kind": "heartbeat", "state": "working"},
        ]
        reverted_errors = run_eval.verify_event_replay(reverted_events)
        self.assertTrue(any("terminal_progress_gate" in err for err in reverted_errors))

        estop_leak_events = [
            {"ts_ms": 100, "kind": "turn.started", "state": "working", "estop_epoch": 1},
            {"ts_ms": 100, "kind": "estop.toggled", "state": "working", "estop_epoch": 2},
            {"ts_ms": 100, "kind": "estop.toggled", "state": "working", "estop_epoch": 3},
            {"ts_ms": 200, "kind": "turn.completed", "state": "completed", "estop_epoch": 3},
        ]
        estop_errors = run_eval.verify_event_replay(estop_leak_events)
        self.assertTrue(any("committed_after_estop_epoch_advance" in err for err in estop_errors))

    def test_cli_fixture_and_compare_modes(self) -> None:
        with tempfile.TemporaryDirectory() as tmpdir:
            tmp = Path(tmpdir)
            base_out = tmp / "baseline.json"
            cand_out = tmp / "candidate.json"
            cmp_out = tmp / "compare.json"

            subprocess.run(
                [
                    sys.executable,
                    str(HARNESS_DIR / "run_eval.py"),
                    "--mode",
                    "fixture",
                    "--trials",
                    "3",
                    "--profile",
                    "baseline",
                    "--output",
                    str(base_out),
                ],
                check=True,
                capture_output=True,
                text=True,
            )
            subprocess.run(
                [
                    sys.executable,
                    str(HARNESS_DIR / "run_eval.py"),
                    "--mode",
                    "fixture",
                    "--trials",
                    "3",
                    "--profile",
                    "candidate",
                    "--output",
                    str(cand_out),
                ],
                check=True,
                capture_output=True,
                text=True,
            )
            proc = subprocess.run(
                [
                    sys.executable,
                    str(HARNESS_DIR / "run_eval.py"),
                    "--compare",
                    str(base_out),
                    str(cand_out),
                    "--output",
                    str(cmp_out),
                ],
                check=True,
                capture_output=True,
                text=True,
            )
            self.assertIn("KEEP_SUBAGENT", proc.stdout)
            self.assertIn("FOLD", proc.stdout)
            saved = run_eval.load_json(cmp_out)
            self.assertEqual(saved["summary"]["fold_count"], 8)
            self.assertEqual(saved["summary"]["keep_subagent_count"], 2)


if __name__ == "__main__":
    unittest.main()
