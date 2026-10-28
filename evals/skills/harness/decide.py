"""The preregistered decisions (design §17 C-skill 1차 판정).

Every function returns `pass`, `fail` or `inconclusive`; `inconclusive`
is a proper state, never coerced to pass or fail.
"""

from __future__ import annotations

from typing import Sequence

from .stats import paired_difference

PASS, FAIL, INCONCLUSIVE = "pass", "fail", "inconclusive"

COMPLIANCE_MIN_POINT = 0.05   # (a) on − native: lower bound > 0 and point ≥ +5pp
SUCCESS_MARGIN = -0.10        # (b) on − off non-inferiority margin
FALSE_COMPLETE_SLACK = 2      # (c) on ≤ native and on ≤ off + 2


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


def overall(a: str, b: str, c: str) -> str:
    """'agentFlow injection is at least as good' needs (a)(b)(c) all pass
    (an intersection-union test: no multiplicity correction needed)."""
    if a == b == c == PASS:
        return PASS
    if FAIL in (a, b, c):
        return FAIL
    return INCONCLUSIVE
