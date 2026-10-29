"""On-arm cost re-measurement after the 2026-10-29 fixes (design §17 Stage C
전 개정 (2)): S1 dev tasks, on and native, one run each — cost and turns
only, never a claim.

usage: python3 cost_probe.py <af binary> <out dir> [--workers 2]
"""

from __future__ import annotations

import argparse
import json
import sys
from concurrent.futures import ThreadPoolExecutor
from dataclasses import asdict
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))

from harness import claude_host, corpus, runner  # noqa: E402


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("af", type=Path)
    ap.add_argument("out", type=Path)
    ap.add_argument("--workers", type=int, default=2)
    a = ap.parse_args()
    a.out.mkdir(parents=True, exist_ok=True)
    host = claude_host.ClaudeHost("claude-opus-5-5", run_cap_usd=8, wall_minutes=45, log_dir=a.out / "logs")
    plan = [(t, arm) for t, s in corpus.plan() if s == "S1" for arm in ("on", "native")]
    sink = (a.out / "results.jsonl").open("a", encoding="utf-8")

    def go(entry):
        task, arm = entry
        r = runner.run_one(host, task, "S1", arm, af_bin=a.af)
        sink.write(json.dumps(asdict(r), sort_keys=True) + "\n")
        sink.flush()
        print(task, arm, r.usd, r.tokens, r.extra.get("turns"), r.completed, flush=True)

    with ThreadPoolExecutor(max_workers=a.workers) as pool:
        list(pool.map(go, plan))
    return 0


if __name__ == "__main__":
    sys.exit(main())
