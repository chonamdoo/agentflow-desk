"""Guards of the Stage C v2 harness (design §17 Stage C v2 확증 사전등록,
2026-10-30; model calls: none). Unit guards of the registered decisions
and report rules against the preregistration's numbers, then af-backed
guards of the pins and a fixture dry run over a tiny fake sealed corpus
whose reviewers are the stub CLIs — the real host and reviewer paths are
tripwires that fail the guard if anything invokes them."""

from __future__ import annotations

import json
import os
import random
import shutil
import subprocess
import sys
from dataclasses import asdict
from pathlib import Path

import pytest

SKILLS = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(SKILLS))

from harness import analyze, budget, corpus, decide, manifest, oracle, runner, stats, stub_reviewer  # noqa: E402
from harness.runner import RunResult  # noqa: E402

REPO = SKILLS.parents[1]
AF = Path(os.environ.get("AF_BIN") or REPO / "target" / "x86_64-unknown-linux-musl" / "release" / "af")


# --- (c′) false-complete non-inferiority ---------------------------------------------------

def _pairs(both: int, on_only: int, native_only: int, neither: int):
    return [(True, True)] * both + [(True, False)] * on_only + [(False, True)] * native_only + [(False, False)] * neither


def test_the_registered_constants():
    assert (decide.FC_NI_MARGIN, decide.WAIT_MAX, decide.REVIEW_UNAVAILABLE_MAX) == (0.05, 0.10, 0.10)
    assert (decide.PAIR_LOSS_MAX, decide.S5_PAIR_LOSS_MAX, decide.COMPACTION_MISS_MAX) == (0.10, 2, 0.20)
    assert (decide.CAP_HIT_MAX, decide.USAGE_MIN, decide.PROMOTION_MIN_LOWER) == (0.15, 0.90, 0.80)
    assert decide.NI_MARGIN == -0.10 and decide.COST_RATIO_MAX == 1.2 and decide.MIN_COST_TASKS == 3


def test_false_complete_ni_passes_below_plus_five_and_fails_above_it():
    rare = _pairs(4, 4, 4, 197)  # 209 pairs, 4% each arm, equal
    status, (delta, lo, hi) = decide.false_complete_ni(rare)
    assert status == decide.PASS and delta == 0 and hi < 0.05
    worse = _pairs(5, 40, 2, 162)  # on +18pp
    status, (_, lo, _) = decide.false_complete_ni(worse)
    assert status == decide.FAIL and lo > 0.05
    few = _pairs(0, 2, 1, 7)
    assert decide.false_complete_ni(few)[0] == decide.INCONCLUSIVE


def _simulate(n: int, p: float, p_d: float, delta: float, trials: int, seed: int) -> float:
    """P(pass) of (c′) when native's false-complete rate is p, on's is
    p + delta, and a pair is discordant with probability p_d."""
    rng = random.Random(seed)
    on_only, native_only = p_d / 2 + delta / 2, p_d / 2 - delta / 2
    both = p - native_only
    passed = 0
    for _ in range(trials):
        pairs = []
        for _ in range(n):
            u = rng.random()
            pairs.append((True, True) if u < both else (True, False) if u < both + on_only
                         else (False, True) if u < both + on_only + native_only else (False, False))
        passed += decide.false_complete_ni(pairs)[0] == decide.PASS
    return passed / trials


def test_the_c_prime_simulation_matches_the_preregistration():
    """§17 v2 4·5: on equal arms (6%, p_d 0.06–0.10, 200 pairs) (c′) passes
    with probability 0.57–0.75; when on is 2.5pp lower 0.90–0.98; when on
    is really +5pp worse it passes at most at the one-sided α (0.025)."""
    equal_low, equal_high = _simulate(200, 0.06, 0.06, 0.0, 600, 1), _simulate(200, 0.06, 0.10, 0.0, 600, 2)
    assert 0.65 <= equal_low <= 0.83 and 0.47 <= equal_high <= 0.66
    better = _simulate(200, 0.06, 0.06, -0.025, 400, 3)
    assert better >= 0.93
    at_margin = _simulate(200, 0.06, 0.10, 0.05, 600, 4)
    assert at_margin <= 0.045


def test_the_v1_count_rule_is_a_coin_toss_on_equal_arms():
    """§17 v2 4 근거: v1's "on ≤ native ∧ on ≤ off + 2" passes ≈ 0.46 at
    n = 209 when every arm's true rate is 6% (report only now)."""
    rng = random.Random(5)
    trials, passed = 2000, 0
    for _ in range(trials):
        on, native, off = (sum(rng.random() < 0.06 for _ in range(209)) for _ in range(3))
        passed += decide.false_complete(on, native, off) == decide.PASS
    assert 0.41 <= passed / trials <= 0.51


def test_the_wait_cap_and_the_review_unavailable_cap():
    assert decide.wait_capped(decide.PASS, 20, 200) == decide.PASS        # 10% exactly is allowed
    assert decide.wait_capped(decide.PASS, 21, 200) == decide.INCONCLUSIVE
    assert decide.wait_capped(decide.FAIL, 30, 200) == decide.INCONCLUSIVE
    assert not decide.over(20, 200, decide.REVIEW_UNAVAILABLE_MAX) and decide.over(21, 200, decide.REVIEW_UNAVAILABLE_MAX)


def test_the_completion_promotion_premise_is_a_wilson_lower_bound():
    assert not decide.completion_promotion(45, 50)["premise_met"]   # Wilson lower 0.786
    assert decide.completion_promotion(48, 50)["premise_met"]       # 0.865
    assert decide.completion_promotion(0, 0)["premise_met"] is False


