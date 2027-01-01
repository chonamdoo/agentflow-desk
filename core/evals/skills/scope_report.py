"""Delivery scope per run (agentFlow#102 §6.1 P3b): which part of each render
the hook actually submitted (`render.submitted.scope`), grouped by stratum and
arm, so a C-skill result is never read as "skill body inlined" when the hook
fell back to the variable suffix plus a file pointer.

Report only. It reads a results file and prints; it never changes a decision,
and it is deliberately separate from the files Stage C v2 pins by sha256
(`stage_c_v2_pins.json`), so adding it does not move `analysis_digest`.

Accepted row shapes:
  * Stage P / smoke (`harness.runner`): `extra.af.scopes`
  * S5 pilots (`lumi_pilot.py`, `lumi_app_pilot.py`): `af.render_submitted_scopes`
A row without af data (native, off) has no scope and is counted as `none`.

usage: python3 scope_report.py <results.jsonl> [--json]
"""

from __future__ import annotations

import json
import sys
from collections import Counter, defaultdict
from pathlib import Path


def scopes_of(row: dict) -> list[str] | None:
    """The submitted scopes of one run, or None when the run has no af data."""
    extra_af = (row.get("extra") or {}).get("af")
    if isinstance(extra_af, dict) and "scopes" in extra_af:
        return sorted(extra_af["scopes"])
    af = row.get("af")
    if isinstance(af, dict) and "render_submitted_scopes" in af:
        return sorted(af["render_submitted_scopes"])
    return None


def label(scopes: list[str] | None) -> str:
    """One label per run: `none`, `full`, or the non-full scopes it fell back to."""
    if scopes is None:
        return "none"
    if not scopes:
        return "not_submitted"
    fallback = [s for s in scopes if s != "full"]
    return "+".join(fallback) if fallback else "full"


def report(rows: list[dict]) -> dict[str, dict[str, dict[str, int]]]:
    """{group: {arm: {label: runs}}}; group is the stratum, else the task."""
    out: dict[str, dict[str, Counter]] = defaultdict(lambda: defaultdict(Counter))
    for row in rows:
        group = str(row.get("stratum") or row.get("task") or "?")
        arm = str(row.get("arm") or "?")
        out[group][arm][label(scopes_of(row))] += 1
    return {g: {a: dict(c) for a, c in sorted(arms.items())} for g, arms in sorted(out.items())}


def main(argv: list[str]) -> int:
    args = [a for a in argv if a != "--json"]
    if len(args) != 1:
        print(__doc__.strip().splitlines()[-1], file=sys.stderr)
        return 2
    rows = [json.loads(line) for line in Path(args[0]).read_text(encoding="utf-8").splitlines() if line.strip()]
    result = report(rows)
    if "--json" in argv:
        print(json.dumps(result, ensure_ascii=False, sort_keys=True))
        return 0
    print("| group | arm | runs by submitted scope |")
    print("|---|---|---|")
    for group, arms in result.items():
        for arm, counts in arms.items():
            cells = ", ".join(f"{k} {v}" for k, v in sorted(counts.items()))
            print(f"| {group} | {arm} | {cells} |")
    return 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
