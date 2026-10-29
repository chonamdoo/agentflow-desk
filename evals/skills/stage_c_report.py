"""Stage C report (design §17 Stage C 1차 가설 개정·실행 규약): the
preregistered primaries from the sealed S1–S4 results and the S5 web
results, plus report-only breakdowns. Aggregates only (no task text, no
rule check details).

- (a′) compliance non-inferiority on − native: S1–S4 "every rule followed"
  pairs, plus S5 pairs (rep k on vs rep k native: every applicable
  architecture item passed).
- (b′) success non-inferiority on − native: S1–S4 oracle success, S5
  G ≥ 0.95.
- (c) false complete (completed ∧ not success): on ≤ native ∧ on ≤ off + 2,
  S1–S4 and S5 together.
- (d′) S5 cost: per task the on/native token ratios of reps where both
  succeeded; geometric mean, task-cluster bootstrap CI ≤ 1.2.

usage: python3 stage_c_report.py <sealed results.jsonl> <s5 results.jsonl> [--sealed-root DIR] [--out report.json]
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

from harness import analyze, corpus, decide, oracle  # noqa: E402
from harness.runner import ARMS, RunResult  # noqa: E402

G_SUCCESS = 0.95


def sealed_results(path: Path) -> list[RunResult]:
    """The latest non-provider-error attempt per (task, stratum, arm)."""
    latest: dict[tuple[str, str, str], dict] = {}
    for line in path.read_text(encoding="utf-8").splitlines():
        r = json.loads(line)
        if r.get("extra", {}).get("provider_error"):
            continue
        latest[(r["task"], r["stratum"], r["arm"])] = r
    fields = RunResult.__dataclass_fields__
    return [RunResult(**{k: v for k, v in r.items() if k in fields}) for r in latest.values()]


def s5_rows(path: Path) -> list[dict]:
    rows: dict[tuple[str, str, int], dict] = {}
    for line in path.read_text(encoding="utf-8").splitlines():
        r = json.loads(line)
        if r.get("error"):
            continue
        rows[(r["task"], r["arm"], r.get("rep", 0))] = r
    return list(rows.values())


def s5_success(r: dict) -> bool:
    return (r.get("G") or 0) >= G_SUCCESS


def s5_compliant(r: dict) -> bool:
    return bool(r.get("arch_applicable")) and r.get("arch_pass") == r.get("arch_applicable")


def median(xs):
    xs = [x for x in xs if x is not None]
    return round(statistics.median(xs), 4) if xs else None


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("sealed", type=Path)
    ap.add_argument("s5", type=Path)
    ap.add_argument("--out", type=Path)
    a = ap.parse_args()
    if not os.environ.get(oracle.SEALED_ENV):
        print(f"{oracle.SEALED_ENV} must name the sealed corpus root", file=sys.stderr)
        return 2
    results = sealed_results(a.sealed)
    plan = corpus.plan("sealed")
    complete, broken = analyze.triples(results, plan)
    s5 = s5_rows(a.s5)
    by = defaultdict(dict)
    for r in s5:
        by[(r["task"], r.get("rep", 0))][r["arm"]] = r
    s5_triples = {k: v for k, v in by.items() if set(v) == set(ARMS)}

    def all_rules(r: RunResult) -> bool:
        return bool(r.rules) and all(r.rules.values())

    comp = [(all_rules(t["on"]), all_rules(t["native"])) for t in complete.values()]
    comp += [(s5_compliant(t["on"]), s5_compliant(t["native"])) for t in s5_triples.values()]
    succ = [(t["on"].success, t["native"].success) for t in complete.values()]
    succ += [(s5_success(t["on"]), s5_success(t["native"])) for t in s5_triples.values()]
    fc = {arm: sum(1 for t in complete.values() if t[arm].completed and not t[arm].success)
          + sum(1 for t in s5_triples.values() if t[arm].get("completed") and not s5_success(t[arm]))
          for arm in ARMS}
    ratios: dict[str, list[float]] = defaultdict(list)
    for (task, _rep), t in s5_triples.items():
        on, nat = t["on"], t["native"]
        if s5_success(on) and s5_success(nat) and on.get("tokens") and nat.get("tokens"):
            ratios[task].append(on["tokens"] / nat["tokens"])
    a_, a_est = decide.non_inferiority(comp)
    b_, b_est = decide.non_inferiority(succ)
    c_ = decide.false_complete(fc["on"], fc["native"], fc["off"])
    d_, d_est = decide.cost_ratio(dict(ratios))
    sup, sup_est = decide.compliance_superiority(comp)
    overall = decide.overall(a_, b_, c_, d_) if not broken else decide.INCONCLUSIVE

    strata = {}
    for stratum in corpus.STRATA:
        rows = {arm: [t[arm] for (task, s), t in complete.items() if s == stratum] for arm in ARMS}
        strata[stratum] = {arm: {
            "n": len(rs), "success": sum(r.success for r in rs), "all_rules": sum(all_rules(r) for r in rs),
            "rule_rate": round(sum(sum(r.rules.values()) for r in rs) / max(1, sum(len(r.rules) for r in rs)), 3),
            "completed": sum(r.completed for r in rs),
            "false_complete": sum(r.completed and not r.success for r in rs),
            "usd_median": median([r.usd for r in rs]), "tokens_median": median([r.tokens for r in rs]),
            "wall_p50": median([r.wall_s for r in rs]),
        } for arm, rs in rows.items()}
        on = rows["on"]
        strata[stratum]["on_af"] = {
            "completed_in_session": sum(bool(r.extra.get("completed_in_session")) for r in on),
            "reviewer_usd_median": median([(r.extra.get("reviewers") or {}).get("usd") for r in on]),
            "not_done_with_request_changes": sum(
                1 for r in on if not r.completed and any(
                    v.get("verdict") == "request-changes" for v in (r.extra.get("finalize") or {}).get("reviews", []))),
            # §35 17: runs left waiting on the user (never counted as false completions).
            "waiting_user_decision": sum(1 for r in on if r.extra.get("outcome") == "waiting_user_decision"),
            "waiting_handoff": sum(1 for r in on if r.extra.get("outcome") == "waiting_handoff"),
        }
        if stratum == "S3":
            strata[stratum]["compaction_reached_2"] = {arm: sum((r.compactions or 0) >= 2 for r in rs)
                                                       for arm, rs in rows.items()}
    s5_table = {}
    for task in sorted({k[0] for k in by}):
        s5_table[task] = {arm: {
            "n": len(rs), "G_mean": round(statistics.mean([r.get("G") or 0 for r in rs]), 3) if rs else None,
            "success_g95": sum(s5_success(r) for r in rs), "arch_all": sum(s5_compliant(r) for r in rs),
            "arch_pass_mean": round(statistics.mean([r.get("arch_pass") or 0 for r in rs]), 2) if rs else None,
            "completed": sum(bool(r.get("completed")) for r in rs),
            "usd_sum": round(sum(r.get("usd") or 0 for r in rs), 2), "tokens_median": median([r.get("tokens") for r in rs]),
        } for arm in ARMS for rs in [[v[arm] for (t, _), v in by.items() if t == task and arm in v]]}
    report = {
        "overall": overall, "broken_strata": broken,
        "a_compliance_ni": [a_, a_est], "b_success_ni": [b_, b_est], "c_false_complete": [c_, fc],
        "d_cost_ratio": [d_, d_est, {t: [round(x, 3) for x in v] for t, v in ratios.items()}],
        "pairs": {"s1_s4": len(complete), "s5": len(s5_triples)},
        "report_only": {"compliance_superiority": [sup, sup_est]},
        "strata": strata, "s5": s5_table,
        "usd_total": round(sum(r.usd or 0 for r in results) + sum(r.get("usd") or 0 for r in s5), 2),
    }
    text = json.dumps(report, indent=1, ensure_ascii=False, default=str)
    if a.out:
        a.out.write_text(text + "\n", encoding="utf-8")
    print(text)
    return 0


if __name__ == "__main__":
    sys.exit(main())