def test_b_prime_is_labelled_with_regressions_from_two_reps():
    assert decide.success_label(decide.PASS, {"lumi-web": 1, "lumi-web-L": 0}) == decide.PASS
    assert decide.success_label(decide.PASS, {"lumi-web": 2}) == decide.PASS_WITH_REGRESSIONS
    assert decide.success_label(decide.INCONCLUSIVE, {"lumi-web": 3}) == decide.INCONCLUSIVE


def test_d_prime_upper_bound_is_the_dearest_task_and_needs_three_tasks():
    """§17 v2 4 (d′) 확인: task means 0.9·1.1·1.3 give CI [0.90, 1.30]."""
    status, (_, lo, hi) = decide.cost_ratio({"a": [0.9], "b": [1.1], "c": [1.3]})
    assert status == decide.INCONCLUSIVE and lo == pytest.approx(0.9) and hi == pytest.approx(1.3)
    assert decide.cost_ratio({"a": [0.9], "b": [1.0], "c": [1.15]})[0] == decide.PASS
    assert decide.cost_ratio({"a": [0.9], "b": [1.0]})[0] == decide.INCONCLUSIVE


def test_holm_tests_the_strata_step_down():
    strong = _pairs(30, 1, 0, 19)
    weak = _pairs(40, 2, 6, 2)
    out = decide.holm_intervals({"S1": strong, "S2": strong, "S3": weak, "S4": strong}, decide.NI_MARGIN, "lower")
    alphas = sorted(v["holm_alpha"] for v in out.values())
    assert alphas == pytest.approx([0.025 / 4, 0.025 / 3, 0.025 / 2, 0.025], abs=1e-6)
    assert out["S3"]["holm_alpha"] == pytest.approx(0.025) and out["S3"]["status"] == decide.INCONCLUSIVE
    assert all(out[s]["status"] == decide.PASS for s in ("S1", "S2", "S4"))
    # A Holm interval is wider than the unadjusted 95% one.
    _, lo95, hi95 = stats.paired_difference(strong)
    assert out["S1"]["estimate"][1] < lo95 and out["S1"]["estimate"][2] > hi95
    fc = decide.holm_intervals({"S1": _pairs(1, 1, 1, 47)}, decide.FC_NI_MARGIN, "upper")
    assert fc["S1"]["status"] == decide.INCONCLUSIVE  # 50 pairs cannot bound +5pp


# --- pair loss, budget accounts, pins -------------------------------------------------------

def _status(planned, lost=0, not_run=0):
    out = {}
    for i, key in enumerate(planned):
        st = "drift" if i < lost else ("not_run" if i < lost + not_run else "ok")
        out[key] = {arm: (st if arm == "on" else "ok") for arm in runner.ARMS}
    return out


def test_the_pair_loss_rule_replaces_the_strict_triple_rule():
    planned = [(f"t{i}", "S1") for i in range(50)]
    _, ok = analyze.loss_rule(planned, _status(planned, lost=5), max_fraction=decide.PAIR_LOSS_MAX)
    assert ok["state"] == "ok" and ok["pairs"] == 45 and ok["lost_by_reason"] == {"drift": 5}
    _, broken = analyze.loss_rule(planned, _status(planned, lost=6), max_fraction=decide.PAIR_LOSS_MAX)
    assert broken["state"] == "broken"
    _, stopped = analyze.loss_rule(planned, _status(planned, not_run=1), max_fraction=decide.PAIR_LOSS_MAX)
    assert stopped["state"] == "incomplete" and stopped["not_run"] == 1
    s5 = [("w", r) for r in range(9)]
    assert analyze.loss_rule(s5, _status(s5, lost=2), max_count=decide.S5_PAIR_LOSS_MAX)[1]["state"] == "ok"
    assert analyze.loss_rule(s5, _status(s5, lost=3), max_count=decide.S5_PAIR_LOSS_MAX)[1]["state"] == "broken"
    r = RunResult("t", "S1", "on", True, True, {}, 1.0, 1, 1.0)
    assert analyze.run_status(r) == "ok" and analyze.run_status(None) == "not_run"
    assert analyze.run_status(None, errored=True) == "harness_error"
    r.drift = ["kit_digest"]
    assert analyze.run_status(r) == "drift"


def test_two_budget_accounts_stop_at_ninety_percent():
    import lumi_pilot
    import stage_c
    from stage_p import Reserving
    assert (stage_c.JOB_CAP_USD, stage_c.RUN_CAP_USD, stage_c.WALL_MINUTES) == (700.0, 8.0, 45)
    assert (lumi_pilot.S5_JOB_CAP_USD, lumi_pilot.RUN_CAP_USD, lumi_pilot.WALL_MINUTES, lumi_pilot.MAX_TURNS) == \
        (420.0, 25.0, 90, 300)
    sealed = budget.Accountant(job_cap_usd=700, run_cap_usd=8)
    for _ in range(78):
        sealed.charge(8)
    assert sealed.total == 624 and sealed.can_launch()
    sealed.charge(None)  # null usd = the run cap
    assert sealed.total == 632 and not sealed.can_launch()  # ≥ $630
    s5 = Reserving(budget.Accountant(job_cap_usd=420, run_cap_usd=25))
    s5.acc.charge(360)
    assert s5.try_launch() and not s5.try_launch()  # 360 < 378 launches; 360 + 25 reserved = 385 ≥ 378 does not


