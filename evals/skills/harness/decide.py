"""The preregistered decisions (design §17 C-skill 1차 판정).

Every function returns `pass`, `fail` or `inconclusive`; `inconclusive`
is a proper state, never coerced to pass or fail.
"""

from __future__ import annotations

from typing import Sequence

import math

from .stats import cluster_bootstrap, paired_difference

PASS, FAIL, INCONCLUSIVE = "pass", "fail", "inconclusive"

COMPLIANCE_MIN_POINT = 0.05   # report only since the 2026-10-29 amendment: on − native superiority
NI_MARGIN = -0.10             # (a′) compliance and (b′) success: on − native non-inferiority margin
SUCCESS_MARGIN = NI_MARGIN    # kept for the report-only on − off comparison
FALSE_COMPLETE_SLACK = 2      # (c) on ≤ native and on ≤ off + 2
COST_RATIO_MAX = 1.2          # (d′) large tasks: on/native tokens per success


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


def cost_ratio(ratios_by_task: dict[str, list[float]]) -> tuple[str, tuple[float, float, float]]:
    """(d′): the geometric mean of per-run on/native token ratios, with a
    task-cluster bootstrap 95% CI; pass when the upper bound ≤ 1.2."""
    logs = {t: [math.log(r) for r in rs if r > 0] for t, rs in ratios_by_task.items()}
    logs = {t: v for t, v in logs.items() if v}
    if not logs:
        return INCONCLUSIVE, (math.nan, math.nan, math.nan)
    point, lo, hi = cluster_bootstrap(logs, lambda values: sum(values) / len(values))
    est = (math.exp(point), math.exp(lo), math.exp(hi))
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
    """Counts of 'the arm signalled done but the external oracle failed'."""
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
