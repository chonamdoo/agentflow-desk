"""Unit guards of the C-skill harness (design §17 C-skill; no model calls)."""

from __future__ import annotations

import json
import random
import sys
from pathlib import Path

import pytest

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))

from harness import budget, decide, stats  # noqa: E402


# --- budget (§17 예산) ---------------------------------------------------------------

def test_a_null_usd_run_is_charged_the_run_cap():
    acc = budget.Accountant(job_cap_usd=400, run_cap_usd=8)
    assert acc.charge(None) == 8
    assert acc.charge(3.5) == 3.5
    assert acc.total == 11.5


def test_no_run_starts_at_ninety_percent_or_when_a_run_cap_no_longer_fits():
    acc = budget.Accountant(job_cap_usd=100, run_cap_usd=8)
    for _ in range(11):
        acc.charge(8)
    assert acc.total == 88 and acc.can_launch()  # 88% and 96 ≤ 100
    acc.charge(2)
    assert acc.total == 90 and not acc.can_launch()  # the 90% stop
    tight = budget.Accountant(job_cap_usd=100, run_cap_usd=20)
    tight.charge(85)
    assert not tight.can_launch()  # 85 + 20 > 100


def test_an_overrun_is_charged_in_full_and_provider_errors_retry_twice():
    acc = budget.Accountant(job_cap_usd=100, run_cap_usd=8)
    assert acc.charge(9.25) == 9.25
    assert [budget.Accountant.retry_provider_error(k) for k in range(3)] == [True, True, False]
    with pytest.raises(ValueError):
        budget.Accountant(job_cap_usd=5, run_cap_usd=8)


# --- statistics (§17 통계) ----------------------------------------------------------

def test_wilson_matches_known_values():
    lo, hi = stats.wilson(0, 10)
    assert lo == 0.0 and hi == pytest.approx(0.2775, abs=1e-4)
    lo, hi = stats.wilson(5, 10)
    assert (lo, hi) == (pytest.approx(0.2366, abs=1e-4), pytest.approx(0.7634, abs=1e-4))


def test_the_paired_interval_never_collapses_when_every_pair_agrees():
    delta, lo, hi = stats.paired_difference([(True, True)] * 20 + [(False, False)] * 10)
    assert delta == 0.0 and lo < 0 < hi and hi - lo > 0.05


def test_the_paired_interval_covers_about_ninety_five_percent():
    rng = random.Random(7)
    n, trials, covered = 80, 2000, 0
    # P(on)=0.75, P(off)=0.65 with positive correlation: true difference 0.10.
    cells = [(True, True, 0.55), (True, False, 0.20), (False, True, 0.10), (False, False, 0.15)]
    for _ in range(trials):
        pairs = []
        for _ in range(n):
            r, acc = rng.random(), 0.0
            for x, y, p in cells:
                acc += p
                if r < acc:
                    pairs.append((x, y))
                    break
            else:
                pairs.append((False, False))
        _, lo, hi = stats.paired_difference(pairs)
        covered += lo <= 0.10 <= hi
    assert 0.93 <= covered / trials <= 0.975


def test_the_cluster_bootstrap_keeps_a_task_together_and_is_deterministic():
    data = {"t1": [1.0, 1.2], "t2": [3.0, 2.8], "t3": [2.0, 2.1]}
    mean = lambda xs: sum(xs) / len(xs)  # noqa: E731
    first = stats.cluster_bootstrap(data, mean, resamples=2000)
    assert first == stats.cluster_bootstrap(data, mean, resamples=2000)
    point, lo, hi = first
    assert lo <= point <= hi and point == pytest.approx(2.0167, abs=1e-3)


# --- decisions (§17 1차 판정) -------------------------------------------------------

def test_compliance_needs_a_positive_lower_bound_and_a_five_point_estimate():
    strong = [(True, False)] * 40 + [(True, True)] * 100 + [(False, False)] * 20
    assert decide.compliance_superiority(strong)[0] == decide.PASS
    tiny = [(True, False)] * 6 + [(False, True)] * 2 + [(True, True)] * 152
    status, (delta, lo, _) = decide.compliance_superiority(tiny)
    assert delta < 0.05 and status != decide.PASS
    worse = [(False, True)] * 40 + [(True, True)] * 100 + [(False, False)] * 20
    assert decide.compliance_superiority(worse)[0] == decide.FAIL


def test_success_non_inferiority_uses_a_minus_ten_point_margin():
    equal = [(True, True)] * 120 + [(False, False)] * 30 + [(True, False)] * 5 + [(False, True)] * 5
    assert decide.success_non_inferiority(equal)[0] == decide.PASS
    small = [(True, True)] * 6 + [(False, False)] * 2 + [(True, False)] + [(False, True)]
    assert decide.success_non_inferiority(small)[0] == decide.INCONCLUSIVE
    much_worse = [(True, True)] * 50 + [(False, True)] * 60 + [(False, False)] * 50
    assert decide.success_non_inferiority(much_worse)[0] == decide.FAIL


def test_the_amended_primaries_are_on_minus_native_non_inferiority():
    """§17 Stage C 1차 가설 개정 (2026-10-29): (a′)(b′) pass when the lower
    bound of on − native clears −10pp, fail when the upper bound is below it."""
    equal = [(True, True)] * 150 + [(True, False)] * 10 + [(False, True)] * 10
    assert decide.non_inferiority(equal)[0] == decide.PASS
    few = [(True, True)] * 8 + [(False, True)] * 2
    assert decide.non_inferiority(few)[0] == decide.INCONCLUSIVE
    worse = [(True, True)] * 50 + [(False, True)] * 40
    assert decide.non_inferiority(worse)[0] == decide.FAIL


