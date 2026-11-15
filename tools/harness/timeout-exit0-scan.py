#!/usr/bin/python3 -I
"""Count managed attempts a time limit stopped whose `worker.exited` still says `completed`.

Proposal docs/design/proposals/managed-timeout-exit0.md §5. For the coordinator, on private ledgers:

    python3 -I tools/harness/timeout-exit0-scan.py <git-common>/agent-flow/runs
    python3 -I tools/harness/timeout-exit0-scan.py /path/a/ledger.jsonl /path/b/ledger.jsonl

Arguments are ledger files or directories (searched recursively for `ledger.jsonl`). Records are matched by
`(task, attempt)`, in any order (the pre-A′ order `managed.stopped` → `worker.exited` and the A′ order
`worker.exited` → `managed.stopped` both count).

The same ledger is counted once however it is named: files are de-duplicated by `(st_dev, st_ino)` of the file the path
resolves to (symlinks followed, so the same file given twice, via a directory and a file, via a symlink, or as a hard
link all count once; the first spelling wins). A directory argument whose only ledgers were already seen is not an error.

Torn and unreadable. The store writes every record newline-terminated, so a ledger's final bytes after the last `\n` can
only be a torn write: a NON-EMPTY tail without a final newline is ignored (never parsed, whether or not it would parse
as a JSON object) and counted in `torn`. Every newline-terminated line must be a JSON object with envelope fields of
the right types, wherever it is (also the last one): a terminated line that fails to parse is an unreadable ledger. A
ledger with no complete record (0 bytes, or only a torn fragment) is unreadable too.

Output (stdout): one JSON line per ledger with at least one hit — `{"index", "run", "hits", "with_provider_error",
"candidate_after_hit"}` — then one totals line. It never prints a path, a payload value, a task id or any other
ledger content: only counts and the run id. The run id is the `run` field the ledger's own records carry (never
derived from the path); it is null when the records disagree, when one lacks it, or when it is not a plain id
(a string of at most 64 characters from `A-Za-z0-9._-`).

- `hits`: attempts with a `managed.stopped{timed_out: true}` and a `worker.exited{cause: completed}`.
- `with_provider_error`: hits where a reset may have happened: the attempt also has a worker `provider.error`
  of a NON-consuming category (a consuming category — `context_limit`, `max_output_tokens`, `invalid_output`, see
  `af-core` `taxonomy.rs` `consumes_attempt` — never opens the provider-error counter a `completed` resets).
- `candidate_after_hit`: hits whose attempt also has `managed.applied` or `task.published` (expected 0: both
  collectors refuse a timed-out stop; a non-zero value is a second, more serious defect).
- totals also give `ledgers`, `ledgers_with_hits`, `timed_out_stops` (all attempts with `timed_out: true`) and
  `unreadable` (ledgers or paths that could not be read, walked or parsed, a record whose `type`, `task` or `attempt`
  has the wrong type, a `managed.stopped` or `worker.exited` record whose payload is not an object, a ledger without a complete record, a newline-terminated line that is not a JSON object, and a
  directory argument that holds no ledger; an unterminated last fragment is tolerated and counted in `torn`). Any
  unexpected failure prints `status: "error"` too.

Exit 0: no hit; 1: at least one hit; 2: no ledger found, or any unreadable ledger/path, or an unexpected failure.
Error output never carries ledger content.
"""
from __future__ import annotations

import json
import os
import re
import sys

# `af-core` `taxonomy.rs` `ProviderCategory::consumes_attempt`: these end the attempt as `task.failed`, so they never
# leave the provider-error counter a `completed` would reset.
CONSUMING = frozenset({"context_limit", "max_output_tokens", "invalid_output"})
RUN_ID = re.compile(r"[A-Za-z0-9._-]{1,64}")
COUNTS = ("hits", "with_provider_error", "candidate_after_hit", "timed_out_stops")


def ledgers(args: list[str]) -> tuple[list[str], int]:
    """The ledger files named by `args`, each file once, and how many arguments or directories could not be used."""
    found: list[str] = []
    seen: set[tuple[int, int]] = set()
    bad = 0

    def take(path: str) -> bool:
        """Record `path` unless the same file was already taken; False when it cannot even be examined."""
        nonlocal bad
        try:
            info = os.stat(path)
        except OSError:
            bad += 1
            return False
        key = (info.st_dev, info.st_ino)
        if key not in seen:
            seen.add(key)
            found.append(path)
        return True

    for arg in args:
        if os.path.isfile(arg):
            take(arg)
        elif os.path.isdir(arg):
            walk_errors: list[bool] = []
            matched = 0
            for root, dirs, files in os.walk(arg, onerror=lambda _e: walk_errors.append(True)):
                dirs.sort()
                if "ledger.jsonl" in files:
                    matched += 1 if take(os.path.join(root, "ledger.jsonl")) else 0
            bad += len(walk_errors)
            if not matched and not walk_errors:
                bad += 1  # a directory argument that holds no ledger (a failed listing is already counted above)
        else:
            bad += 1
    return found, bad


