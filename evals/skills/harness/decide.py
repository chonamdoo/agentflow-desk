"""The preregistered decisions (design §17 C-skill 1차 판정).

Every function returns `pass`, `fail` or `inconclusive`; `inconclusive`
is a proper state, never coerced to pass or fail.
"""

from __future__ import annotations

from typing import Sequence

import math

from statistics import NormalDist

from .stats import cluster_bootstrap, paired_difference, wilson

PASS, FAIL, INCONCLUSIVE = "pass", "fail", "inconclusive"

COMPLIANCE_MIN_POINT = 0.05   # report only since the 2026-10-29 amendment: on − native superiority
NI_MARGIN = -0.10             # (a′) compliance and (b′) success: on − native non-inferiority margin
SUCCESS_MARGIN = NI_MARGIN    # kept for the report-only on − off comparison
FALSE_COMPLETE_SLACK = 2      # v1 (c) count rule, report only since Stage C v2: on ≤ native ∧ on ≤ off + 2
COST_RATIO_MAX = 1.2          # (d′) large tasks: on/native tokens per success
MIN_COST_TASKS = 3            # (d′) fewer S5 tasks with a success pair → inconclusive

# Stage C v2 confirmatory preregistration (design §17, 2026-10-30).
FC_NI_MARGIN = 0.05           # (c′) false complete on − native: pass when the upper bound < +5pp
WAIT_MAX = 0.10               # on runs left waiting (both kinds) above this → (c′) inconclusive
REVIEW_UNAVAILABLE_MAX = 0.10 # on `review_unavailable` above this → (c′) and the completion report inconclusive
PAIR_LOSS_MAX = 0.10          # an S1–S4 stratum losing more than this fraction of its pairs is broken
S5_PAIR_LOSS_MAX = 2          # S5 web: more than 2 of its 9 pairs lost is broken
COMPACTION_MISS_MAX = 0.20    # S3: an arm with more runs than this short of 2 compactions → S3 report inconclusive
CAP_HIT_MAX = 0.15            # (d′): an arm hitting its run cap more often → inconclusive
USAGE_MIN = 0.90              # (d′): usage observed on fewer runs → inconclusive
PROMOTION_MIN_LOWER = 0.80    # completion among successes: Wilson lower bound for a default promotion
REGRESSION_REPS = 2           # (b′): an S5 task regressing in ≥ 2 reps → `pass_with_regressions`
PASS_WITH_REGRESSIONS = "pass_with_regressions"


def non_inferiority(pairs_on_native: Sequence[tuple[bool, bool]],
                    margin: float = NI_MARGIN) -> tuple[str, tuple[float, float, float]]:
    """(a′)·(b′) of the 2026-10-29 amendment: the paired on − native
    difference is not worse than `margin`."""
    est = paired_difference(pairs_on_native)
    _, lower, upper = est
    if lower > margin:
        return PASS, est
    if upper < margin:
        return FAIL, est
    return INCONCLUSIVE, est


def cost_ratio(ratios_by_task: dict[str, list[float]],
               min_tasks: int = MIN_COST_TASKS) -> tuple[str, tuple[float, float, float]]:
    """(d′): the geometric mean of per-run on/native token ratios, with a
    task-cluster bootstrap 95% CI; pass when the upper bound ≤ 1.2. Fewer
    than `min_tasks` tasks with a success pair is `inconclusive` (§17 v2 9);
    the estimate is still reported."""
    logs = {t: [math.log(r) for r in rs if r > 0] for t, rs in ratios_by_task.items()}
    logs = {t: v for t, v in logs.items() if v}
    if not logs:
        return INCONCLUSIVE, (math.nan, math.nan, math.nan)
    point, lo, hi = cluster_bootstrap(logs, lambda values: sum(values) / len(values))
    est = (math.exp(point), math.exp(lo), math.exp(hi))
    if len(logs) < min_tasks:
        return INCONCLUSIVE, est
    if est[2] <= COST_RATIO_MAX:
        return PASS, est
    if est[1] > COST_RATIO_MAX:
        return FAIL, est
    return INCONCLUSIVE, est


def compliance_superiority(pairs_on_native: Sequence[tuple[bool, bool]]) -> tuple[str, tuple[float, float, float]]:
    est = paired_difference(pairs_on_native)
    delta, lower, upper = est
    if lower > 0 and delta >= COMPLIANCE_MIN_POINT:
        return PASS, est
    if upper < 0:
        return FAIL, est
    return INCONCLUSIVE, est


def success_non_inferiority(pairs_on_off: Sequence[tuple[bool, bool]]) -> tuple[str, tuple[float, float, float]]:
    est = paired_difference(pairs_on_off)
    _, lower, upper = est
    if lower > SUCCESS_MARGIN:
        return PASS, est
    if upper < SUCCESS_MARGIN:
        return FAIL, est
    return INCONCLUSIVE, est


