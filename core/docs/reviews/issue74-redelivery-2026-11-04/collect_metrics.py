#!/usr/bin/env python3
"""Observed operation counts/time only. No modeled dollars or extrapolated TCO."""
import json
from pathlib import Path

root = Path(__file__).resolve().parent
rows = []
for group in (root / "runs/local-1", root / "astra-independent-run", root / "temporal"):
    for case in sorted(group.glob("*")):
        if not (case / "case.json").exists():
            continue
        commands = [json.loads(p.read_text()) for p in (case / "commands").glob("*.json")]
        targets = [r for r in commands if len(r["argv"]) > 1 and r["argv"][1] == "continue"]
        attempts = [json.loads(p.read_text()) for p in (case / "temporal-artifacts").glob("attempt-*.json")]
        records = [json.loads(line) for line in (case / "snapshots/final/ledger.jsonl").read_text().splitlines()]
        usage = [r["payload"] for r in records if r["type"] == "cost.call"]
        rows.append({
            "case": str(case.relative_to(root)),
            "af_continue_calls": len(targets) + len(attempts),
            "af_continue_seconds": round(sum(r["elapsed_ns"] / 1e9 for r in targets) + sum(r["elapsed_seconds"] for r in attempts), 6),
            "af_continue_sigkill": sum(r["exit"] == -9 for r in targets),
            "all_logged_subprocess_seconds": round(sum(r["elapsed_ns"] / 1e9 for r in commands) + sum(r["elapsed_seconds"] for r in attempts), 6),
            "validation_calls": sum(len(r["argv"]) > 1 and r["argv"][1] == "replay" for r in commands),
            "model_provider_processes": 0,
            "cost_call_unobserved_records": sum(r.get("status") == "unobserved" for r in usage),
            "cost_call_usd_null_records": sum(r.get("usd") is None for r in usage),
            "af_usage_usd": None,
            "human_recovery_interventions_during_trace": 0,
            "engineering_time_seconds": None,
            "cloud_host_dollars": None,
            "production_reconciliation_time": None,
        })
result = {"scope": "Observed subprocess wall times, including failed target invocations and verification. Not latency benchmark, billing total, model economics or production TCO. Engineering/review and runtime startup not included in subprocess sums; left unmeasured.", "rows": rows}
(root / "metrics.json").write_text(json.dumps(result, indent=2) + "\n")
print(json.dumps({"cases": len(rows), "af_continue_calls": sum(r["af_continue_calls"] for r in rows), "sigkills": sum(r["af_continue_sigkill"] for r in rows), "replay_calls": sum(r["validation_calls"] for r in rows)}))