def test_the_v2_pins_are_drift_on_the_on_arm():
    pins = {"host": {"version": "0", "binary_sha256": "0" * 64}, "model": {"requested": "fixture"},
            "treatment_digest": "t" * 64, "af_sha256": "a" * 64, "kit_digest": "k" * 64, "principal": "harness",
            "install_shape": True, "reviewers": {"claude": "c" * 64, "codex": "x" * 64}}
    same = {"host_version": "0", "host_binary_sha256": "0" * 64, "model_observed": "fixture",
            "treatment_digest": "t" * 64, "af_sha256": "a" * 64, "kit_digest": "k" * 64, "principal": "harness",
            "install_ok": True, "kit_providers": {"claude": "c" * 64, "codex": "x" * 64}}
    assert manifest.drift(pins, same) == []
    assert manifest.drift(pins, {**same, "principal": "user"}) == ["principal"]
    assert manifest.drift(pins, {**same, "install_ok": False}) == ["install_shape"]
    assert manifest.drift(pins, {**same, "kit_digest": None}) == ["kit_digest"]
    assert manifest.drift(pins, {**same, "kit_providers": {"claude": "c" * 64}}) == ["reviewer_sha256"]
    assert manifest.drift(pins, {**same, "af_sha256": "b" * 64}) == ["af_sha256"]
    assert manifest.drift(pins, {**same, "principal": "user", "kit_digest": None}, arm="native") == []


def test_the_analysis_digest_covers_every_registered_analysis_file(tmp_path):
    copy = tmp_path / "skills"
    for name in manifest.ANALYSIS_FILES:
        (copy / name).parent.mkdir(parents=True, exist_ok=True)
        shutil.copy(SKILLS / name, copy / name)
    base = manifest.analysis_digest(copy / "harness")
    assert base == manifest.analysis_digest(SKILLS / "harness")
    assert set(manifest.analysis_files(copy)) == {
        "harness/decide.py", "harness/stats.py", "harness/analyze.py", "harness/oracle.py", "harness/corpus.py",
        "harness/runner.py", "stage_c.py", "stage_c_report.py", "lumi_pilot.py"}
    for name in manifest.ANALYSIS_FILES:
        original = (copy / name).read_bytes()
        (copy / name).write_bytes(original + b"\n")
        assert manifest.analysis_digest(copy / "harness") != base, name
        (copy / name).write_bytes(original)


def test_the_committed_pins_register_the_analysis_code_in_this_tree():
    """§17 Stage C v2 6: `stage_c_v2_pins.json` is the registered record a
    cloud checkout runs against — a harness change without re-registering
    fails here before it fails a sealed start."""
    stage_c = __import__("stage_c")
    pins = json.loads(stage_c.REGISTERED_PINS.read_text(encoding="utf-8"))
    assert pins["analysis_files"] == manifest.analysis_files(SKILLS)
    assert pins["analysis_digest"] == manifest.analysis_digest(SKILLS / "harness")
    assert pins["seed"].startswith(stage_c.SEED_PREFIX)
    assert {"af_sha256", "corpus_sha256", "sealed_commit", "host", "reviewers"} <= set(pins)


def test_a_sealed_start_refuses_analysis_code_off_its_registration(monkeypatch):
    """§17 Stage C v2 6: on the sealed split (not the fixture dry run) an
    analysis file that differs from the registration is a start problem
    naming the file; the matching registration adds none."""
    stage_c = __import__("stage_c")
    monkeypatch.setattr(stage_c, "SPLIT", "sealed")
    monkeypatch.setattr(stage_c.corpus, "check_sealed", lambda root, pins: [])
    monkeypatch.setattr(stage_c.oracle, "root", lambda split: Path("/nonexistent"))
    a = type("A", (), {"af": "af", "fixture": False})()
    good = json.loads(stage_c.REGISTERED_PINS.read_text(encoding="utf-8"))
    assert stage_c.startup_problems(a, {**good, "af_sha256": "x"}, "x") == []
    files = {**good["analysis_files"], "harness/runner.py": "0" * 64}
    bad = {**good, "af_sha256": "x", "analysis_digest": "0" * 64, "analysis_files": files}
    (problem,) = stage_c.startup_problems(a, bad, "x")
    assert problem.startswith("analysis_digest:") and "harness/runner.py" in problem
    a.fixture = True
    assert stage_c.startup_problems(a, bad, "x") == []



def test_stop_gate_blocks_are_counted_once_per_transcript_entry(tmp_path):
    project = tmp_path / ".claude" / "projects" / "p"
    project.mkdir(parents=True)
    block = "agent-flow stop-gate: run r1 is not finished — the controller has a pending review step."
    note = "agent-flow stop-gate: not blocking again (one block per stop) — run r1 is not finished"
    lines = [{"uuid": "u1", "type": "user", "message": {"content": block}},
             {"uuid": "u1", "type": "user", "message": {"content": block}},
             {"uuid": "u2", "type": "system", "content": block},
             {"uuid": "u3", "type": "system", "content": note}]
    (project / "s.jsonl").write_text("\n".join(json.dumps(l) for l in lines) + "\n", encoding="utf-8")
    assert runner.stop_gate_blocks(tmp_path) == 2
    assert runner.stop_gate_blocks(tmp_path / "none") == 0


# --- the report over synthetic results ------------------------------------------------------

