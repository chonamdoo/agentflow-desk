"""Stage C (confirmation) driver of C-skill (design §17 Stage C 1차 가설 개정·
Stage C 실행 규약): the sealed plan (private evals repo, `CSKILL_SEALED_ROOT`)
from `meta.json` only, three arms per task in a recorded random order, the
on arm complete at `run.done` (verify green ∧ two independent reviewer
approvals ∧ spec_check) after one harness `continue`, its cost including its
reviewers. Budget: job $900, run $8·45 min, stop at 90%, in-flight runs
reserve their cap; resumable from the results file.

usage: python3 stage_c.py <af binary> <out dir> --codex <codex CLI> [--claude <claude CLI>]
       [--codex-home DIR] [--workers N] [--seed S] [--job-cap USD] [--limit N] [--fixture]
       [--split sealed|dev] [--arms on,native,off] [--per-stratum N]

A smoke (`--split dev --arms on --per-stratum 2`) checks that on runs reach
`done` after a product change; it draws no verdict and spends no sealed task.

`--fixture` is the dry run: no model; each arm applies the task's reference
solution (the on arm through the af run, reviewers = the pinned CLIs).
"""

from __future__ import annotations

import argparse
import json
import os
import random
import sys
import threading
from concurrent.futures import ThreadPoolExecutor
from dataclasses import asdict
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))

from harness import budget, claude_host, corpus, oracle, runner  # noqa: E402
from stage_p import HOST_VERSION, MODEL, Reserving  # noqa: E402

SPLIT = "sealed"


def schedule(seed: str, arms_kept: tuple[str, ...] = runner.ARMS,
             per_stratum: int | None = None) -> list[tuple[str, str, str]]:
    """The run order; a smoke (`--per-stratum`) takes a seeded sample of each
    stratum and may keep only some arms (no verdict is drawn from it)."""
    entries = corpus.plan(SPLIT)
    if per_stratum is not None:
        kept = []
        for stratum in sorted({s for _, s in entries}):
            pool = [e for e in entries if e[1] == stratum]
            random.Random(f"{seed}:{stratum}").shuffle(pool)
            kept += sorted(pool[:per_stratum])
        entries = kept
    out = []
    for task, stratum in entries:
        arms = list(runner.ARMS)
        random.Random(f"{seed}:{task}:{stratum}").shuffle(arms)
        out += [(task, stratum, arm) for arm in arms if arm in arms_kept]
    return out


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("af", type=Path)
    ap.add_argument("out", type=Path)
    ap.add_argument("--claude", default="/opt/claude-code/bin/claude")
    ap.add_argument("--codex", required=True)
    ap.add_argument("--codex-home", default=str(Path.home() / ".codex"))
    ap.add_argument("--workers", type=int, default=3)
    ap.add_argument("--seed", default="stage-c-2026-10-29")
    ap.add_argument("--job-cap", type=float, default=900.0)
    ap.add_argument("--limit", type=int, default=None)
    ap.add_argument("--fixture", action="store_true")
    ap.add_argument("--split", choices=["sealed", "dev"], default="sealed")
    ap.add_argument("--arms", default=",".join(runner.ARMS))
    ap.add_argument("--per-stratum", type=int, default=None)
    a = ap.parse_args()
    global SPLIT
    SPLIT = a.split
    arms_kept = tuple(x for x in a.arms.split(",") if x in runner.ARMS)
    if SPLIT == "sealed" and not os.environ.get(oracle.SEALED_ENV):
        print(f"{oracle.SEALED_ENV} must name the sealed corpus root", file=sys.stderr)
        return 2
    runner.STAGE = runner.StageConfig(reviewers={"claude": a.claude, "codex": a.codex},
                                      spec_verifier="test cskill_gate", completion="done",
                                      env={"CODEX_HOME": a.codex_home})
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
    if a.fixture:
        host = runner.FixtureHost({"on": "reference", "native": "reference", "off": "reference"})
        pins = None
    else:
        host = claude_host.ClaudeHost(MODEL, run_cap_usd=8, wall_minutes=45, log_dir=a.out / "logs",
                                      extra_env=runner.STAGE.env)
        if host.version != HOST_VERSION:
            print(f"host {host.version} is not the pinned {HOST_VERSION}", file=sys.stderr)
            return 2
        pins = {"host": {"version": HOST_VERSION, "binary_sha256": claude_host.binary_sha256(host.binary)},
                "model": {"requested": MODEL}, "treatment_digest": None}
    plan_ = schedule(a.seed, arms_kept, a.per_stratum)
    todo = [e for e in plan_ if e not in done][: a.limit]
    (a.out / "plan.json").write_text(json.dumps({
        "seed": a.seed, "pins": pins, "schedule": plan_, "split": SPLIT,
        "sealed_root": os.environ.get(oracle.SEALED_ENV),
        "reviewers": {k: {"path": v, "sha256": claude_host.binary_sha256(v)} for k, v in runner.STAGE.reviewers.items()},
        "af_sha256": claude_host.binary_sha256(str(a.af))}, indent=1), encoding="utf-8")
    gate, sink_lock = Reserving(acc), threading.Lock()

    def one(entry):
        task, stratum, arm = entry
        for attempt in range(budget.MAX_PROVIDER_RETRIES + 1):
            if not gate.try_launch():
                # Never silent: a run the budget cannot reserve is named.
                print(f"skip {task} {stratum} {arm}: budget (in-flight runs reserve the run cap)", flush=True)
                return None
            result = None
            try:
                result = runner.run_one(host, task, stratum, arm, split=SPLIT, af_bin=a.af, pins=pins)
            except Exception as exc:  # noqa: BLE001 - a broken run is recorded, never silently dropped
                with sink_lock, (a.out / "errors.jsonl").open("a", encoding="utf-8") as sink:
                    sink.write(json.dumps({"task": task, "stratum": stratum, "arm": arm, "error": repr(exc)[:2000]}) + "\n")
                print(f"{task} {stratum} {arm}: error {exc!r}"[:300], flush=True)
                return None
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
