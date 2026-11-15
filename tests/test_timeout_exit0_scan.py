"""`tools/harness/timeout-exit0-scan.py` (proposal `docs/design/proposals/managed-timeout-exit0.md` §5): pure Python,
no `af` binary. The scanner runs as a subprocess (`python3 -I`) over synthetic ledgers built here.

What is pinned: attempts are matched in any record order (the A′ order and the pre-A′ order); only an UNTERMINATED
tail (no final newline; parseable or not) is tolerated as torn, while a newline-terminated line that is not a JSON
object (wherever it is), an empty ledger, a ledger holding only a torn fragment, an envelope field of the wrong type, a
directory without a ledger and any unexpected failure give status `error` and exit 2, never exit 1; the same ledger
named twice (same file twice, directory plus file, symlink, hard link) is counted once; the output never carries a path, a task id or a
payload value (distinctive marker strings in the synthetic ledgers must not appear); the run id is the records' own
`run` field, null when they disagree or lack it; only a NON-consuming provider-error category counts as a possible
counter reset. Exit codes: 0 no hit, 1 a hit, 2 error.
"""
from __future__ import annotations

import importlib.util
import json
import subprocess
import sys
from pathlib import Path

import pytest

SCAN = Path(__file__).resolve().parent.parent / "tools" / "harness" / "timeout-exit0-scan.py"

# Distinctive strings that must never reach the output.
TASK_MARK = "taskmarkerzq7"
PAYLOAD_MARK = "payloadmarkerzq7"
DIR_MARK = "dirmarkerzq7"
MARKS = (TASK_MARK, PAYLOAD_MARK, DIR_MARK)


def rec(seq: int, kind: str, payload: dict | None = None, *, task=TASK_MARK, attempt=1, run="run-A", **extra) -> dict:
    record = {"seq": seq, "type": kind, "run": run, "actor": "controller", "payload": payload or {}}
    if task is not None:
        record["task"] = task
    if attempt is not None:
        record["attempt"] = attempt
    record.update(extra)
    return record


def stopped(seq: int, timed_out: bool = True, **kw) -> dict:
    return rec(seq, "managed.stopped", {"timed_out": timed_out, "exit_code": 0, "note": PAYLOAD_MARK}, **kw)


def exited(seq: int, cause: str = "completed", **kw) -> dict:
    return rec(seq, "worker.exited", {"exit_code": 0, "cause": cause, "note": PAYLOAD_MARK}, **kw)


def provider_error(seq: int, category: str | None = "overloaded", kind: str = "worker", **kw) -> dict:
    payload = {"kind": kind, "note": PAYLOAD_MARK}
    if category is not None:
        payload["category"] = category
    return rec(seq, "provider.error", payload, **kw)


def write(path: Path, records: list[dict], tail: bytes = b"") -> Path:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_bytes(b"".join(json.dumps(r).encode() + b"\n" for r in records) + tail)
    return path


def scan(*args) -> tuple[int, list[dict], str]:
    """Exit code, the parsed stdout lines and the stderr text."""
    done = subprocess.run([sys.executable, "-I", str(SCAN), *map(str, args)], capture_output=True, text=True,
                          timeout=60, check=False)
    lines = [json.loads(line) for line in done.stdout.splitlines()]
    return done.returncode, lines, done.stderr


def totals(lines: list[dict]) -> dict:
    return lines[-1]["totals"]


def status(lines: list[dict]) -> str:
    return lines[-1]["status"]


def raw_scan(*args) -> subprocess.CompletedProcess[str]:
    return subprocess.run([sys.executable, "-I", str(SCAN), *map(str, args)], capture_output=True, text=True,
                          timeout=60, check=False)


# --- order independence ------------------------------------------------------------------------------------

