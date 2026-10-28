"""Unit guards of the C-skill harness (design §17 C-skill; no model calls)."""

from __future__ import annotations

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


def test_false_complete_and_the_overall_intersection():
    assert decide.false_complete(on=1, native=2, off=0) == decide.PASS
    assert decide.false_complete(on=3, native=2, off=5) == decide.FAIL
    assert decide.overall(decide.PASS, decide.PASS, decide.PASS) == decide.PASS
    assert decide.overall(decide.PASS, decide.INCONCLUSIVE, decide.PASS) == decide.INCONCLUSIVE
    assert decide.overall(decide.FAIL, decide.INCONCLUSIVE, decide.PASS) == decide.FAIL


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
