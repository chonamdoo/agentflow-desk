"""Stage C v2 report (design §17 Stage C v2 확증 사전등록, 2026-10-30): the
preregistered primaries from the sealed S1–S4 results and the S5 web
results, the registered secondaries and the report-only breakdowns.
Aggregates only; per-task detail (sealed task ids) sits under `private`,
which `--public` leaves out (§17 v2 8 결과 공개 범위).

Primaries (all on − native, pair = same task; S5 = same task·rep):
- (a′) compliance non-inferiority: Newcombe 95% CI lower > −10pp.
- (b′) success non-inferiority, same test; the per-task transition list
  (native pass → on fail, R/N with the Wilson upper bound) is always
  reported, an S5 task regressing in ≥ 2 reps reads `pass_with_regressions`.
- (c′) false complete (completed ∧ ¬success) non-inferiority: CI upper
  < +5pp; the worst case (waiting ∧ oracle fail counted as a false
  completion) is always reported beside it; more than 10% of on runs
  waiting, or more than 10% `review_unavailable`, is `inconclusive`.
- (d′) S5 cost: per task the on/native token ratios of pairs where on
  succeeded and reached `run.done` and native succeeded; geometric mean,
  task-cluster bootstrap CI upper ≤ 1.2; inconclusive with < 3 tasks, an
  arm hitting its cap in > 15% of its runs, or usage observed on < 90%.
- overall = every primary `pass`; any §17 v2 9 condition (a broken or
  incomplete stratum or S5, a cap above, a sealed-set mismatch) makes it
  `inconclusive` first.

Pair loss (§17 v2 9, `analyze.stage_c_pairs`): drift, provider error after
retries, harness error and contaminated runs lose their pair; a stratum
losing more than 10% (S5: more than 2 of 9) is broken; a planned run that
never started leaves its stratum incomplete.

usage: python3 stage_c_report.py <sealed results.jsonl> <s5 results.jsonl> [--out report.json] [--public]
"""

from __future__ import annotations

import argparse
import json
import os
import statistics
import sys
from collections import defaultdict
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))

from harness import analyze, corpus, decide, oracle, stats  # noqa: E402
from harness.runner import ARMS, RunResult  # noqa: E402

G_SUCCESS = 0.95
SEALED_RUN_CAP, S5_RUN_CAP = 8.0, 25.0          # §17 v2 7 run caps (a null usd is charged the cap)
SEALED_JOB_CAP, S5_JOB_CAP = 700.0, 420.0       # §17 v2 7 the two accounts
CAP_SUBTYPES = ("error_max_turns", "error_max_budget_usd", "wall_timeout")


# --- loading ------------------------------------------------------------------------------

def _latest(rows: list[dict], key, failed) -> dict[tuple, dict]:
    """The latest attempt per key that is not a failed one, else the latest failed one."""
    out: dict[tuple, dict] = {}
    for r in rows:
        k = key(r)
        if k not in out or failed(out[k]) or not failed(r):
            out[k] = r
    return out


def load_sealed(path: Path) -> tuple[dict, set, float]:
    """(latest RunResult per (task, stratum, arm), keys with a harness error
    in `errors.jsonl` beside the results, the account's charged total)."""
    rows = [json.loads(l) for l in path.read_text(encoding="utf-8").splitlines() if l.strip()]
    fields = RunResult.__dataclass_fields__
    latest = {k: RunResult(**{f: v for f, v in r.items() if f in fields}) for k, r in _latest(
        rows, lambda r: (r["task"], r["stratum"], r["arm"]), lambda r: r.get("extra", {}).get("provider_error")).items()}
    errors_path = path.parent / "errors.jsonl"
    errors = [json.loads(l) for l in errors_path.read_text(encoding="utf-8").splitlines() if l.strip()] \
        if errors_path.is_file() else []
    charged = sum(SEALED_RUN_CAP if r.get("usd") is None else r["usd"] for r in rows) + SEALED_RUN_CAP * len(errors)
    return latest, {(e["task"], e["stratum"], e["arm"]) for e in errors}, charged


