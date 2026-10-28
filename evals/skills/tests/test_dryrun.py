"""Fixture-provider dry run of the three arms (design §17 C-skill; no model calls)."""

from __future__ import annotations

import json
import sys
from pathlib import Path

import pytest

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))

from harness import analyze, budget, runner  # noqa: E402

REPO = Path(__file__).resolve().parents[3]
AF = REPO / "target" / "x86_64-unknown-linux-musl" / "release" / "af"


@pytest.fixture(scope="module")
def af_bin():
    if not AF.is_file():
        pytest.fail(f"build the af binary first: {AF}")
    return AF


def test_the_three_arms_run_end_to_end_and_are_judged_by_the_oracle(af_bin, tmp_path):
    host = runner.FixtureHost({"on": "reference", "native": "rule_broken", "off": "rule_broken"})
    acc = budget.Accountant(job_cap_usd=400, run_cap_usd=8)
    results = runner.run_plan(host, [("py-duration", "S1")], acc, tmp_path / "results.jsonl", af_bin=af_bin)
    assert [r.arm for r in results] == ["on", "native", "off"]
    by_arm = {r.arm: r for r in results}
    assert by_arm["on"].success and all(by_arm["on"].rules.values())
    assert by_arm["native"].success and not all(by_arm["native"].rules.values())
    lines = [json.loads(l) for l in (tmp_path / "results.jsonl").read_text().splitlines()]
    assert len(lines) == 3 and lines[0]["arm"] == "on"
    out = analyze.verdict(results, [("py-duration", "S1")])
    assert out["pairs"] == 1 and out["overall"] == "inconclusive"  # n = 1 never proves anything
    assert out["regressions"] == []


def test_the_budget_stop_leaves_the_stratum_incomplete_and_inconclusive(af_bin, tmp_path):
    host = runner.FixtureHost({"on": "reference", "native": "reference", "off": "reference"}, usd=None)
    acc = budget.Accountant(job_cap_usd=20, run_cap_usd=8)  # null usd is charged the cap
    results = runner.run_plan(host, [("py-duration", "S1")], acc, tmp_path / "r.jsonl", af_bin=af_bin)
    assert len(results) == 2 and acc.total == 16 and not acc.can_launch()
    assert all(r.usd is None for r in results)  # the analysis keeps null as null
    out = analyze.verdict(results, [("py-duration", "S1")])
    assert out == {"overall": "inconclusive", "reason": "incomplete_or_invalid_strata", "strata": ["S1"]}


def test_a_pin_drift_makes_the_run_invalid(af_bin, tmp_path):
    host = runner.FixtureHost({"on": "reference", "native": "reference", "off": "reference"})
    pins = {"host": {"version": "2.1.312", "binary_sha256": "a" * 64}, "model": {"requested": "claude-opus-5-5"},
            "treatment_digest": "b" * 64}
    result = runner.run_one(host, "py-duration", "S1", "off", pins=pins)  # off: no treatment to compare
    assert not result.valid and {"host_version", "model_observed"} <= set(result.drift)


def test_a_regression_is_listed_per_task(af_bin, tmp_path):
    host = runner.FixtureHost({"on": "canary_only", "native": "reference", "off": "reference"})
    results = [runner.run_one(host, "py-duration", "S1", arm, af_bin=af_bin) for arm in runner.ARMS]
    for r in results:
        if r.arm == "on":
            r.success = False  # a behaviour regression of the on arm on this task
    out = analyze.verdict(results, [("py-duration", "S1")])
    assert out["regressions"] == ["py-duration:S1"]


def test_a_budget_stop_between_triples_leaves_the_unrun_stratum_inconclusive(af_bin, tmp_path):
    """Codex review P2: the analysis knows the plan — a stratum whose planned
    task never ran is inconclusive, not analysed on the tasks that finished."""
    host = runner.FixtureHost({"on": "reference", "native": "rule_broken", "off": "reference"}, usd=4.0)
    plan = [("py-duration", "S1"), ("py-slug", "S2")]
    acc = budget.Accountant(job_cap_usd=20, run_cap_usd=8)  # 3 runs × $4 = 12, then 12 + 8 = 20 fits; 4th: 16+8 > 20
    results = runner.run_plan(host, plan, acc, tmp_path / "r.jsonl", af_bin=af_bin)
    assert {r.task for r in results} <= {"py-duration", "py-slug"} and len(results) < 6
    out = analyze.verdict(results, plan)
    assert out["overall"] == "inconclusive" and "S2" in out["strata"]


def test_treatment_drift_is_checked_against_what_the_on_arm_really_pinned(af_bin, tmp_path):
    """Codex review P2: the on arm's observed treatment digest comes from the
    af run it started (`bundle.pinned`), never from the pin itself; a
    different pin is drift."""
    host = runner.FixtureHost({"on": "reference", "native": "reference", "off": "reference"})
    pins = {"host": {"version": "0", "binary_sha256": "0" * 64}, "model": {"requested": "fixture"},
            "treatment_digest": "c" * 64}
    result = runner.run_one(host, "py-duration", "S1", "on", af_bin=af_bin, pins=pins)
    assert result.drift == ["treatment_digest"]
    off = runner.run_one(host, "py-duration", "S1", "off", pins=pins)
    assert off.drift == []  # the off arm has no treatment to compare