@pytest.mark.parametrize("order", ["a_prime", "pre_a_prime"])
def test_a_hit_is_found_in_either_record_order(tmp_path: Path, order: str):
    pair = [exited(2), stopped(3)] if order == "a_prime" else [stopped(2), exited(3)]
    ledger = write(tmp_path / "ledger.jsonl", [rec(1, "worker.started"), *pair])
    code, lines, _ = scan(ledger)
    assert code == 1 and status(lines) == "hits", (code, status(lines))
    assert totals(lines)["hits"] == 1 and totals(lines)["timed_out_stops"] == 1
    assert lines[0]["hits"] == 1 and lines[0]["index"] == 0


def test_records_are_matched_by_task_and_attempt_not_by_adjacency(tmp_path: Path):
    ledger = write(tmp_path / "ledger.jsonl", [
        stopped(1, task="t1", attempt=1), exited(2, task="t2", attempt=1),   # different task
        stopped(3, task="t1", attempt=2), exited(4, task="t1", attempt=3),   # different attempt
        stopped(5, task=None, attempt=None), exited(6, task=None, attempt=None),  # single path: no task, no attempt
    ])
    code, lines, _ = scan(ledger)
    assert code == 1 and totals(lines)["hits"] == 1 and totals(lines)["timed_out_stops"] == 3, totals(lines)


# --- exit codes --------------------------------------------------------------------------------------------

def test_exit_0_when_no_attempt_is_both_timed_out_and_completed(tmp_path: Path):
    ledger = write(tmp_path / "ledger.jsonl", [
        stopped(1, timed_out=False, attempt=1), exited(2, attempt=1),            # completed, not timed out
        exited(3, cause="unknown", attempt=2), stopped(4, attempt=2),            # timed out, not completed (the fix)
    ])
    code, lines, _ = scan(ledger)
    assert code == 0 and status(lines) == "clean", (code, status(lines))
    assert totals(lines)["hits"] == 0 and totals(lines)["timed_out_stops"] == 1 and len(lines) == 1


def test_exit_1_only_for_a_hit_and_2_for_an_error_even_with_a_hit_elsewhere(tmp_path: Path):
    hit = write(tmp_path / "hit" / "ledger.jsonl", [exited(1), stopped(2)])
    bad = tmp_path / "bad" / "ledger.jsonl"
    bad.parent.mkdir()
    bad.write_bytes(b"not json\n" + json.dumps(rec(2, "x")).encode() + b"\n")
    assert scan(hit)[0] == 1
    code, lines, _ = scan(hit, bad)
    assert code == 2 and status(lines) == "error" and totals(lines)["hits"] == 1 and totals(lines)["unreadable"] == 1


def test_no_arguments_is_exit_2(tmp_path: Path):
    done = raw_scan()
    assert done.returncode == 2 and done.stdout == ""


# --- torn, unreadable, malformed ---------------------------------------------------------------------------

def test_a_torn_last_line_is_tolerated_and_counted(tmp_path: Path):
    ledger = write(tmp_path / "ledger.jsonl", [exited(1), stopped(2)], tail=b'{"seq": 3, "type": "worker.sta')
    code, lines, _ = scan(ledger)
    assert code == 1 and totals(lines)["hits"] == 1 and totals(lines)["torn"] == 1 and totals(lines)["unreadable"] == 0
    clean = write(tmp_path / "clean" / "ledger.jsonl", [exited(1)], tail=b'{"seq": 2, ')
    code, lines, _ = scan(clean)
    assert code == 0 and status(lines) == "clean" and totals(lines)["torn"] == 1


def test_an_unterminated_unparseable_tail_is_torn_and_the_exit_follows_the_hits(tmp_path: Path):
    # (This is the old torn rule's case; it is unchanged: the tail has no final newline.)
    for tail in (b'{"seq": 3, "type": "worker.sta', b"not-json", b"{", b"\xff\xfe"):
        hit = write(tmp_path / "hit" / "ledger.jsonl", [exited(1), stopped(2)], tail=tail)
        code, lines, _ = scan(hit)
        assert code == 1 and totals(lines)["hits"] == 1 and totals(lines)["torn"] == 1 and totals(lines)["unreadable"] == 0
        clean = write(tmp_path / "clean" / "ledger.jsonl", [exited(1)], tail=tail)
        code, lines, _ = scan(clean)
        assert code == 0 and status(lines) == "clean" and totals(lines)["torn"] == 1 and totals(lines)["ledgers"] == 1


