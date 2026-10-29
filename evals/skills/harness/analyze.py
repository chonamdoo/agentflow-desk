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
    def all_rules(r: RunResult) -> bool:
        return bool(r.rules) and all(r.rules.values())

    # 2026-10-29 amendment (§17 Stage C 1차 가설 개정): (a′) compliance and
    # (b′) success are on − native non-inferiority; superiority and on − off
    # are reported, not decided on. (d′) cost is decided on S5 data
    # (`cost_ratio`), outside these S1–S4 triples.
    compliance = [(all_rules(t["on"]), all_rules(t["native"])) for t in complete.values()]
    success = [(t["on"].success, t["native"].success) for t in complete.values()]
    false_complete = {arm: sum(1 for t in complete.values() if t[arm].completed and not t[arm].success)
                      for arm in ARMS}
    a, a_est = decide.non_inferiority(compliance)
    b, b_est = decide.non_inferiority(success)
    c = decide.false_complete(false_complete["on"], false_complete["native"], false_complete["off"])
    superiority, sup_est = decide.compliance_superiority(compliance)
    vs_off, vs_off_est = decide.success_non_inferiority([(t["on"].success, t["off"].success) for t in complete.values()])
    regressions = sorted(f"{task}:{stratum}" for (task, stratum), t in complete.items()
                         if (t["native"].success or t["off"].success) and not t["on"].success)
    return {"overall": decide.overall(a, b, c), "a": a, "a_estimate": a_est, "b": b, "b_estimate": b_est,
            "c": c, "false_complete": false_complete, "regressions": regressions, "pairs": len(complete),
            "report": {"compliance_superiority": [superiority, sup_est], "success_vs_off": [vs_off, vs_off_est]}}
