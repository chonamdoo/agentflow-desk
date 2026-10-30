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


# --- Stage C v2: the registered pair-loss rule (design §17 Stage C v2 9) -------------
#
# `triples` above is the strict Stage P rule (one missing or invalid run
# breaks its stratum) and stays for Stage P. Stage C v2 registers a
# tolerance instead: a drift run (host·model·treatment·af·kit·reviewer·
# principal pin), a provider error left after the retries, a harness error
# and a contaminated run lose their pair; a stratum is `broken` only when
# more than 10% of its planned pairs are lost (S5 web: more than 2 of 9).
# A planned run that never started (the budget stop) leaves its stratum
# `incomplete` — never analysed on the part that finished (§17 v2 7).

OK, NOT_RUN = "ok", "not_run"


def run_status(r: RunResult | None, errored: bool = False) -> str:
    """`ok`, a loss reason, or `not_run` for one planned run."""
    if r is None:
        return "harness_error" if errored else NOT_RUN
    if r.extra.get("provider_error"):
        return "provider_error"
    if r.drift:
        return "drift"
    if r.extra.get("contaminated"):
        return "contaminated"
    return OK


def loss_rule(planned: list, statuses: dict, *, max_fraction: float | None = None,
              max_count: int | None = None) -> tuple[list, dict]:
    """`statuses[key][arm]` = `run_status` of each arm (a missing arm is
    `not_run`). Returns the complete keys and the summary: planned, pairs,
    lost (by reason), not_run, state (`ok` | `broken` | `incomplete`)."""
    complete, lost, not_run = [], {}, 0
    for key in planned:
        arms = [statuses.get(key, {}).get(arm, NOT_RUN) for arm in ARMS]
        if all(a == OK for a in arms):
            complete.append(key)
            continue
        reasons = [a for a in arms if a not in (OK, NOT_RUN)]
        if reasons:
            lost[reasons[0]] = lost.get(reasons[0], 0) + 1
        else:
            not_run += 1
    n_lost = sum(lost.values())
    broken = (max_fraction is not None and planned and n_lost / len(planned) > max_fraction) \
        or (max_count is not None and n_lost > max_count)
    state = "broken" if broken else ("incomplete" if not_run or not planned else "ok")
    return complete, {"planned": len(planned), "pairs": len(complete), "lost": n_lost,
                      "lost_by_reason": dict(sorted(lost.items())), "not_run": not_run, "state": state}


def stage_c_pairs(latest: dict[tuple[str, str, str], RunResult], plan: list[tuple[str, str]],
                  errored: set[tuple[str, str, str]] = frozenset()) -> tuple[dict, dict]:
    """The S1–S4 pairs under the registered rule: (complete triples by
    (task, stratum), per-stratum summary)."""
    statuses = {(t, s): {arm: run_status(latest.get((t, s, arm)), (t, s, arm) in errored) for arm in ARMS}
                for t, s in plan}
    complete, summary = {}, {}
    for stratum in sorted({s for _, s in plan}):
        keys = [k for k in plan if k[1] == stratum]
        done, summary[stratum] = loss_rule(keys, statuses, max_fraction=decide.PAIR_LOSS_MAX)
        complete.update({k: {arm: latest[(k[0], k[1], arm)] for arm in ARMS} for k in done})
    return complete, summary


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