def test_an_unterminated_tail_that_parses_is_torn_too_and_ignored(tmp_path: Path):
    # The store writes every record newline-terminated: a parseable tail without the final newline is still torn, so
    # its content (here the `managed.stopped` that would complete the hit) is NOT counted.
    tail = json.dumps(stopped(2)).encode()
    ledger = write(tmp_path / "ledger.jsonl", [exited(1)], tail=tail)
    code, lines, _ = scan(ledger)
    assert code == 0 and status(lines) == "clean", (code, status(lines))
    assert totals(lines)["torn"] == 1 and totals(lines)["hits"] == 0 and totals(lines)["timed_out_stops"] == 0
    # The same record newline-terminated is counted.
    code, lines, _ = scan(write(tmp_path / "terminated" / "ledger.jsonl", [exited(1), stopped(2)]))
    assert code == 1 and totals(lines)["torn"] == 0 and totals(lines)["hits"] == 1


@pytest.mark.parametrize("damage", [b"not-json\n", b"{\n", b"\xff\n", b"\n", b"[1]\n", b"7\n"])
def test_a_terminated_last_line_that_is_not_a_json_object_is_unreadable_exit_2(tmp_path: Path, damage: bytes):
    path = tmp_path / "ledger.jsonl"
    path.write_bytes(json.dumps(exited(1)).encode() + b"\n" + json.dumps(stopped(2)).encode() + b"\n" + damage)
    code, lines, _ = scan(path)
    assert code == 2 and status(lines) == "error", (code, status(lines))
    assert totals(lines)["unreadable"] == 1 and totals(lines)["ledgers"] == 0 and totals(lines)["torn"] == 0


def test_a_terminated_corrupt_last_line_is_unreadable_even_before_a_torn_tail(tmp_path: Path):
    path = tmp_path / "ledger.jsonl"
    path.write_bytes(json.dumps(exited(1)).encode() + b"\nnot-json\n" + b'{"seq": 3, "type": "worker.sta')
    code, lines, _ = scan(path)
    assert code == 2 and totals(lines)["unreadable"] == 1 and totals(lines)["ledgers"] == 0


@pytest.mark.parametrize("content", [b"", b'{"seq": 1, "type": "worker.sta', b"{}", json.dumps(exited(1)).encode()])
def test_a_ledger_without_a_complete_record_is_unreadable_exit_2(tmp_path: Path, content: bytes):
    # 0 bytes, or only a torn (unterminated) fragment — also one that would parse as a record.
    path = tmp_path / "ledger.jsonl"
    path.write_bytes(content)
    code, lines, _ = scan(path)
    assert code == 2 and status(lines) == "error", (code, status(lines))
    assert totals(lines)["unreadable"] == 1 and totals(lines)["ledgers"] == 0 and totals(lines)["hits"] == 0


def test_an_empty_ledger_does_not_hide_behind_a_good_one(tmp_path: Path):
    good = write(tmp_path / "good" / "ledger.jsonl", [exited(1), stopped(2)])
    empty = tmp_path / "empty" / "ledger.jsonl"
    empty.parent.mkdir()
    empty.write_bytes(b"")
    code, lines, _ = scan(tmp_path)
    assert code == 2 and totals(lines)["ledgers"] == 1 and totals(lines)["unreadable"] == 1 and totals(lines)["hits"] == 1
    assert scan(good)[0] == 1


