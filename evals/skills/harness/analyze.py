"""From run results to the preregistered verdict (design §17 C-skill)."""

from __future__ import annotations

from collections import defaultdict

from . import decide
from .runner import ARMS, RunResult


def triples(results: list[RunResult], plan: list[tuple[str, str]]) -> tuple[dict[tuple[str, str], dict[str, RunResult]], list[str]]:
    """Complete, valid (task, stratum) triples and the strata left
    incomplete or invalid (those are `inconclusive`, never analysed on the
    part that finished). Every planned entry counts — one that never ran
    (a budget stop between triples) breaks its stratum (Codex review P2)."""
    grouped: dict[tuple[str, str], dict[str, RunResult]] = defaultdict(dict)
    for key in plan:
        grouped[key]
    for r in results:
        if r.arm in ARMS:  # the Stage P `pointer` arm is reported, never in the triples
            grouped[(r.task, r.stratum)][r.arm] = r
    complete, broken = {}, set()
    for key, arms in grouped.items():
        if set(arms) == set(ARMS) and all(a.valid for a in arms.values()):
            complete[key] = arms
        else:
            broken.add(key[1])
    return complete, sorted(broken)


def verdict(results: list[RunResult], plan: list[tuple[str, str]]) -> dict:
    complete, broken = triples(results, plan)
    if broken or not complete:
        return {"overall": decide.INCONCLUSIVE, "reason": "incomplete_or_invalid_strata", "strata": broken}
    compliance = [(t["on"].rules and all(t["on"].rules.values()), t["native"].rules and all(t["native"].rules.values()))
                  for t in complete.values()]
    success = [(t["on"].success, t["off"].success) for t in complete.values()]
    false_complete = {arm: sum(1 for t in complete.values() if t[arm].completed and not t[arm].success)
                      for arm in ARMS}
    a, a_est = decide.compliance_superiority(compliance)
    b, b_est = decide.success_non_inferiority(success)
    c = decide.false_complete(false_complete["on"], false_complete["native"], false_complete["off"])
    regressions = sorted(f"{task}:{stratum}" for (task, stratum), t in complete.items()
                         if (t["native"].success or t["off"].success) and not t["on"].success)
    return {"overall": decide.overall(a, b, c), "a": a, "a_estimate": a_est, "b": b, "b_estimate": b_est,
            "c": c, "false_complete": false_complete, "regressions": regressions, "pairs": len(complete)}