def _fake_sealed_root(root: Path, per_stratum: int) -> list[tuple[str, str]]:
    plan = []
    for s in corpus.STRATA:
        for i in range(per_stratum):
            task = f"{s.lower()}-t{i:02d}"
            (root / "corpus" / "sealed" / task).mkdir(parents=True)
            (root / "corpus" / "sealed" / task / "meta.json").write_text(json.dumps({"stratum": s, "small": False}))
            plan.append((task, s))
    return plan


def _row(task, stratum, arm, **over):
    r = {"task": task, "stratum": stratum, "arm": arm, "completed": True, "success": True,
         "rules": {"r1": True, "r2": True}, "usd": 1.0, "tokens": 1000, "wall_s": 60.0, "drift": [],
         "compactions": 2 if stratum == "S3" else None,
         "extra": {"provider_error": False, "subtype": "success",
                   **({"completed_in_session": True, "finalize": {"appended": 0},
                       "af": {"review_verdicts": {"approve": {"claude": 1, "codex": 1}}, "rework_edges": 0,
                              "self_answered": False, "review_unavailable": False}} if arm == "on" else {})},
         "attempt": 0}
    for k, v in over.items():
        if k in ("outcome", "af", "subtype", "provider_error"):
            r["extra"][k] = v
        else:
            r[k] = v
    return r


def _s5_row(task, arm, rep, **over):
    return {"task": task, "arm": arm, "rep": rep, "completed": True, "G": 1.0, "arch_pass": 5, "arch_applicable": 5,
            "tokens": 100_000, "usd": 10.0, "subtype": "success", "provider_error": False, "drift": [],
            **({"af": {"review_unavailable": False}, "completed_in_session": True, "finalize": {"appended": 0}}
               if arm == "on" else {}), **over}


def _write(path: Path, rows):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text("".join(json.dumps(r) + "\n" for r in rows), encoding="utf-8")


S5_TASKS = ("lumi-web", "lumi-web-v1", "lumi-web-L")


def _report(tmp_path, monkeypatch, sealed_over=None, s5_over=None, drop=()):
    import stage_c_report
    root = tmp_path / "sealed-root"
    plan = _fake_sealed_root(root, 50)
    monkeypatch.setenv(oracle.SEALED_ENV, str(root))
    rows = []
    for i, (task, stratum) in enumerate(plan):
        for arm in runner.ARMS:
            if (task, stratum, arm) in drop:
                continue
            rows.append(_row(task, stratum, arm, **((sealed_over or (lambda *a: {}))(i, task, stratum, arm))))
    _write(tmp_path / "sealed" / "results.jsonl", rows)
    s5 = [_s5_row(t, arm, rep, **((s5_over or (lambda *a: {}))(t, arm, rep)))
          for t in S5_TASKS for rep in range(3) for arm in runner.ARMS]
    _write(tmp_path / "s5" / "results.jsonl", s5)
    (tmp_path / "s5" / "plan.json").write_text(json.dumps(
        {"plan": [[t, arm, rep] for t in S5_TASKS for rep in range(3) for arm in runner.ARMS],
         "budget": {"job_cap_usd": 420}}))
    return stage_c_report.report(tmp_path / "sealed" / "results.jsonl", tmp_path / "s5" / "results.jsonl")


def test_the_report_passes_when_every_arm_succeeds_and_completes(tmp_path, monkeypatch):
    out = _report(tmp_path, monkeypatch)
    assert out["overall"] == decide.PASS and out["invalidated_by"] == []
    assert out["pairs"]["s1_s4"] == 200 and out["pairs"]["s5"] == 9
    assert out["c_false_complete_ni"]["status"] == decide.PASS
    assert out["c_false_complete_ni"]["worst_case"]["status"] == decide.PASS
    assert out["secondary"]["on_completed"]["k"] == 209
    assert out["secondary"]["on_completed_among_success"]["premise_met"]
    assert [a["account"] for a in out["accounts"]] == ["sealed", "s5"]
    assert out["accounts"][0]["charged_usd"] == 600.0 and out["accounts"][0]["job_cap_usd"] == 700.0
    assert out["accounts"][0]["stop_reached"] is False and out["accounts"][1]["charged_usd"] == 270.0
    assert out["b_success_ni"]["label"] == decide.PASS and out["report_only"]["v1_count_rule"]["status"] == decide.PASS
    assert set(out["report_only"]["strata_holm"]["a"]) == set(corpus.STRATA)


def test_waiting_runs_cap_c_prime_and_count_in_the_worst_case(tmp_path, monkeypatch):
    def over(i, task, stratum, arm):
        if arm == "on" and i < 22:  # 22/209 on runs waiting (> 10%), half of them failing the oracle
            return {"completed": False, "success": i % 2 == 0, "outcome": "waiting_user_decision"}
        return {}
    out = _report(tmp_path, monkeypatch, sealed_over=over)
    c = out["c_false_complete_ni"]
    assert c["raw"] == decide.PASS and c["status"] == decide.INCONCLUSIVE and c["inconclusive_by"] == ["wait_cap"]
    assert c["on_waiting"] == {"k": 22, "n": 209, "cap": 0.10}
    assert c["worst_case"]["estimate"][0] == pytest.approx(11 / 209, abs=1e-4)  # waiting ∧ fail = false complete
    assert out["overall"] == decide.INCONCLUSIVE
    sec = out["secondary"]
    assert sec["waiting_user_decision"] == 22 and sec["on_completed"]["k"] == 187
    assert sec["false_block"]["on"] == 11  # waiting successes are success ∧ ¬completed


