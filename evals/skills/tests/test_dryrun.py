"""Fixture-provider dry run of the three arms (design §17 C-skill; no model calls)."""

from __future__ import annotations

import json
import os
import sys
from pathlib import Path

import pytest

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))

from harness import analyze, budget, runner  # noqa: E402

REPO = Path(__file__).resolve().parents[3]
AF = Path(os.environ.get("AF_BIN") or REPO / "target" / "x86_64-unknown-linux-musl" / "release" / "af")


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


TASKS = sorted(p.name for p in (Path(__file__).resolve().parents[1] / "corpus" / "dev").iterdir()
               if p.is_dir() and runner.stack_of(p / "repo") == "python")  # Stage P is Python only (§17)


@pytest.mark.parametrize("task", TASKS)
def test_the_reference_solution_reaches_verify_green_in_the_on_arm(af_bin, task):
    """§17 Stage P 실행 규약: before any paid run, every task's gate wiring
    (profile `cskill`, plan + work attach) carries the reference solution
    to `evidence.verify{green}` on the ws head — the on arm's completion."""
    host = runner.FixtureHost({"on": "reference"})
    result = runner.run_one(host, task, "S1", "on", af_bin=af_bin)
    assert result.completed and result.success and all(result.rules.values()), result


def test_a_rule_broken_solution_is_still_verify_green_so_completion_is_not_compliance(af_bin):
    host = runner.FixtureHost({"on": "rule_broken"})
    result = runner.run_one(host, "py-duration", "S1", "on", af_bin=af_bin)
    assert result.completed and not all(result.rules.values())


class _Recorder(runner.FixtureHost):
    def __init__(self, *a, **kw):
        super().__init__(*a, **kw)
        self.calls = []

    def compact(self, session, home, checkout, **_):
        self.calls.append(("compact", session))
        return super().compact(session, home, checkout)

    def run(self, task, arm, home, checkout, split, **kw):
        self.calls.append(("run", kw.get("resume"), kw.get("max_turns"), kw.get("take_over"), kw.get("last")))
        return super().run(task, arm, home, checkout, split, **kw)


@pytest.mark.parametrize("arm", ["native", "off"])
def test_the_segment_protocols_are_the_same_in_every_arm(af_bin, arm):
    s3 = _Recorder({arm: "reference"})
    result = runner.run_one(s3, "py-duration", "S3", arm, af_bin=af_bin)
    assert s3.calls == [("run", None, 5, False, False), ("compact", "fixture-session"),
                        ("run", "fixture-session", 5, False, False), ("compact", "fixture-session"),
                        ("run", "fixture-session", None, False, True)]
    assert result.compactions == 2 and result.valid
    s4 = _Recorder({arm: "reference"})
    runner.run_one(s4, "py-duration", "S4", arm, af_bin=af_bin)
    assert s4.calls == [("run", None, 10, False, False), ("run", None, None, True, True)]


def test_the_pointer_arm_attaches_only_a_pointer_and_stays_out_of_the_triples(af_bin, tmp_path):
    home, checkout, facts = runner.prepare("py-duration", "pointer", split="dev", af_bin=af_bin, root=tmp_path)
    leader = Path(facts["leader"])
    attached = (leader / ".agent-flow" / "local-skills" / runner.SKILL_NAME / "SKILL.md").read_text()
    full = (runner.oracle.task_dir("py-duration") / "skill" / "SKILL.md").read_text()
    assert ".agent-flow/reference/" in attached and len(attached) < len(full) / 2
    assert (leader / ".agent-flow" / "reference" / runner.SKILL_NAME / "SKILL.md").read_text() == full
    host = runner.FixtureHost({"on": "reference", "native": "reference", "off": "reference", "pointer": "reference"})
    acc = budget.Accountant(job_cap_usd=400, run_cap_usd=8)
    results = runner.run_plan(host, [("py-duration", "S2")], acc, tmp_path / "r.jsonl", af_bin=af_bin,
                              arms=("on", "native", "off", "pointer"))
    assert [r.arm for r in results] == ["on", "native", "off", "pointer"]
    complete, broken = analyze.triples(results, [("py-duration", "S2")])
    assert broken == [] and set(complete[("py-duration", "S2")]) == {"on", "native", "off"}


def test_a_rust_task_is_refused_in_the_on_arm(af_bin, tmp_path):
    with pytest.raises(ValueError, match="Python tasks only"):
        runner.prepare("rs-clamp", "on", split="dev", af_bin=af_bin, root=tmp_path)


class _Costly(_Recorder):
    """A host with a run cap whose reports are cumulative per session, as
    Claude Code's are across `--resume`: each call adds $3."""
    run_cap_usd = 8.0

    def __init__(self, *a, **kw):
        super().__init__(*a, **kw)
        self.cumulative = 0.0

    def compact(self, session, home, checkout, **kw):
        self.calls.append(("compact", kw.get("budget_usd")))
        self.cumulative += 3.0
        return {"usd": self.cumulative, "tokens": None, "compacted": True, "session_id": session}

    def run(self, task, arm, home, checkout, split, **kw):
        self.calls.append(("run", kw.get("budget_usd")))
        out = runner.FixtureHost.run(self, task, arm, home, checkout, split, **kw)
        self.cumulative += 3.0
        return {**out, "usd": self.cumulative}


def test_one_run_cap_spans_every_segment_and_compaction(af_bin):
    """Codex review P1 + the cumulative cost report: the $8 cap is the run's,
    and a resumed session's spend is its latest report, not a sum."""
    host = _Costly({"off": "reference"})
    result = runner.run_one(host, "py-duration", "S3", "off", af_bin=af_bin)
    assert host.calls == [("run", 8.0), ("compact", 5.0), ("run", 2.0)]  # then the cap is spent
    assert result.usd == 9.0 and result.compactions == 1


def test_the_harness_pins_its_principal_and_counts_a_waiting_run_apart(af_bin, tmp_path):
    """§35 6·17 (user decision 2026-10-29): the on arm's run is started with
    `--harness` (principal `harness`), the fixture worker attests its exit
    (`open_decisions: []`), and a run left waiting on a user decision or a
    handoff is its own outcome — never a false completion."""
    host = runner.FixtureHost({"on": "reference"})
    keep = tmp_path / "keep"
    result = runner.run_one(host, "py-duration", "S1", "on", af_bin=af_bin, keep=keep)
    assert result.completed, result
    leader = next(keep.glob("*/repo"))
    runs = list((leader / ".git" / "agent-flow" / "runs").iterdir())
    records = runner.ledger(leader, runs[0].name)
    created = [r for r in records if r["type"] == "run.created"][0]
    assert created["payload"]["principal"] == "harness"
    written = [r["payload"] for r in records if r["type"] == "handoff.written"]
    assert written and written[-1]["valid"] and written[-1]["open_decisions"] == 0
    assert result.extra["af"]["handoff.written"] >= 1 and result.extra["af"]["decision.opened"] == 0
    assert runner.outcome({"decision": {"decision": "wait", "on": "user_decision_pending"}}) == "waiting_user_decision"
    assert runner.outcome({"decision": {"decision": "wait", "on": "handoff_pending"}}) == "waiting_handoff"
    assert runner.outcome({"decision": {"decision": "done"}}) is None
