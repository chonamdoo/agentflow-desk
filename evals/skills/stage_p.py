"""Stage P (pilot) driver of C-skill (design §17 C-skill 2단계·Stage P 실행
규약): the dev plan from `meta.json` only, arms in a per-task random order
(seed recorded), the pointer arm on S2 only, every run under the budget
accountant (job $400, run $8·45 min, stop at 90%, in-flight runs reserve
their cap), resumable from the results file. Pilot output is for
estimating discordance, cost and reach failures — never for a claim.

usage: python3 stage_p.py <af binary> <out dir> [--workers N] [--seed S] [--job-cap USD] [--limit N]
"""

from __future__ import annotations

import argparse
import json
import random
import sys
import threading
from concurrent.futures import ThreadPoolExecutor
from dataclasses import asdict
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))

from harness import budget, claude_host, corpus, runner  # noqa: E402

MODEL = "claude-opus-5-5"
HOST_VERSION = "2.1.314"


class Reserving:
    """The accountant with in-flight reservations: a launch reserves the run
    cap, so parallel runs can never jointly pass the stop rule."""

    def __init__(self, acc: budget.Accountant):
        self.acc, self.lock, self.inflight = acc, threading.Lock(), 0

    def try_launch(self) -> bool:
        with self.lock:
            pending = self.acc.total + self.inflight * self.acc.run_cap_usd
            if pending < budget.STOP_FRACTION * self.acc.job_cap_usd \
                    and pending + self.acc.run_cap_usd <= self.acc.job_cap_usd:
                self.inflight += 1
                return True
            return False

    def settle(self, usd: float | None) -> None:
        with self.lock:
            self.inflight -= 1
            self.acc.charge(usd)


def schedule(seed: str) -> list[tuple[str, str, str]]:
    out = []
    for task, stratum in corpus.plan():
        arms = list(runner.ARMS) + (["pointer"] if stratum == "S2" else [])
        random.Random(f"{seed}:{task}:{stratum}").shuffle(arms)
        out += [(task, stratum, arm) for arm in arms]
    return out


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("af", type=Path)
    ap.add_argument("out", type=Path)
    ap.add_argument("--workers", type=int, default=3)
    ap.add_argument("--seed", default="stage-p-2026-10-29")
    ap.add_argument("--job-cap", type=float, default=400.0)
    ap.add_argument("--limit", type=int, default=None)
    a = ap.parse_args()
    a.out.mkdir(parents=True, exist_ok=True)
    results_path = a.out / "results.jsonl"
    done = set()
    acc = budget.Accountant(job_cap_usd=a.job_cap, run_cap_usd=8)
    if results_path.exists():
        for line in results_path.read_text(encoding="utf-8").splitlines():
            r = json.loads(line)
            acc.charge(r["usd"])  # every attempt's spend, provider errors included
            if not r.get("extra", {}).get("provider_error"):
                done.add((r["task"], r["stratum"], r["arm"]))
    host = claude_host.ClaudeHost(MODEL, run_cap_usd=8, wall_minutes=45, log_dir=a.out / "logs")
    if host.version != HOST_VERSION:
        print(f"host {host.version} is not the pinned {HOST_VERSION}", file=sys.stderr)
        return 2
    pins = {"host": {"version": HOST_VERSION, "binary_sha256": claude_host.binary_sha256(host.binary)},
            "model": {"requested": MODEL}, "treatment_digest": None}
    todo = [e for e in schedule(a.seed) if e not in done][: a.limit]
    (a.out / "plan.json").write_text(json.dumps({"seed": a.seed, "pins": pins, "schedule": schedule(a.seed)},
                                                indent=1), encoding="utf-8")
    gate, sink_lock = Reserving(acc), threading.Lock()

    def one(entry):
        """Every attempt reserves budget, and every attempt's line (provider
        errors included) is written, so a resume re-charges all spend
        (Codex review P1·P2); a provider-failed attempt is retried at most
        twice and never counted as the entry's result."""
        task, stratum, arm = entry
        for attempt in range(budget.MAX_PROVIDER_RETRIES + 1):
            if not gate.try_launch():
                return None
            result = None
            try:
                result = runner.run_one(host, task, stratum, arm, af_bin=a.af, pins=pins)
            finally:
                gate.settle(result.usd if result is not None else None)
            row = {**asdict(result), "attempt": attempt}
            with sink_lock, results_path.open("a", encoding="utf-8") as sink:
                sink.write(json.dumps(row, sort_keys=True) + "\n")
            print(f"{task} {stratum} {arm}#{attempt}: success={result.success} rules={sum(result.rules.values())}/"
                  f"{len(result.rules)} completed={result.completed} usd={result.usd} total={acc.total:.2f}",
                  flush=True)
            if not result.extra.get("provider_error"):
                return result
        return None

    with ThreadPoolExecutor(max_workers=a.workers) as pool:
        list(pool.map(one, todo))
    print(json.dumps({"charged_usd": round(acc.total, 2), "runs": len(done) + len(todo)}))
    return 0


if __name__ == "__main__":
    sys.exit(main())