def valid(record: dict) -> bool:
    """Envelope fields of the types the ledger writes: `type` str, `task` str or absent, `attempt` int or absent."""
    attempt = record.get("attempt")
    return (isinstance(record.get("type"), str)
            and (record.get("task") is None or isinstance(record.get("task"), str))
            and (attempt is None or (isinstance(attempt, int) and not isinstance(attempt, bool))))


def scan(path: str) -> tuple[dict, int, str | None] | None:
    """Per-ledger counts, whether an unterminated tail was ignored and the run id the records agree on; None when
    unreadable (any failure, including a parse that overflows the stack, and a ledger with no complete record)."""
    try:
        return _scan(path)
    except Exception:  # noqa: BLE001 — RecursionError, MemoryError, OSError, anything: unreadable, no detail
        return None


def _scan(path: str) -> tuple[dict, int, str | None] | None:
    timed_out: set[tuple] = set()
    completed: set[tuple] = set()
    errors: set[tuple] = set()
    candidates: set[tuple] = set()
    runs: set = set()
    torn = 0
    with open(path, "rb") as f:
        lines = f.read().split(b"\n")
    # The part after the last newline is empty for a newline-terminated ledger; otherwise it is an unterminated tail:
    # the store never writes one on purpose, so it is a torn write, ignored (even if it would parse) and counted.
    if lines.pop():
        torn = 1
    if not lines:
        return None  # no complete record: an empty ledger, or only a torn fragment
    for raw in lines:
        try:
            record = json.loads(raw)
        except (RecursionError, ValueError):
            return None  # a newline-terminated line that is not JSON is damage, wherever it is
        if not isinstance(record, dict) or not valid(record):
            return None
        run = record.get("run")
        runs.add(run if isinstance(run, str) else None)
        kind = record["type"]
        payload = record.get("payload") if isinstance(record.get("payload"), dict) else {}
        key = (record.get("task"), record.get("attempt"))
        if kind in ("managed.stopped", "worker.exited") and not isinstance(record.get("payload"), dict):
            return None  # the two record types the scan judges must carry an object payload, else the ledger is damaged
        if kind == "managed.stopped":
            if payload.get("timed_out") is True:
                timed_out.add(key)
        elif kind == "worker.exited" and payload.get("cause") == "completed":
            completed.add(key)
        elif (kind == "provider.error" and payload.get("kind") == "worker"
              and payload.get("category") not in CONSUMING):
            errors.add(key)
        elif kind in ("managed.applied", "task.published"):
            candidates.add(key)
    hits = timed_out & completed
    run_id = next(iter(runs)) if len(runs) == 1 else None
    if run_id is not None and not RUN_ID.fullmatch(run_id):
        run_id = None
    return {
        "hits": len(hits),
        "with_provider_error": len(hits & errors),
        "candidate_after_hit": len(hits & candidates),
        "timed_out_stops": len(timed_out),
    }, torn, run_id


def run(argv: list[str]) -> int:
    if not argv:
        print("usage: timeout-exit0-scan.py <ledger.jsonl|dir>...", file=sys.stderr)
        return 2
    files, bad_paths = ledgers(argv)
    totals = {"ledgers": 0, "ledgers_with_hits": 0, "hits": 0, "with_provider_error": 0,
              "candidate_after_hit": 0, "timed_out_stops": 0, "unreadable": bad_paths, "torn": 0}
    for index, path in enumerate(files):
        result = scan(path)
        if result is None:
            totals["unreadable"] += 1
            continue
        counts, torn, run_id = result
        totals["ledgers"] += 1
        totals["torn"] += torn
        for key in COUNTS:
            totals[key] += counts[key]
        if counts["hits"]:
            totals["ledgers_with_hits"] += 1
            print(json.dumps({"index": index, "run": run_id, "hits": counts["hits"],
                              "with_provider_error": counts["with_provider_error"],
                              "candidate_after_hit": counts["candidate_after_hit"]}))
    status = "hits" if totals["hits"] else "clean"
    if totals["unreadable"] or not totals["ledgers"]:
        status = "error"
    print(json.dumps({"totals": totals, "status": status}))
    if status == "error":
        return 2
    return 1 if totals["hits"] else 0


def main(argv: list[str]) -> int:
    try:
        return run(argv)
    except Exception:  # noqa: BLE001 — never a traceback (it could carry ledger content), never exit 1
        print(json.dumps({"totals": None, "status": "error"}))
        return 2


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
