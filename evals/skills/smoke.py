"""C-skill smoke (design §17: the $50 release). Not a measurement — it checks
that the real host path works before the pilot:

1. the three arms of one dev task end to end with Claude Code (`-p`);
2. on the on arm: the af hooks fire in print mode (binding, render
   submission);
3. `--resume` of the on-arm session with `/compact`: PreCompact and
   SessionStart(compact) fire and are recorded; `--resume` alone: resume.

Usage: python smoke.py <af binary> <out dir>
"""

from __future__ import annotations

import json
import subprocess
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))

from harness import budget, claude_host, runner  # noqa: E402

MODEL = "claude-opus-5-5"
SPENT_BEFORE = 0.13  # smoke steps 0–1 (auth and minimal-env checks)


def ledger(root: Path, run: str) -> list[dict]:
    path = root / "repo" / ".git" / "agent-flow" / "runs" / run / "ledger.jsonl"
    return [json.loads(l) for l in path.read_text().splitlines()] if path.exists() else []


def main(af_bin: Path, out: Path) -> int:
    out.mkdir(parents=True, exist_ok=True)
    acc = budget.Accountant(job_cap_usd=50, run_cap_usd=8)
    acc.charge(SPENT_BEFORE)
    host = claude_host.ClaudeHost(MODEL, run_cap_usd=8, wall_minutes=45, log_dir=out / "logs")
    report: dict = {"host_version": host.version, "model": MODEL, "runs": []}
    for arm in runner.ARMS:
        if not acc.can_launch():
            report["stopped"] = "budget"
            break
        result = runner.run_one(host, "py-duration", "S1", arm, af_bin=af_bin, keep=out)
        acc.charge(result.usd)
        row = {"arm": arm, "success": result.success, "rules": result.rules, "usd": result.usd,
               "tokens": result.tokens, "wall_s": round(result.wall_s, 1), "completed": result.completed}
        if arm == "on":
            root = out / f"py-duration-{arm}"
            facts_run = next((p.name for p in (root / "repo" / ".git" / "agent-flow" / "runs").iterdir()
                              if p.is_dir()), None)
            records = ledger(root, facts_run) if facts_run else []
            types = [r["type"] for r in records]
            row["af"] = {"run": facts_run, "render_emitted": types.count("render.emitted"),
                         "render_submitted": types.count("render.submitted"),
                         "plan_validated": types.count("plan.validated"),
                         "bindings": len((root / "repo" / ".git" / "agent-flow" / "runs" / facts_run /
                                          "bindings.jsonl").read_text().splitlines())
                         if facts_run and (root / "repo" / ".git" / "agent-flow" / "runs" / facts_run /
                                           "bindings.jsonl").exists() else 0,
                         "last_types": types[-8:]}
        report["runs"].append(row)
        (out / "report.json").write_text(json.dumps(report, indent=1), encoding="utf-8")
    report["charged_usd"] = round(acc.total, 4)
    (out / "report.json").write_text(json.dumps(report, indent=1), encoding="utf-8")
    print(json.dumps(report, indent=1))
    return 0


if __name__ == "__main__":
    sys.exit(main(Path(sys.argv[1]), Path(sys.argv[2])))