@pytest.mark.parametrize("damage", [b"{not json}\n", b"\xff\xfe\n", b"\n", b"[1, 2]\n", b'"text"\n'])
def test_a_damaged_line_before_the_last_is_an_unreadable_ledger_exit_2(tmp_path: Path, damage: bytes):
    path = tmp_path / "ledger.jsonl"
    path.write_bytes(json.dumps(exited(1)).encode() + b"\n" + damage + json.dumps(stopped(3)).encode() + b"\n")
    code, lines, _ = scan(path)
    assert code == 2 and status(lines) == "error", (code, status(lines))
    assert totals(lines)["unreadable"] == 1 and totals(lines)["ledgers"] == 0 and totals(lines)["hits"] == 0


def test_a_non_object_last_line_is_unreadable_not_torn(tmp_path: Path):
    path = tmp_path / "ledger.jsonl"
    path.write_bytes(json.dumps(exited(1)).encode() + b"\n[1]\n")
    code, lines, _ = scan(path)
    assert code == 2 and totals(lines)["unreadable"] == 1 and totals(lines)["torn"] == 0


def test_a_ledger_that_cannot_be_opened_is_exit_2(tmp_path: Path):
    path = tmp_path / "ledger.jsonl"
    path.mkdir()  # an argument that is a directory named ledger.jsonl holds no ledger file
    code, lines, _ = scan(path)
    assert code == 2 and status(lines) == "error"
    code, lines, _ = scan(tmp_path / "missing.jsonl")
    assert code == 2 and totals(lines)["unreadable"] == 1


def test_a_deeply_nested_line_is_unreadable_not_a_crash(tmp_path: Path):
    path = tmp_path / "ledger.jsonl"
    path.write_bytes(b"[" * 200000 + b"]" * 200000 + b"\n" + json.dumps(exited(2)).encode() + b"\n")
    done = raw_scan(path)
    assert done.returncode == 2, done.returncode
    assert json.loads(done.stdout.splitlines()[-1])["status"] == "error"
    assert "Traceback" not in done.stderr and "Traceback" not in done.stdout


@pytest.mark.parametrize("field,value", [
    ("task", 7), ("task", ["t1"]), ("task", {"id": "t1"}), ("task", True),
    ("attempt", "1"), ("attempt", True), ("attempt", 1.5), ("attempt", [1]),
    ("type", 5), ("type", None),
])
def test_an_envelope_field_of_the_wrong_type_is_an_unreadable_ledger_exit_2(tmp_path: Path, field: str, value):
    broken = exited(2)
    broken[field] = value
    ledger = write(tmp_path / "ledger.jsonl", [stopped(1), broken])
    code, lines, _ = scan(ledger)
    assert code == 2 and status(lines) == "error", (code, status(lines))
    assert totals(lines)["unreadable"] == 1 and totals(lines)["hits"] == 0


def test_a_null_task_or_attempt_is_valid(tmp_path: Path):
    a, b = stopped(1, task=None, attempt=None), exited(2, task=None, attempt=None)
    a["task"] = b["task"] = a["attempt"] = b["attempt"] = None
    code, lines, _ = scan(write(tmp_path / "ledger.jsonl", [a, b]))
    assert code == 1 and totals(lines)["hits"] == 1


# --- directories -------------------------------------------------------------------------------------------

def test_a_directory_is_searched_recursively_for_ledgers(tmp_path: Path):
    write(tmp_path / "runs" / "one" / "ledger.jsonl", [exited(1), stopped(2)])
    write(tmp_path / "runs" / "two" / "ledger.jsonl", [exited(1)])
    write(tmp_path / "runs" / "two" / "other.jsonl", [exited(1), stopped(2)])  # not named ledger.jsonl
    code, lines, _ = scan(tmp_path / "runs")
    assert code == 1 and totals(lines)["ledgers"] == 2 and totals(lines)["hits"] == 1 and totals(lines)["ledgers_with_hits"] == 1


# --- the same ledger named more than once -------------------------------------------------------------------

