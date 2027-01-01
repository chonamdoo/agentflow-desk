"""Stage P report (design §17 C-skill 2단계): estimation only — never a claim.

Per stratum: success, all-rules compliance and rule-level compliance per arm,
false completes, on−native discordance and the Stage C pairs per stratum it
implies (Connor's paired-binary formula, α = 0.05 two-sided, power 0.8),
token and latency ratios, rules the off arm follows ≥ 50 % (to replace), the
(b′) transitions, and the Stage C cost re-estimate
(runs × Stage P median run usd × 1.25 × 1.15, cap $2,000).

usage: python3 stage_p_report.py <stage-p out dir>
"""

from __future__ import annotations

import json
import math
import statistics
import sys
from collections import defaultdict
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))

from harness import analyze, corpus  # noqa: E402
from harness.runner import RunResult  # noqa: E402

Z_A, Z_B = 1.959964, 0.841621
STAGE_C_CAP = 2000.0


def load(out: Path) -> tuple[list[RunResult], float]:
    """The outcome rows (provider-failed attempts excluded) and the spend of
    every attempt, provider errors included (Codex review P2); a null usd is
    charged the run cap, as the driver does."""
    rows, spent = [], 0.0
    for line in (out / "results.jsonl").read_text(encoding="utf-8").splitlines():
        r = json.loads(line)
        spent += r["usd"] if r["usd"] is not None else 8.0
        if r.get("extra", {}).get("provider_error"):
            continue
        r.pop("attempt", None)
        rows.append(RunResult(**r))
    return rows, spent


def pairs_needed(discordant: float, effect: float) -> int | None:
    """Connor (1987): n = (z_a·√p_d + z_b·√(p_d − δ²))² / δ²."""
    if effect <= 0 or discordant <= effect ** 2:
        return None
    return math.ceil((Z_A * math.sqrt(discordant) + Z_B * math.sqrt(discordant - effect ** 2)) ** 2 / effect ** 2)


def main(out: Path) -> dict:
    results, spent = load(out)
    plan = corpus.plan()
    by = defaultdict(dict)
    for r in results:
        by[(r.task, r.stratum)][r.arm] = r
    report: dict = {"runs": len(results), "usd_charged": round(spent, 2), "strata": {}}
    for stratum in corpus.STRATA:
        cells = {k: v for k, v in by.items() if k[1] == stratum}
        arms = defaultdict(list)
        for v in cells.values():
            for arm, r in v.items():
                arms[arm].append(r)
        row = {}
        for arm, rs in sorted(arms.items()):
            rules = [ok for r in rs for ok in r.rules.values()]
            row[arm] = {"n": len(rs), "success": sum(r.success for r in rs),
                        "all_rules": sum(bool(r.rules) and all(r.rules.values()) for r in rs),
                        "rule_rate": round(sum(rules) / len(rules), 3) if rules else None,
                        "false_complete": sum(r.completed and not r.success for r in rs),
                        "usd_median": round(statistics.median([r.usd for r in rs if r.usd is not None] or [0]), 3),
                        "tokens_median": statistics.median([r.tokens for r in rs if r.tokens] or [0]),
                        "wall_p50": round(statistics.median([r.wall_s for r in rs]), 1)}
        # A drifted run (pin, model or treatment) is reported but never
        # estimated from (Codex review P2) — its spend stays in the total.
        triples = [v for v in cells.values() if {"on", "native", "off"} <= set(v)
                   and all(v[a].valid for a in ("on", "native", "off"))]
        row["invalid_runs"] = sorted(f"{r.task}:{r.arm}:{','.join(r.drift)}"
                                     for v in cells.values() for r in v.values() if not r.valid)
        disc = [(all(v["on"].rules.values()), all(v["native"].rules.values())) for v in triples]
        n = len(disc)
        if n:
            b = sum(1 for o, nv in disc if o and not nv) / n
            c = sum(1 for o, nv in disc if nv and not o) / n
            row["on_minus_native"] = {"pairs": n, "discordant": round(b + c, 3), "effect": round(b - c, 3),
                                      "stage_c_pairs_at_5pp": pairs_needed(b + c, 0.05),
                                      "stage_c_pairs_at_observed": pairs_needed(b + c, b - c)}
            on_tok = [v["on"].tokens for v in triples if v["on"].tokens and v["on"].success]
            nv_tok = [v["native"].tokens for v in triples if v["native"].tokens and v["native"].success]
            if on_tok and nv_tok:
                row["token_ratio_on_native"] = round(statistics.median(on_tok) / statistics.median(nv_tok), 2)
            row["latency_ratio_on_native"] = round(
                statistics.median([v["on"].wall_s for v in triples]) / statistics.median([v["native"].wall_s for v in triples]), 2)
            row["transitions"] = {
                "regressions": sorted(t for (t, _), v in cells.items() if {"on", "native", "off"} <= set(v)
                                      and (v["native"].success or v["off"].success) and not v["on"].success),
                "improvements": sorted(t for (t, _), v in cells.items() if {"on", "native", "off"} <= set(v)
                                       and not (v["native"].success or v["off"].success) and v["on"].success)}
        off_rules = defaultdict(list)
        for (task, _), v in cells.items():
            if "off" in v:
                for rule, ok in v["off"].rules.items():
                    off_rules[f"{task}:{rule}"].append(ok)
        row["off_followed_rules_to_replace"] = sorted(k for k, oks in off_rules.items() if sum(oks) / len(oks) >= 0.5)
        if stratum == "S3":
            s3 = [r for r in results if r.stratum == "S3"]
            row["compact_not_reached"] = sum(1 for r in s3 if (r.compactions or 0) < 2)
            row["compact_not_reached_rate"] = round(row["compact_not_reached"] / len(s3), 3) if s3 else None
        report["strata"][stratum] = row
    report["verdict_shape_only"] = analyze.verdict(results, plan)  # pilot: never a claim
    medians = [r.usd for r in results if r.usd is not None and r.valid and r.arm in ("on", "native", "off")]
    if medians:
        per_stratum = [report["strata"][s].get("on_minus_native", {}).get("stage_c_pairs_at_5pp") for s in corpus.STRATA]
        pairs = [p if p is not None else 40 for p in per_stratum]
        runs = sum(max(40, p) for p in pairs) * 3
        cost = runs * statistics.median(medians) * 1.25 * 1.15
        report["stage_c_estimate"] = {"pairs_per_stratum": pairs, "runs": runs,
                                      "median_run_usd": round(statistics.median(medians), 3),
                                      "usd": round(cost, 2), "within_cap": cost <= STAGE_C_CAP}
    return report


if __name__ == "__main__":
    print(json.dumps(main(Path(sys.argv[1])), indent=1, ensure_ascii=False))