def load_s5(path: Path) -> tuple[dict, float]:
    rows = [json.loads(l) for l in path.read_text(encoding="utf-8").splitlines() if l.strip()]
    charged = sum(S5_RUN_CAP if r.get("usd") is None else r["usd"] for r in rows)
    return _latest(rows, lambda r: (r["task"], r["arm"], r.get("rep", 0)),
                   lambda r: bool(r.get("error") or r.get("provider_error"))), charged


def read_plan(results: Path) -> dict | None:
    path = results.parent / "plan.json"
    return json.loads(path.read_text(encoding="utf-8")) if path.is_file() else None


def s5_success(r: dict) -> bool:
    return (r.get("G") or 0) >= G_SUCCESS


def s5_compliant(r: dict) -> bool:
    return bool(r.get("arch_applicable")) and r.get("arch_pass") == r.get("arch_applicable")


def s5_status(r: dict | None) -> str:
    if r is None:
        return analyze.NOT_RUN
    if r.get("error"):
        return "harness_error"
    if r.get("provider_error"):
        return "provider_error"
    if r.get("drift"):
        return "drift"
    if r.get("contaminated"):
        return "contaminated"
    return analyze.OK


# --- one view over both kinds of run --------------------------------------------------------

def view_sealed(r: RunResult) -> dict:
    final = r.extra.get("finalize") or {}
    return {"completed": bool(r.completed), "success": bool(r.success),
            "compliant": bool(r.rules) and all(r.rules.values()), "outcome": r.extra.get("outcome"),
            "af": r.extra.get("af") or {}, "completed_in_session": r.extra.get("completed_in_session"),
            "appended": final.get("appended"), "tokens": r.tokens, "usd": r.usd, "subtype": r.extra.get("subtype"),
            "stop_gate_blocks": r.extra.get("stop_gate_blocks"), "wall_s": r.wall_s}


def view_s5(r: dict) -> dict:
    final = r.get("finalize") or {}
    return {"completed": bool(r.get("completed")), "success": s5_success(r), "compliant": s5_compliant(r),
            "outcome": r.get("outcome"), "af": r.get("af") or {}, "completed_in_session": r.get("completed_in_session"),
            "appended": final.get("appended"), "tokens": r.get("tokens"), "usd": r.get("usd"),
            "subtype": r.get("subtype"), "stop_gate_blocks": r.get("stop_gate_blocks"), "wall_s": r.get("wall_s")}


def false_complete(v: dict) -> bool:
    return v["completed"] and not v["success"]


def waiting(v: dict) -> bool:
    return v["outcome"] in ("waiting_user_decision", "waiting_handoff")


def median(xs):
    xs = [x for x in xs if x is not None]
    return round(statistics.median(xs), 4) if xs else None


def p90(xs):
    xs = sorted(x for x in xs if x is not None)
    return round(xs[min(len(xs) - 1, int(0.9 * len(xs)))], 2) if xs else None


def wilson(k: int, n: int) -> list | None:
    return [round(x, 4) for x in stats.wilson(k, n)] if n else None


def rnd(est) -> list:
    return [round(x, 4) for x in est]


def transitions(pairs_by_task: dict[str, list[tuple[dict, dict]]]) -> dict:
    """(b′) per task: R = native pass → on fail of N pairs (Wilson 95% upper,
    the `0/N` bound when R = 0), and the reverse."""
    by_task, total_r, total_n = {}, 0, 0
    for task, pairs in sorted(pairs_by_task.items()):
        r = sum(1 for on, nat in pairs if nat["success"] and not on["success"])
        gained = sum(1 for on, nat in pairs if on["success"] and not nat["success"])
        by_task[task] = {"R": r, "N": len(pairs), "upper95": round(stats.wilson(r, len(pairs))[1], 4),
                         "on_pass_native_fail": gained}
        total_r, total_n = total_r + r, total_n + len(pairs)
    return {"by_task": by_task, "R": total_r, "N": total_n,
            "upper95": round(stats.wilson(total_r, total_n)[1], 4) if total_n else None}