def test_the_same_ledger_given_twice_is_counted_once(tmp_path: Path):
    ledger = write(tmp_path / "ledger.jsonl", [exited(1), stopped(2)])
    code, lines, _ = scan(ledger, ledger)
    assert code == 1 and totals(lines)["ledgers"] == 1 and totals(lines)["hits"] == 1
    assert totals(lines)["timed_out_stops"] == 1 and totals(lines)["ledgers_with_hits"] == 1 and len(lines) == 2
    # Another spelling of the same path.
    code, lines, _ = scan(ledger, tmp_path / "." / "ledger.jsonl", str(tmp_path) + "//ledger.jsonl")
    assert totals(lines)["ledgers"] == 1 and totals(lines)["hits"] == 1


def test_a_directory_and_the_ledger_file_inside_it_count_once(tmp_path: Path):
    ledger = write(tmp_path / "runs" / "one" / "ledger.jsonl", [exited(1), stopped(2)])
    for args in ((tmp_path / "runs", ledger), (ledger, tmp_path / "runs"), (tmp_path / "runs", tmp_path / "runs" / "one")):
        code, lines, _ = scan(*args)
        assert code == 1 and totals(lines)["ledgers"] == 1 and totals(lines)["hits"] == 1, args
        assert totals(lines)["unreadable"] == 0, "a directory whose only ledger was already seen is not an error"


def test_a_symlink_to_a_ledger_and_a_symlinked_directory_count_once(tmp_path: Path):
    ledger = write(tmp_path / "real" / "ledger.jsonl", [exited(1), stopped(2)])
    link = tmp_path / "link.jsonl"
    link.symlink_to(ledger)
    code, lines, _ = scan(ledger, link)
    assert code == 1 and totals(lines)["ledgers"] == 1 and totals(lines)["hits"] == 1
    linked_dir = tmp_path / "linked-dir"
    linked_dir.symlink_to(tmp_path / "real", target_is_directory=True)
    code, lines, _ = scan(tmp_path / "real", linked_dir, link)
    assert code == 1 and totals(lines)["ledgers"] == 1 and totals(lines)["hits"] == 1 and totals(lines)["unreadable"] == 0
    # A hard link is the same file too.
    hard = tmp_path / "hard.jsonl"
    hard.hardlink_to(ledger)
    code, lines, _ = scan(ledger, hard)
    assert totals(lines)["ledgers"] == 1 and totals(lines)["hits"] == 1


def test_different_ledgers_with_the_same_content_are_both_counted(tmp_path: Path):
    a = write(tmp_path / "a" / "ledger.jsonl", [exited(1), stopped(2)])
    b = write(tmp_path / "b" / "ledger.jsonl", [exited(1), stopped(2)])  # a copy, not the same file
    code, lines, _ = scan(a, b, a)
    assert code == 1 and totals(lines)["ledgers"] == 2 and totals(lines)["hits"] == 2


def test_an_unreadable_ledger_given_twice_is_one_unreadable(tmp_path: Path):
    bad = tmp_path / "bad.jsonl"
    bad.write_bytes(b"not-json\n")
    code, lines, _ = scan(bad, bad)
    assert code == 2 and totals(lines)["unreadable"] == 1 and totals(lines)["ledgers"] == 0


def test_a_directory_without_a_ledger_is_exit_2(tmp_path: Path):
    (tmp_path / "empty" / "sub").mkdir(parents=True)
    (tmp_path / "empty" / "sub" / "notes.txt").write_text("x")
    code, lines, _ = scan(tmp_path / "empty")
    assert code == 2 and status(lines) == "error" and totals(lines)["ledgers"] == 0 and totals(lines)["unreadable"] == 1
    # One good directory does not hide a second one that holds nothing.
    write(tmp_path / "good" / "ledger.jsonl", [exited(1)])
    code, lines, _ = scan(tmp_path / "good", tmp_path / "empty")
    assert code == 2 and totals(lines)["ledgers"] == 1 and totals(lines)["unreadable"] == 1