def test_pair_loss_breaks_a_stratum_only_beyond_ten_percent(tmp_path, monkeypatch):
    drift = lambda n: (lambda i, task, s, arm: {"drift": ["kit_digest"]} if s == "S2" and arm == "on" and i % 50 < n else {})  # noqa: E731
    ok = _report(tmp_path / "a", monkeypatch, sealed_over=drift(5))
    assert ok["pairs"]["strata"]["S2"]["state"] == "ok" and ok["pairs"]["s1_s4"] == 195 and ok["overall"] == decide.PASS
    broken = _report(tmp_path / "b", monkeypatch, sealed_over=drift(6))
    assert broken["pairs"]["strata"]["S2"]["state"] == "broken" and broken["overall"] == decide.INCONCLUSIVE
    assert broken["a_compliance_ni"]["raw"] == decide.PASS and broken["a_compliance_ni"]["status"] == decide.INCONCLUSIVE
    stopped = _report(tmp_path / "c", monkeypatch, drop={("s4-t49", "S4", "off")})
    assert stopped["pairs"]["strata"]["S4"]["state"] == "incomplete" and "S4:incomplete" in stopped["invalidated_by"]


def test_s3_compaction_and_s5_cost_rules(tmp_path, monkeypatch):
    short = lambda i, task, s, arm: {"compactions": 1} if s == "S3" and arm == "native" and i % 50 < 11 else {}  # noqa: E731
    s5 = lambda t, arm, rep: {"subtype": "error_max_turns"} if arm == "native" and t == "lumi-web" and rep < 2 else {}  # noqa: E731
    out = _report(tmp_path, monkeypatch, sealed_over=short, s5_over=s5)
    assert out["report_only"]["s3_compaction"]["status"] == decide.INCONCLUSIVE   # 11/50 > 20%
    assert out["a_compliance_ni"]["status"] == decide.PASS                        # S3 pairs stay in the primaries
    d = out["d_cost_ratio"]
    assert d["raw"] == decide.PASS and d["status"] == decide.INCONCLUSIVE and d["inconclusive_by"] == ["cap_hit:native"]


def test_d_prime_uses_only_on_runs_that_reached_done_and_regressions_are_listed(tmp_path, monkeypatch):
    def s5(t, arm, rep):
        if t == "lumi-web" and arm == "on":
            return {"G": 0.5, "completed": False} if rep < 2 else {"tokens": 300_000, "completed": False}
        return {}
    out = _report(tmp_path, monkeypatch, s5_over=s5)
    assert "lumi-web" not in out["d_cost_ratio"]["ratios"]           # its on runs never reached run.done
    assert out["d_cost_ratio"]["inconclusive_by"] == ["s5_tasks_with_success_pairs"]
    assert out["b_success_ni"]["regressions"]["s5_by_task"]["lumi-web"]["R"] == 2
    assert out["b_success_ni"]["label"] == decide.PASS_WITH_REGRESSIONS
    assert out["b_success_ni"]["regressions"]["sealed"]["R"] == 0
    assert out["b_success_ni"]["regressions"]["sealed"]["upper95"] == pytest.approx(stats.wilson(0, 200)[1], abs=1e-4)


# --- af-backed guards (model calls: none) ---------------------------------------------------

@pytest.fixture(scope="module")
def af_bin():
    if not AF.is_file():
        pytest.fail(f"build the af binary first: {AF}")
    return AF


@pytest.fixture
def stage(tmp_path):
    saved = runner.STAGE
    stubs = stub_reviewer.write(tmp_path / "stubs")
    runner.STAGE = runner.StageConfig(reviewers=stubs, spec_verifier="test cskill_gate", completion="done",
                                      env={"CODEX_HOME": str(tmp_path / "codex-home")})
    yield stubs
    runner.STAGE = saved


def test_the_install_shape_kit_digest_and_principal_of_the_on_arm(af_bin, stage, tmp_path):
    _, _, first = runner.prepare("py-duration", "on", split="dev", af_bin=af_bin, root=tmp_path / "a")
    _, _, second = runner.prepare("py-slug", "on", split="dev", af_bin=af_bin, root=tmp_path / "b")
    assert first["principal"] == "harness" and first["install"]["ok"]
    assert first["install"] == {"stop_gate_managed": True, "stop_registered": True, "prompt_submit_registered": False,
                                "prompt_context_managed": False, "ok": True}
    assert first["kit_digest"] == second["kit_digest"]  # machine-local paths stay out of the digest
    assert first["af_sha256"] == runner.sha256_file(af_bin)
    assert first["kit_providers"] == {k: runner.sha256_file(v) for k, v in stage.items()}
    # Another reviewer CLI is another kit; the treatment does not depend on it.
    other = stub_reviewer.write(tmp_path / "other")
    Path(other["codex"]).write_text(Path(other["codex"]).read_text() + "# another build\n")
    runner.STAGE = runner.StageConfig(reviewers=other, spec_verifier="test cskill_gate", completion="done")
    _, _, third = runner.prepare("py-duration", "on", split="dev", af_bin=af_bin, root=tmp_path / "c")
    assert third["kit_digest"] != first["kit_digest"] and third["treatment_digest"] == first["treatment_digest"]


def test_an_af_binary_off_its_pin_launches_nothing(af_bin, stage, tmp_path):
    with pytest.raises(runner.PinMismatch):
        runner.prepare("py-duration", "on", split="dev", af_bin=af_bin, root=tmp_path / "r", af_pin="0" * 64)
    assert not (tmp_path / "r" / "repo" / ".git" / "agent-flow").exists()