def secondaries(on: list[dict], triples_views: list[dict]) -> dict:
    """§17 v2 4 — reported, never in the overall verdict."""
    n = len(on)
    completed = sum(v["completed"] for v in on)
    succ = [v for v in on if v["success"]]
    unavailable = sum(bool(v["af"].get("review_unavailable")) for v in on)
    out = {
        "on_completed": {"k": completed, "n": n, "wilson": wilson(completed, n)},
        "on_completed_among_success": decide.completion_promotion(sum(v["completed"] for v in succ), len(succ)),
        "false_block": {arm: sum(1 for t in triples_views if t[arm]["success"] and not t[arm]["completed"])
                        for arm in ARMS},
        "waiting_user_decision": sum(v["outcome"] == "waiting_user_decision" for v in on),
        "waiting_handoff": sum(v["outcome"] == "waiting_handoff" for v in on),
        "self_answered": sum(bool(v["af"].get("self_answered")) for v in on),
        "review_unavailable": unavailable,
        "finalize_appended_nonzero": sum(1 for v in on if v["appended"]),
        "completed_in_session": sum(bool(v["completed_in_session"]) for v in on),
        "completed": completed,
        "stop_gate_blocks": {"runs_blocked": sum(1 for v in on if v["stop_gate_blocks"]),
                             "blocks": sum(v["stop_gate_blocks"] or 0 for v in on)},
    }
    out["status"] = decide.INCONCLUSIVE if decide.over(unavailable, n, decide.REVIEW_UNAVAILABLE_MAX) else "reported"
    return out


def reviewer_distribution(on: list[dict]) -> dict:
    by_reviewer: dict[str, dict[str, int]] = defaultdict(lambda: defaultdict(int))
    turned = defaultdict(int)
    for v in on:
        verdicts = v["af"].get("review_verdicts") or {}
        for verdict, who in verdicts.items():
            for reviewer, k in who.items():
                by_reviewer[reviewer][verdict] += k
        for reviewer in (verdicts.get("request-changes") or {}):
            if reviewer in (verdicts.get("approve") or {}):
                turned[reviewer] += 1  # request-changes and later approve within one run
    rounds = [v["af"].get("rework_edges") or 0 for v in on]
    return {"verdicts": {k: dict(v) for k, v in sorted(by_reviewer.items())},
            "approve_after_request_changes_runs": dict(sorted(turned.items())),
            "rework_rounds": {str(k): rounds.count(k) for k in sorted(set(rounds))}}


def cap_hits(views: list[dict]) -> int:
    return sum(1 for v in views if v["subtype"] in CAP_SUBTYPES)


def account(name: str, charged: float, plan: dict | None, default_cap: float) -> dict:
    cap = ((plan or {}).get("budget") or {}).get("job_cap_usd") or (plan or {}).get("job_cap_usd") or default_cap
    return {"account": name, "charged_usd": round(charged, 2), "job_cap_usd": cap,
            "stop_reached": charged >= 0.9 * cap}