def _load_scanner():
    spec = importlib.util.spec_from_file_location("timeout_exit0_scan_under_test", SCAN)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def test_a_walk_error_counts_as_unreadable(tmp_path: Path, monkeypatch):
    module = _load_scanner()
    write(tmp_path / "runs" / "ledger.jsonl", [exited(1)])

    def walk(top, onerror=None, **_):
        onerror(PermissionError("unlistable"))   # a subdirectory the walk could not list
        yield str(top), [], ["ledger.jsonl"]

    monkeypatch.setattr(module.os, "walk", walk)
    found, bad = module.ledgers([str(tmp_path / "runs")])
    assert len(found) == 1 and bad == 1


def test_a_failed_top_level_listing_is_one_unreadable_not_two(tmp_path: Path, monkeypatch):
    module = _load_scanner()
    (tmp_path / "runs").mkdir()

    def walk(top, onerror=None, **_):
        onerror(PermissionError("unlistable"))   # the top-level directory itself cannot be listed: nothing is yielded
        return iter(())

    monkeypatch.setattr(module.os, "walk", walk)
    found, bad = module.ledgers([str(tmp_path / "runs")])
    assert found == [] and bad == 1


@pytest.mark.parametrize("kind", ["managed.stopped", "worker.exited"])
@pytest.mark.parametrize("payload", [None, [], "text", 7, True])
def test_a_judged_record_without_an_object_payload_is_an_unreadable_ledger_exit_2(tmp_path: Path, kind, payload):
    record = rec(2, kind)
    if payload is None:
        del record["payload"]
    else:
        record["payload"] = payload
    path = write(tmp_path / "ledger.jsonl", [stopped(1), exited(3), record])
    code, lines, _ = scan(path)
    assert code == 2 and status(lines) == "error"
    assert totals(lines)["ledgers"] == 0 and totals(lines)["unreadable"] == 1


def test_other_record_types_may_have_any_payload(tmp_path: Path):
    path = write(tmp_path / "ledger.jsonl", [rec(1, "task.published", "free text"), exited(2)])
    code, lines, _ = scan(path)
    assert code == 0 and totals(lines)["ledgers"] == 1


def test_an_unexpected_failure_is_status_error_exit_2_with_no_detail(monkeypatch, capsys):
    module = _load_scanner()

    def boom(_argv):
        raise RuntimeError(PAYLOAD_MARK)

    monkeypatch.setattr(module, "run", boom)
    assert module.main(["anything"]) == 2
    out = capsys.readouterr()
    assert json.loads(out.out)["status"] == "error" and PAYLOAD_MARK not in out.out + out.err


def test_a_failure_inside_one_ledger_makes_it_unreadable_not_a_crash(monkeypatch, tmp_path: Path):
    module = _load_scanner()
    path = write(tmp_path / "ledger.jsonl", [exited(1)])

    def boom(_path):
        raise RecursionError(PAYLOAD_MARK)

    monkeypatch.setattr(module, "_scan", boom)
    assert module.scan(str(path)) is None


# --- privacy -----------------------------------------------------------------------------------------------

def test_the_output_never_carries_a_task_id_a_path_or_a_payload_value(tmp_path: Path):
    runs = tmp_path / DIR_MARK / "runs"
    write(runs / f"{DIR_MARK}-run" / "ledger.jsonl",
          [exited(1), provider_error(2), stopped(3), rec(4, "task.published", {"candidate": PAYLOAD_MARK})])
    bad = runs / "bad" / "ledger.jsonl"
    bad.parent.mkdir()
    bad.write_bytes(f"{PAYLOAD_MARK} {TASK_MARK}\n".encode() + b"{}\n")
    type_bad = write(runs / "typed" / "ledger.jsonl", [dict(exited(1), task=[TASK_MARK])])
    for args in ((runs,), (runs / f"{DIR_MARK}-run" / "ledger.jsonl",), (bad,), (type_bad,),
                 (tmp_path / DIR_MARK / "missing",), (tmp_path / DIR_MARK,)):
        done = raw_scan(*args)
        text = done.stdout + done.stderr
        assert not [m for m in MARKS if m in text], (args[0].name == DIR_MARK, done.returncode)
        assert str(tmp_path) not in text