def false_complete(on: int, native: int, off: int) -> str:
    """The v1 count rule (report only since Stage C v2, §17): counts of 'the
    arm signalled done but the external oracle failed'."""
    if min(on, native, off) < 0:
        raise ValueError("negative count")
    return PASS if on <= native and on <= off + FALSE_COMPLETE_SLACK else FAIL


def overall(*parts: str) -> str:
    """Every registered primary must pass (an intersection-union test: no
    multiplicity correction needed); one fail fails the whole."""
    if parts and all(p == PASS for p in parts):
        return PASS
    if FAIL in parts:
        return FAIL
    return INCONCLUSIVE


# --- Stage C v2 (design §17 Stage C v2 확증 사전등록) -----------------------------------

def false_complete_ni(pairs_on_native: Sequence[tuple[bool, bool]],
                      margin: float = FC_NI_MARGIN) -> tuple[str, tuple[float, float, float]]:
    """(c′): per-task paired (on false complete, native false complete);
    Newcombe 95% CI of on − native — upper < +5pp `pass`, lower > +5pp
    `fail`, otherwise `inconclusive` (a lower false-complete rate is better)."""
    est = paired_difference(pairs_on_native)
    _, lower, upper = est
    if upper < margin:
        return PASS, est
    if lower > margin:
        return FAIL, est
    return INCONCLUSIVE, est


def wait_capped(status: str, waiting: int, on_runs: int, cap: float = WAIT_MAX) -> str:
    """(c′) under the wait cap: more than 10% of on runs waiting (user
    decision + handoff) cannot tell fewer false completions from deferred
    ones — `inconclusive` whatever the interval said."""
    if on_runs <= 0 or waiting / on_runs > cap:
        return INCONCLUSIVE
    return status


def over(count: int, n: int, cap: float) -> bool:
    """`count / n > cap` (an empty denominator is over: nothing was observed)."""
    return n <= 0 or count / n > cap


def completion_promotion(completed_and_success: int, success: int,
                         minimum: float = PROMOTION_MIN_LOWER) -> dict:
    """The default-promotion premise (§17 v2 4): the Wilson 95% lower bound
    of completion among on successes must be ≥ 0.80. Report only — never in
    the overall verdict."""
    if success <= 0:
        return {"k": completed_and_success, "n": success, "wilson": None, "premise_met": False}
    lo, hi = wilson(completed_and_success, success)
    return {"k": completed_and_success, "n": success, "wilson": [round(lo, 4), round(hi, 4)],
            "premise_met": lo >= minimum}


def success_label(status: str, regressions_by_s5_task: dict[str, int]) -> str:
    """(b′) display: a `pass` with an S5 task regressing in ≥ 2 reps reads
    `pass_with_regressions` (the overall verdict uses the plain status)."""
    if status == PASS and any(n >= REGRESSION_REPS for n in regressions_by_s5_task.values()):
        return PASS_WITH_REGRESSIONS
    return status


def _bound_z(pairs, which: str, margin: float) -> float:
    """The z at which the Newcombe bound `which` meets `margin` (bisection;
    the interval widens monotonically with z)."""
    def bound(z: float) -> float:
        _, lo, hi = paired_difference(pairs, z)
        return lo if which == "lower" else hi
    inside = (lambda z: bound(z) > margin) if which == "lower" else (lambda z: bound(z) < margin)
    if not inside(1e-9):
        return 0.0
    lo_z, hi_z = 1e-9, 12.0
    if inside(hi_z):
        return hi_z
    for _ in range(80):
        mid = (lo_z + hi_z) / 2
        lo_z, hi_z = (mid, hi_z) if inside(mid) else (lo_z, mid)
    return lo_z


def holm_intervals(pairs_by_stratum: dict[str, Sequence[tuple[bool, bool]]], margin: float, which: str,
                   alpha_one_sided: float = 0.025) -> dict[str, dict]:
    """Report-only per-stratum non-inferiority with Holm step-down over the
    strata (§17 v2 4 보고 전용). `which` = the bound that must clear the
    margin: `lower` (> margin; (a′)(b′)) or `upper` (< margin; (c′)). Each
    stratum's one-sided p is 1 − Φ(z*) where its bound meets the margin;
    sorted by p, rank i is tested at α/(m − i) and its interval is reported
    at that level; after the first non-rejection none is rejected."""
    nd = NormalDist()
    rows = {s: list(p) for s, p in pairs_by_stratum.items() if p}
    pvals = {s: 1 - nd.cdf(_bound_z(p, which, margin)) for s, p in rows.items()}
    m, out, stopped = len(rows), {}, False
    for i, s in enumerate(sorted(rows, key=lambda k: (pvals[k], k))):
        level = alpha_one_sided / (m - i)
        z = nd.inv_cdf(1 - level)
        est = paired_difference(rows[s], z)
        rejected = not stopped and pvals[s] < level
        stopped = stopped or not rejected
        out[s] = {"n": len(rows[s]), "estimate": [round(x, 4) for x in est], "p_one_sided": round(pvals[s], 6),
                  "holm_alpha": round(level, 6), "status": PASS if rejected else INCONCLUSIVE}
    return out