def test_the_large_task_cost_primary_is_a_task_clustered_ratio():
    """(d′): geometric mean of on/native token ratios, cluster bootstrap by
    task; upper bound ≤ 1.2 passes, lower bound > 1.2 fails."""
    cheap = {f"t{i}": [0.8, 0.9, 1.0] for i in range(6)}
    assert decide.cost_ratio(cheap)[0] == decide.PASS
    dear = {f"t{i}": [1.8, 2.0, 2.2] for i in range(6)}
    assert decide.cost_ratio(dear)[0] == decide.FAIL
    mixed = {"a": [0.6], "b": [1.9], "c": [1.1]}
    status, (point, lo, hi) = decide.cost_ratio(mixed)
    assert status == decide.INCONCLUSIVE and lo < 1.2 < hi
    assert decide.cost_ratio({})[0] == decide.INCONCLUSIVE


def test_false_complete_and_the_overall_intersection():
    assert decide.false_complete(on=1, native=2, off=0) == decide.PASS
    assert decide.false_complete(on=3, native=2, off=5) == decide.FAIL
    assert decide.overall(decide.PASS, decide.PASS, decide.PASS) == decide.PASS
    assert decide.overall(decide.PASS, decide.INCONCLUSIVE, decide.PASS) == decide.INCONCLUSIVE
    assert decide.overall(decide.FAIL, decide.INCONCLUSIVE, decide.PASS) == decide.FAIL
    assert decide.overall(decide.PASS, decide.PASS, decide.PASS, decide.PASS) == decide.PASS
    assert decide.overall() == decide.INCONCLUSIVE


# --- manifest (§17 host·모델) -------------------------------------------------------

from harness import manifest  # noqa: E402

HEX = "a" * 64


def _manifest(**over):
    data = {
        "schema": 1, "stage": "P",
        "host": {"name": "claude-code", "version": "2.1.312", "binary_sha256": HEX, "auto_update": False},
        "model": {"requested": "claude-opus-5-5", "effort": "default", "max_turns": 60,
                  "permission_mode": "acceptEdits"},
        "treatment_digest": HEX, "pricing_digest": HEX,
        "budget": {"job_cap_usd": 400, "run_cap_usd": 8, "wall_minutes": 45},
        "corpus_digest": HEX, "analysis_digest": HEX,
        "arms": ["on", "native", "off"], "strata": ["S1", "S2", "S3", "S4"],
    }
    data.update(over)
    return data


def test_a_complete_manifest_validates_and_unknown_or_missing_keys_do_not():
    manifest.validate(_manifest())
    with pytest.raises(manifest.ManifestError):
        manifest.validate({**_manifest(), "extra": 1})
    broken = _manifest()
    del broken["pricing_digest"]
    with pytest.raises(manifest.ManifestError):
        manifest.validate(broken)
    with pytest.raises(manifest.ManifestError):
        manifest.validate(_manifest(host={**_manifest()["host"], "auto_update": True}))
    with pytest.raises(manifest.ManifestError):
        manifest.validate(_manifest(arms=["on", "off"]))


def test_any_pin_drift_or_fallback_is_reported():
    m = _manifest()
    same = {"host_version": "2.1.312", "host_binary_sha256": HEX, "model_observed": "claude-opus-5-5",
            "treatment_digest": HEX, "fallback_used": False}
    assert manifest.drift(m, same) == []
    assert manifest.drift(m, {**same, "treatment_digest": None}) == ["treatment_digest"]  # unobserved = drift
    assert manifest.drift(m, {**same, "treatment_digest": None}, arm="off") == []
    assert manifest.drift(m, {**same, "model_observed": "claude-sonnet-5-5"}) == ["model_observed"]
    assert manifest.drift(m, {**same, "fallback_used": True}) == ["fallback_used"]


def test_the_analysis_digest_covers_the_decision_code():
    harness_dir = Path(__file__).resolve().parents[1] / "harness"
    digest = manifest.analysis_digest(harness_dir)
    assert len(digest) == 64 and digest == manifest.analysis_digest(harness_dir)


def test_transcript_tokens_count_each_assistant_message_once(tmp_path):
    """§17 (e): tokens come from the host transcripts, one count per message
    id (a streamed message appears on several lines); no transcript = None."""
    from harness import claude_host
    assert claude_host.transcript_tokens(tmp_path) is None
    project = tmp_path / ".claude" / "projects" / "p"
    project.mkdir(parents=True)
    usage = {"input_tokens": 1, "cache_creation_input_tokens": 2, "cache_read_input_tokens": 3, "output_tokens": 4}
    lines = [{"type": "assistant", "message": {"id": "m1", "usage": usage}},
             {"type": "assistant", "message": {"id": "m1", "usage": usage}},
             {"type": "assistant", "message": {"id": "m2", "usage": {**usage, "output_tokens": 40}}},
             {"type": "user", "message": {"content": "x"}}]
    (project / "s.jsonl").write_text("\n".join(json.dumps(l) for l in lines) + "\nnot json\n", encoding="utf-8")
    assert claude_host.transcript_tokens(tmp_path) == 10 + 46


def test_smoke_schedule_samples_each_stratum_and_keeps_only_the_named_arms(monkeypatch):
    import stage_c
    monkeypatch.setattr(stage_c, "SPLIT", "dev")
    picked = stage_c.schedule("smoke-seed", ("on",), 2)
    assert {arm for _, _, arm in picked} == {"on"}
    by_stratum = {}
    for task, stratum, _ in picked:
        by_stratum.setdefault(stratum, []).append(task)
    assert all(len(v) == 2 for v in by_stratum.values()) and len(by_stratum) == 4
    assert picked == stage_c.schedule("smoke-seed", ("on",), 2)
    assert len(stage_c.schedule("smoke-seed")) == 3 * len(stage_c.corpus.plan("dev"))