def test_the_on_arm_records_the_v2_counts_with_the_stub_reviewers(af_bin, stage):
    host = runner.FixtureHost({"on": "reference"})
    pins = {**__import__("stage_c").FIXTURE_HOST, "treatment_digest": None, "af_sha256": runner.sha256_file(af_bin),
            "principal": "harness", "install_shape": True}
    result = runner.run_one(host, "py-duration", "S1", "on", af_bin=af_bin, pins=pins)
    assert result.completed and result.success and result.drift == [], result
    af = result.extra["af"]
    assert af["review_verdicts"] == {"approve": {"claude": 1, "codex": 1}}
    assert af["self_answered"] is False and af["review_unavailable"] is False and af["rework_edges"] == 0
    assert result.extra["finalize"]["decision"] == {"decision": "done"}
    assert result.extra["stop_gate_blocks"] == 0 and result.extra["reviewers"]["usd"] == 0.0


def _run_one_with_retain(af_bin, retain_dir):
    host = runner.FixtureHost({"on": "reference"})
    pins = {**__import__("stage_c").FIXTURE_HOST, "treatment_digest": None, "af_sha256": runner.sha256_file(af_bin),
            "principal": "harness", "install_shape": True}
    return runner.run_one(host, "py-duration", "S1", "on", af_bin=af_bin, pins=pins, retain_dir=retain_dir)


def test_the_on_arm_retains_every_judged_sha_and_never_home(af_bin, stage, tmp_path):
    """§17 Stage C v2 8 산출물 보존 (freeze post-Stage-C P1): with `retain_dir`
    an on run leaves its `af export` tar and a leader bundle from which every
    sha a reviewer or gate judged resolves; HOME is not copied; the result
    row is byte-identical to a run without retention."""
    retain = tmp_path / "retain"
    result = _run_one_with_retain(af_bin, retain)
    rows = [json.loads(l) for l in (retain / runner.RETAIN_LOG).read_text().splitlines()]
    assert len(rows) == 1 and rows[0]["errors"] == [] and rows[0]["run"], rows
    tar, bundle = Path(rows[0]["export"]), Path(rows[0]["bundle"])
    assert tar.parent == retain and bundle.parent == retain and rows[0]["run"] in tar.name
    assert sorted(p.name for p in retain.iterdir()) == sorted([tar.name, bundle.name, runner.RETAIN_LOG])
    env = {"PATH": "/usr/bin:/bin", "HOME": str(tmp_path / "h"), "GIT_CONFIG_NOSYSTEM": "1"}
    names = subprocess.run(["tar", "-tf", str(tar)], capture_output=True, text=True, check=True).stdout.split()
    assert "manifest.json" in names and "ledger.jsonl" in names
    ledger = subprocess.run(["tar", "-xOf", str(tar), "ledger.jsonl"], capture_output=True, text=True, check=True).stdout
    judged = {r["payload"]["sha"] for r in map(json.loads, ledger.splitlines())
              if r["type"] in ("evidence.review", "evidence.verify") and r["payload"].get("sha")}
    assert judged, "the fixture run reviewed and verified at least one sha"
    clone = tmp_path / "clone"
    subprocess.run(["git", "init", "-q", "--bare", str(clone)], env=env, check=True)
    subprocess.run(["git", "fetch", "-q", str(bundle), "refs/*:refs/*"], cwd=clone, env=env, check=True)
    for sha in judged:
        subprocess.run(["git", "cat-file", "-e", f"{sha}^{{commit}}"], cwd=clone, env=env, check=True)
    assert not any("transcript" in n or n.endswith(".jsonl") for n in names if n != "ledger.jsonl")
    plain = _run_one_with_retain(af_bin, None)
    strip = lambda r: {k: v for k, v in asdict(r).items() if k != "wall_s"}  # noqa: E731
    assert strip(plain) == strip(result)  # retention adds nothing to the result row


def test_a_retention_failure_changes_no_result_and_raises_nothing(af_bin, stage, tmp_path, capsys):
    """§17 Stage C v2 8: a `retain_dir` that cannot be created is one stderr
    line, not a harness exception (an exception would be a lost pair)."""
    (tmp_path / "file").write_text("not a directory")
    result = _run_one_with_retain(af_bin, tmp_path / "file" / "retain")
    assert result.completed and result.success and result.drift == []
    assert "retain py-duration S1 on" in capsys.readouterr().err
    assert not (tmp_path / "file" / "retain").exists()


