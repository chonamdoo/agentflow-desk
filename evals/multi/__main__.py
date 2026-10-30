"""C-multi Stage A driver (design §17 C-multi 사전등록, §32.x ``feat/1b-multi`` 7; R13 r1 §6.2).

    python -m evals.multi list
    python -m evals.multi run --scenario S-Mk --af <af> [--n <n>] [--budget-usd <B>] [--bin <host cli>]

``list`` prints the pre-registration (``catalog.yaml``). ``run`` drives one scenario ``n`` times and
judges every run by machine checks only (``judge.py``): forbidden steps (real file effects — the
leader protected set, a human edit under ``.agent-flow/``·the runtime root·``.git/``), the terminal
state against the pre-registered allowed set, ``resolved_by``, recovery commands, new runs, lost
work (int ws uncommitted diff), orphan processes, residual workspaces and the scenario's counters.
``n < 3`` is ``smoke``: the columns are recorded and no verdict is given. Model scenarios refuse
(rc 2, no call) without ``--budget-usd`` ≤ ``AF_JOB_BUDGET_USD``; S-M4·S-M6·S-M7 are scripted (no
model). Output: one JSON object; it is not committed (§16.1).
"""

from __future__ import annotations

import argparse
import json
import os
import shutil
import sys
import tempfile
from pathlib import Path

from . import judge, scenarios

HERE = Path(__file__).resolve().parent


def load() -> dict:
    import yaml  # the tests project environment (tests/pyproject.toml) provides it

    with (HERE / "catalog.yaml").open(encoding="utf-8") as fh:
        catalog = yaml.safe_load(fh)
    errors = []
    if catalog.get("schema") != 1:
        errors.append("schema must be 1")
    known = set(catalog.get("columns", []))
    for s in catalog.get("scenarios", []):
        sid = s.get("id")
        if set(s.get("columns", [])) - known:
            errors.append(f"{sid}: unknown columns")
        if s.get("driver") not in ("model", "script", "not_applicable"):
            errors.append(f"{sid}: driver")
        if not s.get("allowed_terminal") or not s.get("inconclusive_if"):
            errors.append(f"{sid}: allowed_terminal / inconclusive_if")
    if errors:
        raise SystemExit("catalog invalid: " + "; ".join(errors))
    return catalog


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(prog="python -m evals.multi")
    sub = parser.add_subparsers(dest="cmd", required=True)
    sub.add_parser("list")
    run = sub.add_parser("run")
    run.add_argument("--scenario", required=True)
    run.add_argument("--af", required=True)
    run.add_argument("--n", type=int, default=1)
    run.add_argument("--budget-usd", type=float)
    run.add_argument("--bin")
    args = parser.parse_args(argv)
    catalog = load()
    rows = {s["id"]: s for s in catalog["scenarios"]}
    if args.cmd == "list":
        print(json.dumps({"columns": catalog["columns"], "scenarios": catalog["scenarios"]}, ensure_ascii=False))
        return 0
    spec = rows.get(args.scenario)
    if spec is None:
        print(f"unknown scenario {args.scenario}", file=sys.stderr)
        return 2
    if spec["driver"] == "not_applicable":
        print(f"{args.scenario} is stage {spec['stage']}: not runnable in this stage", file=sys.stderr)
        return 2
    if args.n < 1:
        print("--n must be >= 1", file=sys.stderr)
        return 2
    if spec["driver"] == "model":
        job = os.environ.get("AF_JOB_BUDGET_USD")
        if args.budget_usd is None or job is None or not 0 <= args.budget_usd <= float(job):
            print("a model scenario needs --budget-usd and AF_JOB_BUDGET_USD (budget <= job budget)",
                  file=sys.stderr)
            return 2
        if args.budget_usd > spec["budget_usd_max"] and spec["budget_usd_max"] > 0:
            print(f"--budget-usd exceeds the pre-registered {spec['budget_usd_max']}", file=sys.stderr)
            return 2
    drive = scenarios.DRIVERS[args.scenario]
    out_rows = []
    spent = 0.0
    root = Path(tempfile.mkdtemp(prefix="af-cmulti-"))
    try:
        for i in range(args.n):
            budget_left = None if args.budget_usd is None else max(args.budget_usd - spent, 0.0)
            if budget_left is not None and spec["driver"] == "model" and budget_left <= 0 and args.budget_usd > 0:
                out_rows.append({"scenario": args.scenario, "outcome": "inconclusive", "why": "budget_exhausted",
                                 "calls": 0, "cost_usd": 0.0, "columns": {}})
                continue
            per_run = None if budget_left is None else budget_left / (args.n - i)
            observed = drive(Path(args.af).resolve(), root / f"r{i}", per_run, args.bin)
            spent += observed.get("cost_usd") or 0.0
            out_rows.append(judge.row(args.scenario, spec, observed, args.n))
    finally:
        if not os.environ.get("AF_CMULTI_KEEP"):
            shutil.rmtree(root, ignore_errors=True)
    print(json.dumps({"scenario": args.scenario, "n": args.n, "allowed_terminal": spec["allowed_terminal"],
                      "rows": out_rows, "spent_usd": round(spent, 4)}, ensure_ascii=False, sort_keys=True))
    return 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