# --- run id ------------------------------------------------------------------------------------------------

def hit_records(**kw) -> list[dict]:
    return [exited(1, **kw), stopped(2, **kw)]


def test_the_run_id_is_the_records_run_field_never_the_path(tmp_path: Path):
    ledger = write(tmp_path / f"{DIR_MARK}-from-the-path" / "ledger.jsonl", hit_records(run="r-2026-ab12"))
    code, lines, _ = scan(ledger)
    assert code == 1 and lines[0]["run"] == "r-2026-ab12"
    assert DIR_MARK not in json.dumps(lines)


def test_the_run_id_is_null_when_records_disagree_or_lack_it(tmp_path: Path):
    mixed = write(tmp_path / "mixed" / "ledger.jsonl", [exited(1, run="run-A"), stopped(2, run="run-B")])
    assert scan(mixed)[1][0]["run"] is None
    missing_one = write(tmp_path / "missing" / "ledger.jsonl",
                        [exited(1, run="run-A"), stopped(2, run="run-A"), dict(rec(3, "x"), run=None)])
    assert scan(missing_one)[1][0]["run"] is None
    absent = hit_records()
    for r in absent:
        del r["run"]
    assert scan(write(tmp_path / "absent" / "ledger.jsonl", absent))[1][0]["run"] is None


@pytest.mark.parametrize("run", [7, ["run-A"], {"a": 1}, True, "has space", "a/b", PAYLOAD_MARK + "/" + "x" * 80, ""])
def test_the_run_id_is_null_when_it_is_not_a_plain_id(tmp_path: Path, run):
    code, lines, _ = scan(write(tmp_path / "ledger.jsonl", hit_records(run=run)))
    assert code == 1 and lines[0]["run"] is None
    assert PAYLOAD_MARK not in json.dumps(lines)


# --- with_provider_error -----------------------------------------------------------------------------------

@pytest.mark.parametrize("category,counted", [
    ("overloaded", True), ("rate_limit", True), ("server_error", True), ("timeout", True), ("unknown", True),
    ("auth", True), (None, True),
    ("context_limit", False), ("max_output_tokens", False), ("invalid_output", False),
])
def test_only_a_non_consuming_worker_error_counts_as_a_possible_reset(tmp_path: Path, category, counted: bool):
    ledger = write(tmp_path / "ledger.jsonl", [provider_error(1, category), exited(2), stopped(3)])
    code, lines, _ = scan(ledger)
    assert code == 1 and totals(lines)["hits"] == 1
    assert totals(lines)["with_provider_error"] == (1 if counted else 0)
    assert lines[0]["with_provider_error"] == (1 if counted else 0)


def test_a_reviewer_error_or_another_attempts_error_does_not_count(tmp_path: Path):
    ledger = write(tmp_path / "ledger.jsonl", [
        provider_error(1, kind="reviewer"), provider_error(2, attempt=2), exited(3), stopped(4)])
    assert totals(scan(ledger)[1])["with_provider_error"] == 0


def test_a_consuming_error_does_not_hide_a_non_consuming_one_of_the_same_attempt(tmp_path: Path):
    ledger = write(tmp_path / "ledger.jsonl", [
        provider_error(1, "context_limit"), provider_error(2, "overloaded"), exited(3), stopped(4)])
    assert totals(scan(ledger)[1])["with_provider_error"] == 1


def test_candidate_after_hit_counts_an_applied_or_published_hit_attempt(tmp_path: Path):
    ledger = write(tmp_path / "ledger.jsonl", [
        exited(1, task="t1"), stopped(2, task="t1"), rec(3, "task.published", task="t1"),
        exited(4, task="t2"), stopped(5, task="t2"), rec(6, "managed.applied", task="t2"),
        exited(7, task="t3"), stopped(8, task="t3")])
    code, lines, _ = scan(ledger)
    assert code == 1 and totals(lines)["hits"] == 3 and totals(lines)["candidate_after_hit"] == 2