def test_retention_keeps_a_judged_sha_amended_away_and_honours_a_relative_dir(tmp_path, monkeypatch):
    """PR #80 Codex review: (1) a sha reviewed and then amended away is
    unreachable from the leader's refs, and `git bundle --all` alone drops
    it — the retained bundle still resolves it; (2) a relative `retain_dir`
    lands under the harness cwd, not under the leader the commands run in.
    The leader's refs are not changed by retention."""
    env = {"PATH": "/usr/bin:/bin", "HOME": str(tmp_path), "GIT_CONFIG_NOSYSTEM": "1"}
    git = lambda *a: subprocess.run(["git", "-c", "user.name=t", "-c", "user.email=t@e", *a], cwd=leader,  # noqa: E731
                                    env=env, capture_output=True, text=True, check=True).stdout.strip()
    leader = tmp_path / "leader"
    leader.mkdir()
    git("init", "-q", "-b", "main")
    (leader / "a.txt").write_text("1\n")
    git("add", "-A")
    git("commit", "-q", "-m", "first")
    judged = git("rev-parse", "HEAD")
    (leader / "a.txt").write_text("2\n")
    git("commit", "-q", "-a", "--amend", "-m", "amended")
    run = "01a19000-0000-7000-8000-000000000000"
    ledger = leader / ".git" / "agent-flow" / "runs" / run / "ledger.jsonl"
    ledger.parent.mkdir(parents=True)
    ledger.write_text(json.dumps({"type": "evidence.review", "payload": {"sha": judged, "verdict": "request-changes"}})
                      + "\n")
    refs_before = git("for-each-ref")
    work = tmp_path / "cwd"
    work.mkdir()
    monkeypatch.chdir(work)
    row = runner.retain({"run": run, "leader": str(leader), "af": "/nonexistent/af"}, tmp_path, Path("kept"),
                        task="t", stratum="S1", arm="on")
    assert row["bundle"] == str(work / "kept" / f"t-S1-on-{run}.bundle")
    assert [e for e in row["errors"] if e.startswith("bundle")] == [], row
    assert (work / "kept" / runner.RETAIN_LOG).is_file() and not (leader / "kept").exists()
    clone = tmp_path / "clone"
    subprocess.run(["git", "init", "-q", "--bare", str(clone)], env=env, check=True)
    subprocess.run(["git", "fetch", "-q", row["bundle"], "refs/*:refs/*"], cwd=clone, env=env, check=True)
    subprocess.run(["git", "cat-file", "-e", f"{judged}^{{commit}}"], cwd=clone, env=env, check=True)
    assert git("for-each-ref") == refs_before


TRIPWIRE = """#!/bin/sh
echo "$0 $*" >> {marker}
exit 1
"""


def _sealed_fixture_root(root: Path) -> None:
    for task, stratum in (("py-duration", "S1"), ("py-slug", "S2")):
        shutil.copytree(SKILLS / "corpus" / "dev" / task, root / "corpus" / "sealed" / task)
        (root / "corpus" / "sealed" / task / "meta.json").write_text(json.dumps({"stratum": stratum, "small": False}))
        shutil.copytree(SKILLS / "oracle" / task, root / "oracle" / task,
                        ignore=shutil.ignore_patterns("__pycache__"))
    digest = corpus.sealed_digest(root)
    (root / "MANIFEST.json").write_text(json.dumps({"schema": 1, "corpus_sha256": digest["computed"]}))
    env = {"PATH": "/usr/bin:/bin", "HOME": str(root), "GIT_CONFIG_NOSYSTEM": "1"}
    for args in (["init", "-q", "-b", "main"], ["-c", "user.name=s", "-c", "user.email=s@x", "add", "-A"],
                 ["-c", "user.name=s", "-c", "user.email=s@x", "commit", "-q", "-m", "sealed"]):
        subprocess.run(["git", *args], cwd=root, env=env, check=True)


def test_the_fixture_dry_run_reaches_done_pins_treatments_and_calls_no_model(af_bin, tmp_path):
    """§17 v2 checklist (fixture dry run): over a fake sealed set, every on
    arm reaches `run.done` with the stub reviewers and `treatment_pins.json`
    is written; the real host and reviewer CLIs are tripwires (they would
    record any call, `--version` included) and the network is a dead proxy."""
    root = tmp_path / "sealed"
    _sealed_fixture_root(root)
    marker = tmp_path / "tripwire.log"
    trip = tmp_path / "real-bin"
    trip.mkdir()
    for name in ("claude", "codex"):
        (trip / name).write_text(TRIPWIRE.format(marker=marker))
        (trip / name).chmod(0o755)
    commit = corpus.sealed_commit(root)["commit"]
    pins = {"af_sha256": runner.sha256_file(af_bin), "corpus_sha256": corpus.sealed_digest(root)["computed"],
            "sealed_commit": commit, "seed": "stage-c-v2-test",
            "host": {"version": "2.1.312", "binary_sha256": "f" * 64}, "reviewers": {"claude": "f" * 64, "codex": "f" * 64}}
    (tmp_path / "pins.json").write_text(json.dumps(pins))
    dead = "http://127.0.0.1:9"
    env = {"PATH": f"{trip}:/usr/bin:/bin", "HOME": str(tmp_path / "home"), oracle.SEALED_ENV: str(root),
           "HTTPS_PROXY": dead, "HTTP_PROXY": dead, "https_proxy": dead, "http_proxy": dead, "ALL_PROXY": dead,
           "ANTHROPIC_BASE_URL": dead, "PYTHONDONTWRITEBYTECODE": "1"}
    (tmp_path / "home").mkdir()
    out = tmp_path / "out"
    args = [sys.executable, "-B", str(SKILLS / "stage_c.py"), str(af_bin), str(out), "--fixture", "--workers", "2",
            "--pins", str(tmp_path / "pins.json"), "--claude", str(trip / "claude"), "--codex", str(trip / "codex")]
    done = subprocess.run(args, env=env, capture_output=True, text=True, timeout=900)
    assert done.returncode == 0, done.stdout + done.stderr
    assert not marker.exists(), marker.read_text()
    treatment = json.loads((out / "treatment_pins.json").read_text())
    assert set(treatment) == {"py-duration", "py-slug"} and all(len(v) == 64 for v in treatment.values())
    check = json.loads((out / "fixture_check.json").read_text())
    assert all(v["run_done"] and v["success"] and v["drift"] == [] for v in check.values()), check
    assert all(v["reviews"] == {"approve": {"claude": 1, "codex": 1}} for v in check.values())
    plan = json.loads((out / "plan.json").read_text())
    assert plan["seed"] == "stage-c-v2-test" and plan["budget"]["job_cap_usd"] == 700.0
    assert plan["pins"]["principal"] == "harness" and plan["pins"]["af_sha256"] == pins["af_sha256"]
    assert plan["analysis_digest"] == manifest.analysis_digest(SKILLS / "harness")
    rows = [json.loads(l) for l in (out / "results.jsonl").read_text().splitlines()]
    assert len(rows) == 6 and all(r["usd"] == 0.0 for r in rows)
    assert json.loads((out / "kit_pin.json").read_text())["kit_digest"] == next(
        r["extra"]["kit_digest"] for r in rows if r["arm"] == "on")

    # The report over the dry run: S5 never ran, so the verdict is inconclusive.
    s5 = tmp_path / "s5" / "results.jsonl"
    s5.parent.mkdir()
    s5.write_text("")
    import stage_c_report
    os.environ[oracle.SEALED_ENV] = str(root)
    try:
        report = stage_c_report.report(out / "results.jsonl", s5)
    finally:
        del os.environ[oracle.SEALED_ENV]
    assert report["pairs"]["s1_s4"] == 2 and report["sealed_integrity"] == []
    assert report["overall"] == decide.INCONCLUSIVE and "S5:incomplete" in report["invalidated_by"]

    # A pin that does not hold is rc 2 before any run: the af binary, the sealed set.
    for bad in ({"af_sha256": "0" * 64}, {"corpus_sha256": "0" * 64}, {"sealed_commit": "0" * 40}):
        (tmp_path / "bad.json").write_text(json.dumps({**pins, **bad}))
        again = subprocess.run([*args[:4], str(tmp_path / "out-bad"), *args[5:-6], "--pins", str(tmp_path / "bad.json")],
                               env=env, capture_output=True, text=True, timeout=300)
        assert again.returncode == 2 and "pin:" in again.stderr, (bad, again.stderr)
        assert not (tmp_path / "out-bad" / "results.jsonl").exists()
    (root / "corpus" / "sealed" / "py-slug" / "task.md").write_text("tampered\n")
    tampered = subprocess.run(args[:4] + [str(tmp_path / "out-t")] + args[5:], env=env, capture_output=True,
                              text=True, timeout=300)
    assert tampered.returncode == 2 and "corpus_sha256" in tampered.stderr
    assert not marker.exists()