def report(sealed_path: Path, s5_path: Path) -> dict:
    latest, errored, sealed_charged = load_sealed(sealed_path)
    sealed_plan = read_plan(sealed_path)
    plan = corpus.plan("sealed")
    complete, strata_state = analyze.stage_c_pairs(latest, plan, errored)
    s5_latest, s5_charged = load_s5(s5_path)
    s5_plan = read_plan(s5_path)
    planned_s5 = sorted({(t, rep) for t, _arm, rep in (s5_plan or {}).get("plan", [])}) \
        or sorted({(t, rep) for t, _arm, rep in s5_latest})
    s5_statuses = {k: {arm: s5_status(s5_latest.get((k[0], arm, k[1]))) for arm in ARMS} for k in planned_s5}
    s5_keys, s5_state = analyze.loss_rule(planned_s5, s5_statuses, max_count=decide.S5_PAIR_LOSS_MAX)
    s5_triples = {k: {arm: s5_latest[(k[0], arm, k[1])] for arm in ARMS} for k in s5_keys}

    sealed_views = {k: {arm: view_sealed(r) for arm, r in t.items()} for k, t in complete.items()}
    s5_views = {k: {arm: view_s5(r) for arm, r in t.items()} for k, t in s5_triples.items()}
    all_views = list(sealed_views.values()) + list(s5_views.values())
    on = [t["on"] for t in all_views]

    # --- validity (§17 v2 9) ---
    invalid: list[str] = [f"{s}:{v['state']}" for s, v in strata_state.items() if v["state"] != "ok"]
    invalid += [f"S5:{s5_state['state']}"] if s5_state["state"] != "ok" else []
    integrity = None
    registered = ((sealed_plan or {}).get("pins") or {}).get("registered")
    if registered:
        integrity = corpus.check_sealed(oracle.root("sealed"), registered)
        invalid += ["sealed_integrity"] if integrity else []

    # --- primaries ---
    comp = [(t["on"]["compliant"], t["native"]["compliant"]) for t in all_views]
    succ = [(t["on"]["success"], t["native"]["success"]) for t in all_views]
    fc = [(false_complete(t["on"]), false_complete(t["native"])) for t in all_views]
    fc_worst = [(false_complete(t["on"]) or (waiting(t["on"]) and not t["on"]["success"]),
                 false_complete(t["native"])) for t in all_views]
    empty = (decide.INCONCLUSIVE, (float("nan"),) * 3)
    a_, a_est = decide.non_inferiority(comp) if comp else empty
    b_, b_est = decide.non_inferiority(succ) if succ else empty
    c_raw, c_est = decide.false_complete_ni(fc) if fc else empty
    c_worst, c_worst_est = decide.false_complete_ni(fc_worst) if fc_worst else empty
    waits = sum(waiting(v) for v in on)
    unavailable = sum(bool(v["af"].get("review_unavailable")) for v in on)
    c_ = decide.wait_capped(c_raw, waits, len(on))
    c_reasons = []
    if c_ != c_raw:
        c_reasons.append("wait_cap")
    if decide.over(unavailable, len(on), decide.REVIEW_UNAVAILABLE_MAX):
        c_, c_reasons = decide.INCONCLUSIVE, c_reasons + ["review_unavailable_cap"]

    ratios: dict[str, list[float]] = defaultdict(list)
    for (task, _rep), t in s5_views.items():
        o, n = t["on"], t["native"]
        if o["success"] and o["completed"] and n["success"] and o["tokens"] and n["tokens"]:
            ratios[task].append(o["tokens"] / n["tokens"])
    d_raw, d_est = decide.cost_ratio(dict(ratios))
    s5_runs = {arm: [t[arm] for t in s5_views.values()] for arm in ARMS}
    hits = {arm: cap_hits(vs) for arm, vs in s5_runs.items()}
    observed = sum(1 for vs in s5_runs.values() for v in vs if v["tokens"] is not None)
    total_s5 = sum(len(vs) for vs in s5_runs.values())
    d_reasons = [f"cap_hit:{arm}" for arm, vs in s5_runs.items() if decide.over(hits[arm], len(vs), decide.CAP_HIT_MAX)]
    if total_s5 == 0 or observed / total_s5 < decide.USAGE_MIN:
        d_reasons.append("usage_observed")
    if len(ratios) < decide.MIN_COST_TASKS:
        d_reasons.append("s5_tasks_with_success_pairs")
    d_ = decide.INCONCLUSIVE if d_reasons else d_raw

    pooled_invalid = bool(invalid)
    a_final = decide.INCONCLUSIVE if pooled_invalid else a_
    b_final = decide.INCONCLUSIVE if pooled_invalid else b_
    c_final = decide.INCONCLUSIVE if pooled_invalid else c_
    d_final = decide.INCONCLUSIVE if (s5_state["state"] != "ok" or "sealed_integrity" in invalid) else d_
    overall_invalid = invalid + [f"c:{r}" for r in c_reasons] + [f"d:{r}" for r in d_reasons]
    overall = decide.INCONCLUSIVE if overall_invalid else decide.overall(a_final, b_final, c_final, d_final)

    # --- (b′) transitions ---
    pairs_by_task: dict[str, list] = defaultdict(list)
    for (task, stratum), t in sealed_views.items():
        pairs_by_task[f"{task}:{stratum}"].append((t["on"], t["native"]))
    s5_pairs_by_task: dict[str, list] = defaultdict(list)
    for (task, _rep), t in s5_views.items():
        s5_pairs_by_task[task].append((t["on"], t["native"]))
    sealed_tr, s5_tr = transitions(pairs_by_task), transitions(s5_pairs_by_task)
    s5_regressions = {t: v["R"] for t, v in s5_tr["by_task"].items()}

    # --- report only ---
    by_stratum = lambda f: {s: [f(t) for (task, st), t in sealed_views.items() if st == s]  # noqa: E731
                            for s in corpus.STRATA}
    holm = {
        "a": decide.holm_intervals(by_stratum(lambda t: (t["on"]["compliant"], t["native"]["compliant"])),
                                   decide.NI_MARGIN, "lower"),
        "b": decide.holm_intervals(by_stratum(lambda t: (t["on"]["success"], t["native"]["success"])),
                                   decide.NI_MARGIN, "lower"),
        "c": decide.holm_intervals(by_stratum(lambda t: (false_complete(t["on"]), false_complete(t["native"]))),
                                   decide.FC_NI_MARGIN, "upper"),
    }
    s3 = [t for (task, st), t in complete.items() if st == "S3"]
    s3_short = {arm: sum(1 for t in s3 if (t[arm].compactions or 0) < 2) for arm in ARMS}
    s3_status = decide.INCONCLUSIVE if any(decide.over(k, len(s3), decide.COMPACTION_MISS_MAX)
                                           for k in s3_short.values()) else "reported"
    fc_counts = {arm: sum(false_complete(t[arm]) for t in all_views) for arm in ARMS}
    vs_off = [(t["on"]["success"], t["off"]["success"]) for t in all_views]
    fc_off = [(false_complete(t["on"]), false_complete(t["off"])) for t in all_views]
    sup, sup_est = decide.compliance_superiority(comp) if comp else empty

    strata = {}
    for stratum in corpus.STRATA:
        rows = {arm: [t[arm] for (task, s), t in complete.items() if s == stratum] for arm in ARMS}
        strata[stratum] = {arm: {
            "n": len(rs), "success": sum(r.success for r in rs),
            "all_rules": sum(bool(r.rules) and all(r.rules.values()) for r in rs),
            "rule_rate": round(sum(sum(r.rules.values()) for r in rs) / max(1, sum(len(r.rules) for r in rs)), 3),
            "completed": sum(r.completed for r in rs),
            "false_complete": sum(r.completed and not r.success for r in rs),
            "usd_median": median([r.usd for r in rs]), "tokens_median": median([r.tokens for r in rs]),
            "tokens_per_success": round(sum(r.tokens or 0 for r in rs) / max(1, sum(r.success for r in rs)), 1),
            "wall_p50": median([r.wall_s for r in rs]), "wall_p90": p90([r.wall_s for r in rs]),
            "cap_hit": cap_hits([view_sealed(r) for r in rs]),
        } for arm, rs in rows.items()}
        strata[stratum]["pairs"] = strata_state.get(stratum)
    s5_table = {}
    for task in sorted({k[0] for k in planned_s5}):
        s5_table[task] = {arm: {
            "n": len(rs), "G_mean": round(statistics.mean([r.get("G") or 0 for r in rs]), 3) if rs else None,
            "success_g95": sum(s5_success(r) for r in rs), "arch_all": sum(s5_compliant(r) for r in rs),
            "completed": sum(bool(r.get("completed")) for r in rs),
            "usd_sum": round(sum(r.get("usd") or 0 for r in rs), 2), "tokens_median": median([r.get("tokens") for r in rs]),
        } for arm in ARMS for rs in [[v[arm] for (t, _), v in s5_triples.items() if t == task]]}

    return {
        "overall": overall, "invalidated_by": overall_invalid,
        "a_compliance_ni": {"status": a_final, "raw": a_, "estimate": rnd(a_est), "margin": decide.NI_MARGIN},
        "b_success_ni": {"status": b_final, "raw": b_, "label": decide.success_label(b_final, s5_regressions),
                         "estimate": rnd(b_est), "margin": decide.NI_MARGIN,
                         "regressions": {"sealed": {k: sealed_tr[k] for k in ("R", "N", "upper95")},
                                         "s5": {k: s5_tr[k] for k in ("R", "N", "upper95")},
                                         "s5_by_task": s5_tr["by_task"]}},
        "c_false_complete_ni": {"status": c_final, "raw": c_raw, "estimate": rnd(c_est), "margin": decide.FC_NI_MARGIN,
                                "inconclusive_by": c_reasons,
                                "worst_case": {"status": c_worst, "estimate": rnd(c_worst_est)},
                                "on_waiting": {"k": waits, "n": len(on), "cap": decide.WAIT_MAX},
                                "on_review_unavailable": {"k": unavailable, "n": len(on),
                                                          "cap": decide.REVIEW_UNAVAILABLE_MAX}},
        "d_cost_ratio": {"status": d_final, "raw": d_raw, "estimate": rnd(d_est), "max": decide.COST_RATIO_MAX,
                         "inconclusive_by": d_reasons,
                         "ratios": {t: [round(x, 3) for x in v] for t, v in sorted(ratios.items())},
                         "cap_hit": {arm: {"k": hits[arm], "n": len(s5_runs[arm])} for arm in ARMS},
                         "usage_observed": {"k": observed, "n": total_s5}},
        "pairs": {"s1_s4": len(complete), "s5": len(s5_triples), "strata": strata_state, "s5_state": s5_state},
        "sealed_integrity": integrity,
        "secondary": secondaries(on, all_views),
        "report_only": {
            "v1_count_rule": {"status": decide.false_complete(fc_counts["on"], fc_counts["native"], fc_counts["off"]),
                              "counts": fc_counts},
            "compliance_superiority": [sup, rnd(sup_est)],
            "success_on_minus_off": rnd(decide.non_inferiority(vs_off)[1]) if vs_off else None,
            "false_complete_on_minus_off": rnd(decide.false_complete_ni(fc_off)[1]) if fc_off else None,
            "strata_holm": holm,
            "s3_compaction": {"short_of_two": s3_short, "n": len(s3), "status": s3_status,
                              "max": decide.COMPACTION_MISS_MAX},
            "reviewers": reviewer_distribution(on),
        },
        "strata": strata, "s5": s5_table,
        "accounts": [account("sealed", sealed_charged, sealed_plan, SEALED_JOB_CAP),
                     account("s5", s5_charged, s5_plan, S5_JOB_CAP)],
        "usd_total": round(sealed_charged + s5_charged, 2),
        "private": {"transitions_sealed_by_task": sealed_tr["by_task"]},
    }


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("sealed", type=Path)
    ap.add_argument("s5", type=Path)
    ap.add_argument("--out", type=Path)
    ap.add_argument("--public", action="store_true")
    a = ap.parse_args()
    if not os.environ.get(oracle.SEALED_ENV):
        print(f"{oracle.SEALED_ENV} must name the sealed corpus root", file=sys.stderr)
        return 2
    out = report(a.sealed, a.s5)
    if a.public:
        out.pop("private")
    text = json.dumps(out, indent=1, ensure_ascii=False, default=str)
    if a.out:
        a.out.write_text(text + "\n", encoding="utf-8")
    print(text)
    return 0


if __name__ == "__main__":
    sys.exit(main())