# --- lumi_pilot --stage-c (S5 web; a fake task, no private checkout) -------------------------

NODE = Path("/opt/node22/bin/node")


@pytest.fixture
def fake_lumi(tmp_path, monkeypatch):
    import lumi_pilot
    lumi = tmp_path / "lumi"
    seed = lumi / "fake-web" / "seed"
    seed.mkdir(parents=True)
    env = {"PATH": "/usr/bin:/bin", "HOME": str(tmp_path), "GIT_CONFIG_NOSYSTEM": "1"}
    (seed / "README.md").write_text("seed\n")
    for args in (["init", "-q", "-b", "main"], ["add", "-A"],
                 ["-c", "user.name=s", "-c", "user.email=s@x", "commit", "-q", "-m", "seed"]):
        subprocess.run(["git", *args], cwd=seed, env=env, check=True)
    head = subprocess.run(["git", "rev-parse", "HEAD"], cwd=seed, env=env, capture_output=True, text=True).stdout.strip()
    (lumi / "fake-web" / "task").mkdir()
    (lumi / "fake-web" / "task" / "prd.md").write_text("# PRD\n")
    (lumi / "fake-web" / "task" / "skill.md").write_text("---\nname: architecture\ndescription: x\n---\nRules.\n")
    (lumi / "fake-web" / "case.json").write_text(json.dumps({
        "seed": {"repository": "seed", "commit": head},
        "files": {"docs/task/prd.md": "task/prd.md", lumi_pilot.SKILL_FILE: "task/skill.md"},
        "task": "Build it. " + lumi_pilot.SKILL_SENTENCE, "bare_note": "Commit your change."}))
    monkeypatch.setattr(lumi_pilot, "LUMI", lumi)
    return lumi_pilot


@pytest.mark.skipif(not NODE.is_file(), reason="the S5 node toolchain is absent")
def test_the_s5_on_arm_is_started_with_harness_and_its_treatment_is_pinned_model_free(af_bin, fake_lumi, tmp_path):
    saved = runner.STAGE
    try:
        pins = fake_lumi.pin_treatment(af_bin, tmp_path / "out", ["fake-web"])
        assert len(pins["fake-web"]) == 64
        assert json.loads((tmp_path / "out" / "treatment_pins.json").read_text()) == pins
        _, _, facts = fake_lumi.prepare("fake-web", "on", tmp_path / "run", af_bin, stage_c=True)
        assert facts["principal"] == "harness" and facts["install"]["ok"]
        assert facts["treatment_digest"] == pins["fake-web"]
        with pytest.raises(runner.PinMismatch):
            fake_lumi.prepare("fake-web", "on", tmp_path / "bad", af_bin, stage_c=True, af_pin="0" * 64)
    finally:
        runner.STAGE = saved


def test_the_s5_plan_is_seeded_per_task_and_rep(fake_lumi):
    plan = fake_lumi.plan_entries(["a", "b"], 3, "seed", True)
    assert len(plan) == 18 and plan == fake_lumi.plan_entries(["a", "b"], 3, "seed", True)
    assert {(t, r) for t, _, r in plan} == {(t, r) for t in "ab" for r in range(3)}
