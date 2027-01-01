"""RED-first guards for `docs/design/proposals/managed-host-change-stall.md` (decided 2026-11-15: F5' + F3).

A managed worker's quiescent stop receipt is persisted but the generation was not collected. Afterwards the
boot epoch the collector observes differs from `managed.started.boot_epoch` (a reboot), or the PID namespace
differs (a restarted container / sandbox). Today the collectors answer Unknown and record nothing: `status`
says ``blocked(unknown_unresolved)`` with ``[continue]`` and no `continue` can ever move it.

Decided behaviour asserted here (none of it exists yet, so the RED cases fail on the current binary):

- BOOT CHANGE (a successfully observed, well-formed boot epoch that differs): the collector (fan-out
  `collect_branch`, single `collect`) closes the attempt by a ledger append and never reads the generation on
  disk. Judgement order is the fan-out one: timeout (beats signal) -> ``task.failed{timeout}``; signal ->
  ``task.failed{signal}``; provider-reported worker errors -> ``task.failed{<first consuming category>}`` or, when
  only non-consuming ones, ``task.unknown{provider_error}``; a non-zero exit (also with only api_retry/exit_code
  observations) -> ``task.failed{crash}``; otherwise (clean exit 0, no provider-reported error) ->
  ``task.failed{unknown}``. The single path only reaches the last rule (clean exit 0, no worker provider.error);
  with any worker provider.error it stays as today (no close record).
- Exactly one close record per attempt, however often or concurrently the collectors run, also after a kill
  right after the append.
- Fan-out: after a ``task.failed`` close a new attempt is reserved if ``max_attempts`` allows, else
  ``blocked(attempt_cap)``; ``task.unknown{provider_error}`` is abort-only. One branch's close never stops
  other branches from being collected or re-reserved in the same `continue` (F3).
- Single: after the close `continue` does not retry the collection; it reports the run Decision as a normal
  report, and `status` says (abort_only) that the result was not read because the boot changed.
- No collector close record (``task.failed`` / ``task.unknown``) when the boot epoch cannot be observed or is
  malformed, when the stop is missing, not quiescent, or flagged interrupted/escaped/output_truncated/spawn_errno,
  and when only the PID namespace differs (the output then points at the original namespace or abort).

How the host change is simulated (no product seam exists): the boot change is a fixture ledger. A real run
is brought to the stopped-uncollected state (the supervisor is killed right after the stop receipt, which is
the last end record), then `managed.started.boot_epoch` is rewritten and the hash chain re-sealed. Stops the
real fixture workers cannot produce (timeout, non-quiescent, flagged) are edited into the stop receipt the same
way. Observation failure and the PID namespace use an `unshare` wrapper (mount namespace with a file bind
mounted over /proc/sys/kernel/random/boot_id; `unshare --pid --fork --mount-proc`); those cases skip, loudly,
where `unshare` or the bind mount is unavailable. No model is called.

Messages carry only counts, record kinds, exit codes, booleans and the expected enum names: never ledger
payloads, JSON keys or values, or paths.
"""

from __future__ import annotations

import concurrent.futures
import hashlib
import json
import os
import signal
import subprocess
from pathlib import Path

import pytest

import install_helpers as ih
import ledger_fixture as lf
import managed_helpers as mh
import start_helpers as sh
import test_fanout_provider_error as tf
import test_managed_stop_order as so
import test_parallel as tp

STOP_SEAM = {"AF_TEST_KILL_AFTER": "managed.stopped"}
NO_STOP_SEAM = {"AF_TEST_KILL_BEFORE": "managed.stopped"}
CHANGED_BOOT = "linux:" + "0123456789abcdef" * 2
CLOSERS = ("task.failed", "task.unknown")
GOOD_FAKE_BOOT = "6f1c2d3e-4a5b-4c6d-8e7f-0a1b2c3d4e5f\n"


def need(ok: bool, message: str) -> None:
    if not ok:
        raise AssertionError(message)


# --- fixture ledger: edit records and re-seal the hash chain -------------------------------------------------

def mutate(rp, body, change) -> None:
    """Apply `change(record)` to every record of the run's ledger, then re-seal the chain from the first changed
    record on (earlier lines stay byte for byte). A setup error, not a product result, if this cannot be done."""
    path = sh.ledger_path(rp, body["run"])
    lines = path.read_bytes().split(b"\n")
    need(lines and lines[-1] == b"", "setup: the ledger does not end with a newline")
    lines = lines[:-1]
    records = [json.loads(line) for line in lines]
    probe = dict(records[0])
    stored = probe.pop("hash")
    need(hashlib.sha256(lf.canonical(probe)).hexdigest() == stored, "setup: cannot reproduce the ledger hash of record 1")
    first = None
    for index, record in enumerate(records):
        before = lf.canonical(record)
        change(record)
        if first is None and lf.canonical(record) != before:
            first = index
    need(first is not None, "setup: the fixture edit changed no record")
    prev = records[first - 1]["hash"] if first else lf.GENESIS
    out = lines[:first]
    for record in records[first:]:
        record.pop("hash", None)
        record["prev_hash"] = prev
        record["hash"] = hashlib.sha256(lf.canonical(record)).hexdigest()
        prev = record["hash"]
        out.append(lf.canonical(record))
    path.write_bytes(b"\n".join(out) + b"\n")


def edit_payload(kind: str, task: str | None, attempt: int | None, **fields):
    def change(record):
        if record["type"] != kind:
            return
        if task is not None and record.get("task") != task:
            return
        if attempt is not None and record.get("attempt") != attempt:
            return
        record["payload"].update(fields)
    return change


def change_boot(rp, body, task: str | None = "t1", attempt: int | None = None) -> None:
    """The reboot: the epoch recorded at start differs from every epoch the collector will observe."""
    mutate(rp, body, edit_payload("managed.started", task, attempt, boot_epoch=CHANGED_BOOT))


def edit_stop(rp, body, task: str | None = "t1", attempt: int | None = None, **fields) -> None:
    mutate(rp, body, edit_payload("managed.stopped", task, attempt, **fields))


# --- observation helpers --------------------------------------------------------------------------------------

def closing(rp, body, task: str | None = "t1", attempt: int | None = 1) -> list[dict]:
    return [r for r in sh.records(rp, body["run"]) if r["type"] in CLOSERS
            and (task is None or r.get("task") == task) and (attempt is None or r.get("attempt") == attempt)]


def kinds(rows: list[dict]) -> list[str]:
    return [r["type"] for r in rows]


def count(rp, body, kind: str, task: str | None = "t1", attempt: int | None = None) -> int:
    return len([r for r in sh.records(rp, body["run"]) if r["type"] == kind
                and (task is None or r.get("task") == task) and (attempt is None or r.get("attempt") == attempt)])


def nothing_collected(rp, body, task: str | None = "t1") -> None:
    for kind in ("managed.collected", "managed.applied", "task.published"):
        n = count(rp, body, kind, task)
        need(n == 0, f"{n} {kind} records: the changed-boot generation's output must never be read or published")


def expect_close(rp, body, kind: str, payload: dict, task: str | None = "t1", attempt: int | None = 1) -> None:
    rows = closing(rp, body, task, attempt)
    need(kinds(rows) == [kind], f"closing records of the attempt (kinds): {kinds(rows)}, expected exactly [{kind!r}]")
    need(rows[0]["payload"] == payload, f"the closing record's payload equals the expected {payload}: False")
    nothing_collected(rp, body, task)


def expect_no_close(rp, body, task: str | None = "t1", attempt: int | None = 1) -> None:
    rows = closing(rp, body, task, attempt)
    need(not rows, f"the collector appended {len(rows)} closing record(s) ({kinds(rows)}), expected none")
    nothing_collected(rp, body, task)


def first_report(result) -> dict | None:
    lines = result.stdout.splitlines()
    try:
        value = json.loads(lines[0]) if lines else None
    except ValueError:
        return None
    return value if isinstance(value, dict) else None


def reserved(rp, body, task: str = "t1") -> list[int]:
    return [r["payload"]["attempt"] for r in tp.of_task(rp, body, "attempt.reserved", task)]


def recovery_of(rp, body) -> dict:
    return tp.status_row(rp, body)["recovery"]


def collect_all(rp, body, *, rounds: int = 2) -> list[tuple[str, subprocess.CompletedProcess]]:
    """Every way a collector runs: `continue` and `run-tasks --collect` (single and fan-out spelling), repeatedly.
    The results are returned (spelling, result) so a caller can assert exit codes and output."""
    done = []
    for _ in range(rounds):
        done.append(("continue", sh.cont(rp, body["run"])))
        done.append(("task", sh.af(rp, "run-tasks", "--collect", "--run", body["run"], "--task", "t1")))
        done.append(("all", sh.af(rp, "run-tasks", "--collect", "--run", body["run"])))
    return done


def json_lines(result) -> list[dict]:
    rows = []
    for text in result.stdout.splitlines():
        try:
            value = json.loads(text)
        except ValueError:
            continue
        if isinstance(value, dict):
            rows.append(value)
    return rows


# --- the unshare wrapper (observation failure, PID namespace) ------------------------------------------------

WRAPPER = '''#!/bin/sh
case "$AF_SIM" in
  boot) exec unshare -m sh -c 'mount --bind "$AF_FAKE_BOOT" /proc/sys/kernel/random/boot_id && exec "$0" "$@"' "$AF_REAL_BIN" "$@" ;;
  pidns) exec unshare --pid --fork --mount-proc "$AF_REAL_BIN" "$@" ;;
  *) exec "$AF_REAL_BIN" "$@" ;;
esac
'''


class Sim:
    def __init__(self, directory: Path):
        self.wrapper = directory / "host-sim.sh"
        self.wrapper.write_text(WRAPPER)
        self.wrapper.chmod(0o755)
        self.directory = directory

    def fake_boot(self, text: str) -> Path:
        path = self.directory / f"fake-boot-{hashlib.sha256(text.encode()).hexdigest()[:8]}"
        path.write_text(text)
        return path

    def af(self, rp, mode: str, *args: str, boot_text: str = GOOD_FAKE_BOOT, extra_env: dict | None = None):
        env = {"AF_SIM": mode, "AF_REAL_BIN": str(rp.binary), "AF_FAKE_BOOT": str(self.fake_boot(boot_text)), **(extra_env or {})}
        return sh.af(rp, *args, binary=self.wrapper, extra_env=env)


@pytest.fixture(scope="module")
def sim_dir(tmp_path_factory) -> Path:
    directory = tmp_path_factory.mktemp("host-sim")
    probe = Sim(directory)

    for mode, argv in (("boot", ("/proc/sys/kernel/random/boot_id",)), ("pidns", ("/proc/self/stat",))):
        env = {"PATH": "/usr/bin:/bin", "AF_SIM": mode, "AF_REAL_BIN": "/bin/cat", "AF_FAKE_BOOT": str(probe.fake_boot(GOOD_FAKE_BOOT))}
        try:
            done = subprocess.run([str(probe.wrapper), *argv], env=env, capture_output=True, text=True, timeout=20)
        except Exception as error:  # pragma: no cover - environment dependent
            pytest.skip(f"SKIPPED LOUDLY: the unshare wrapper cannot run here ({type(error).__name__}); host-change simulation cases are NOT exercised")
        if done.returncode != 0:
            pytest.skip(f"SKIPPED LOUDLY: `unshare` ({mode}) is unavailable or not permitted here (exit {done.returncode}); host-change simulation cases are NOT exercised")
        if mode == "boot" and done.stdout != GOOD_FAKE_BOOT:
            pytest.skip("SKIPPED LOUDLY: the boot_id bind mount did not take effect; host-change simulation cases are NOT exercised")
    return directory


@pytest.fixture
def sim(sim_dir) -> Sim:
    return Sim(sim_dir)


# --- fan-out setup --------------------------------------------------------------------------------------------

def fan_stopped(af_bin: Path, tmp_path: Path, worker: str, seam: dict[str, str] = STOP_SEAM):
    """t2 runs healthy to its end; t1's supervisor dies at the seam (after its stop receipt by default)."""
    return tf.die_at(af_bin, tmp_path, worker, seam)


def fan_both_stopped(af_bin: Path, tmp_path: Path, worker: str):
    """Both branches' supervisors die right after their stop receipts: two stopped, uncollected generations."""
    rp, body = tf.setup(af_bin, tmp_path, worker)
    first = second = None
    try:
        second = tf.launch(rp, body, "t2", STOP_SEAM)
        tp.wait(lambda: tp.of_task(rp, body, "worker.started", "t2"))
        first = tf.launch(rp, body, "t1", STOP_SEAM)
        codes = (tp.done_with(first)[0], tp.done_with(second)[0])
    finally:
        tf.reap(first)
        tf.reap(second)
    need(codes == (-signal.SIGKILL, -signal.SIGKILL), f"both supervisors must die at the seam, exits {codes}")
    return rp, body


def continued(rp, body):
    result = sh.cont(rp, body["run"])
    return result


def real_boot() -> str:
    return "linux:" + Path("/proc/sys/kernel/random/boot_id").read_text().strip().replace("-", "")


def test_control_a_resealed_ledger_with_the_real_boot_epoch_collects_in_both_paths(af_bin: Path, tmp_path: Path):
    """Guards the fixture, not the product: re-sealing the chain alone does not make a generation unreadable."""
    (tmp_path / "fan").mkdir()
    (tmp_path / "one").mkdir()
    rp, body = fan_stopped(af_bin, tmp_path / "fan", ERR + DEFAULT_WORKER)
    change_boot(rp, body)
    mutate(rp, body, edit_payload("managed.started", "t1", None, boot_epoch=real_boot()))
    sh.cont(rp, body["run"])
    need(count(rp, body, "task.published", "t1", 1) == 1, "fan-out: the re-sealed generation is collected and published: False")
    rp, body = single_stopped(af_bin, tmp_path / "one")
    single_change_boot(rp, body)
    mutate(rp, body, edit_payload("managed.started", None, None, boot_epoch=real_boot()))
    sh.cont(rp, body["run"])
    need(count(rp, body, "managed.applied", None) == 1, "single: the re-sealed generation is collected and applied: False")


# --- fan-out: the close, in the existing judgement order -----------------------------------------------------

ERR = tf.ERROR
API = tf.API_RETRY
ASSIST = tf.ASSISTANT


def t1_first(code: str) -> str:
    return f'''
if TASK == "t1" and ATTEMPT == 1:
{code}
own()
finish()
'''


def indented(*lines: str) -> str:
    return "\n".join("    " + line for line in lines)


def w_error(*errors: str, tail: str = "raise SystemExit(1)") -> str:
    return t1_first(indented("own()", "finish()", *[f"error({e!r})" for e in errors], tail))


DEFAULT_WORKER = "own()\nfinish()\n"
KILL_SELF = "import signal; os.kill(os.getpid(), signal.SIGKILL)"

# id -> (worker program, stop edit, expected closing record kind, payload)
CLOSE_CASES = {
    "consuming_exit1": (w_error("context_limit"), {}, "task.failed", {"cause": "context_limit"}),
    "consuming_exit0": (w_error("max_output_tokens", tail="raise SystemExit(0)"), {}, "task.failed", {"cause": "max_output_tokens"}),
    "consuming_invalid_output": (w_error("invalid_output"), {}, "task.failed", {"cause": "invalid_output"}),
    "non_consuming_exit1": (w_error("overloaded"), {}, "task.unknown", {"reason": "provider_error"}),
    "non_consuming_exit0": (w_error("rate_limit", tail="raise SystemExit(0)"), {}, "task.unknown", {"reason": "provider_error"}),
    "mixed_non_consuming_first": (w_error("overloaded", "context_limit"), {}, "task.failed", {"cause": "context_limit"}),
    "mixed_two_consuming_first_wins": (w_error("max_output_tokens", "context_limit"), {}, "task.failed", {"cause": "max_output_tokens"}),
    "signal_beats_error": (t1_first(indented("error('overloaded')", KILL_SELF)), {}, "task.failed", {"cause": "signal"}),
    "signal_beats_consuming_error": (t1_first(indented("error('context_limit')", KILL_SELF)), {}, "task.failed", {"cause": "signal"}),
    "timeout_alone": (DEFAULT_WORKER, {"timed_out": True, "signal": 15, "exit_code": None}, "task.failed", {"cause": "timeout"}),
    "timeout_beats_signal": (t1_first(indented(KILL_SELF)), {"timed_out": True}, "task.failed", {"cause": "timeout"}),
    "timeout_beats_error": (w_error("context_limit"), {"timed_out": True}, "task.failed", {"cause": "timeout"}),
    "api_retry_only_clean_exit_0": (API + t1_first(indented("own()", "finish()", "api_retry('overloaded')", "raise SystemExit(0)")), {}, "task.failed", {"cause": "unknown"}),
    "api_retry_only_abnormal_exit": (API + t1_first(indented("api_retry('overloaded')", "raise SystemExit(1)")), {}, "task.failed", {"cause": "crash"}),
    "exit_code_observation_only_abnormal_exit": (ASSIST + t1_first(indented("assistant()", "raise SystemExit(1)")), {}, "task.failed", {"cause": "crash"}),
    "api_retry_and_exit_code_abnormal_exit": (API + ASSIST + t1_first(indented("api_retry('overloaded')", "assistant()", "raise SystemExit(1)")), {}, "task.failed", {"cause": "crash"}),
    "crash": (t1_first(indented("own()", "raise SystemExit(3)")), {}, "task.failed", {"cause": "crash"}),
    "clean_exit_0": (DEFAULT_WORKER, {}, "task.failed", {"cause": "unknown"}),
}


@pytest.mark.parametrize("case", list(CLOSE_CASES))
def test_fanout_boot_change_closes_the_attempt_by_the_existing_judgement_order(af_bin: Path, tmp_path: Path, case: str):
    worker, stop_edit, kind, payload = CLOSE_CASES[case]
    rp, body = fan_stopped(af_bin, tmp_path, ERR + worker)
    change_boot(rp, body)
    if stop_edit:
        edit_stop(rp, body, **stop_edit)
    need(count(rp, body, "managed.stopped", "t1", 1) == 1, "setup: t1 attempt 1 has no stop receipt")
    expect_no_close(rp, body)
    result = continued(rp, body)
    expect_close(rp, body, kind, payload)
    row = tp.status_row(rp, body)
    if kind == "task.failed":
        need(reserved(rp, body) == [1, 2], f"a counted failure within max_attempts re-reserves: attempts {reserved(rp, body)}, expected [1, 2]")
        need(tp.decision(result) == {"decision": "spawn"}, "continue reports the spawn decision of the new attempt: False")
    else:
        need(reserved(rp, body) == [1], f"an abort-only close reserves no attempt: attempts {reserved(rp, body)}")
        need(row["decision"] == {"decision": "blocked", "reason": "unknown_unresolved"}, "decision is unknown_unresolved: False")
        need(row["recovery"]["class"] == "abort_only" and row["recovery"]["exits"] == ["abort"], "recovery is abort_only with exit [abort]: False")


def test_fanout_after_the_close_the_new_attempt_runs_and_publishes(af_bin: Path, tmp_path: Path):
    """After the close the branch reaches the end: attempt 2 launches (same boot, a clean worker) and publishes."""
    rp, body = fan_stopped(af_bin, tmp_path, ERR + CLOSE_CASES["clean_exit_0"][0])
    change_boot(rp, body)
    continued(rp, body)
    need(reserved(rp, body) == [1, 2], f"attempts reserved {reserved(rp, body)}, expected [1, 2]")
    need(tf.run_branch(rp, body, "t1") == 0, "attempt 2 of t1 ran to its end: False")
    sh.cont(rp, body["run"])
    need(count(rp, body, "task.published", "t1", 2) == 1, "t1 attempt 2 is published: False")
    need(count(rp, body, "task.published", "t1", 1) == 0, "t1 attempt 1 is never published: False")


# --- max_attempts slack and exhaustion -----------------------------------------------------------------------

MAX_ATTEMPTS_WORKER = '''
if TASK == "t1" and ATTEMPT <= 3:
    own()
    raise SystemExit(1)
own()
finish()
'''


def test_fanout_attempt_cap_when_the_close_uses_the_last_attempt(af_bin: Path, tmp_path: Path):
    """Attempts 1-3 crash and retry normally; attempt 4 is stopped, uncollected and its boot changed. Its close
    consumes the last attempt: `blocked(attempt_cap)`, no attempt 5."""
    rp, body = tf.setup(af_bin, tmp_path, MAX_ATTEMPTS_WORKER)
    need(tp.done_with(tf.launch(rp, body, "t2"))[0] == 0, "t2 ran to its end: False")
    limit = tp.records(rp, body, "policy.pinned")[0]["payload"]["max_attempts"]
    for n in range(1, limit + 1):
        need(tp.done_with(tf.launch(rp, body, "t1"))[0] == 2, f"setup: attempt {n} did not end as a crash")
        sh.cont(rp, body["run"])
    need(reserved(rp, body) == list(range(1, limit + 2)), f"setup: attempts reserved {reserved(rp, body)}")
    process = tf.launch(rp, body, "t1", STOP_SEAM)
    try:
        code = tp.done_with(process)[0]
    finally:
        tf.reap(process)
    need(code == -signal.SIGKILL, f"setup: the last attempt's supervisor must die at the seam, exit {code}")
    change_boot(rp, body, "t1", limit + 1)
    result = continued(rp, body)
    expect_close(rp, body, "task.failed", {"cause": "unknown"}, "t1", limit + 1)
    need(reserved(rp, body) == list(range(1, limit + 2)), f"no attempt beyond the cap is reserved: {reserved(rp, body)}")
    need(tp.decision(result) == {"decision": "blocked", "reason": "attempt_cap"}, "continue reports blocked(attempt_cap): False")
    need(recovery_of(rp, body)["class"] == "abort_only", "recovery is abort_only: False")


# --- exactly one close ----------------------------------------------------------------------------------------

def test_fanout_repeated_collection_appends_exactly_one_close(af_bin: Path, tmp_path: Path):
    rp, body = fan_stopped(af_bin, tmp_path, ERR + w_error("context_limit"))
    change_boot(rp, body)
    done = collect_all(rp, body, rounds=2)
    rows = closing(rp, body)
    need(kinds(rows) == ["task.failed"], f"closing records after repeated collection (kinds): {kinds(rows)}, expected exactly one task.failed")
    need(reserved(rp, body) == [1, 2], f"attempts reserved {reserved(rp, body)}, expected [1, 2]")
    # The first `continue` closed; t1 attempt 2 is reserved but never launched, so every later spelling is a repeat.
    for name, d in done[1:]:
        if name == "task":
            got = (first_report(d) or {}).get("result")
            need(d.returncode == 0 and got == "already_collected", f"a repeated --task collect is already_collected with exit 0: exit {d.returncode}, result {got}")
        if name == "all":
            got = [r.get("result") for r in json_lines(d)]
            need(d.returncode == 0 and got and set(got) <= {"already_collected"}, f"a repeated collect without --task is already_collected with exit 0: exit {d.returncode}, results {got}")


@pytest.mark.parametrize("worker,result", [(w_error("context_limit"), "closed"), (w_error("overloaded"), "closed_unknown")], ids=["closed", "closed_unknown"])
def test_fanout_a_close_is_a_resolved_report_with_exit_2_and_a_repeat_is_already_collected(af_bin: Path, tmp_path: Path, worker: str, result: str):
    rp, body = fan_stopped(af_bin, tmp_path, ERR + worker)
    change_boot(rp, body)
    args = ("run-tasks", "--collect", "--run", body["run"], "--task", "t1")
    first = sh.af(rp, *args)
    report = first_report(first)
    need(first.returncode == 2, f"the close exits 2 (a closed, unresolved branch): exit {first.returncode}")
    need(report is not None and report.get("result") == result, f"the close is reported on stdout with the expected result ({result}): False")
    again = sh.af(rp, *args)
    need(again.returncode == 0 and (first_report(again) or {}).get("result") == "already_collected", f"a repeat is already_collected with exit 0: exit {again.returncode}")


def test_fanout_concurrent_collection_appends_exactly_one_close(af_bin: Path, tmp_path: Path):
    rp, body = fan_stopped(af_bin, tmp_path, ERR + w_error("context_limit"))
    change_boot(rp, body)
    jobs = [("continue", "--run", body["run"]), ("run-tasks", "--collect", "--run", body["run"], "--task", "t1")] * 3
    with concurrent.futures.ThreadPoolExecutor(len(jobs)) as pool:
        done = list(pool.map(lambda job: sh.af(rp, *job), jobs))
    need(all(d.returncode in (0, 2) for d in done), f"collector exits {[d.returncode for d in done]}")
    rows = closing(rp, body)
    need(kinds(rows) == ["task.failed"], f"closing records after concurrent collection (kinds): {kinds(rows)}, expected exactly one task.failed")
    need(reserved(rp, body) == [1, 2], f"attempts reserved {reserved(rp, body)}, expected [1, 2]")


def test_fanout_a_collector_killed_right_after_the_close_append_leaves_exactly_one_close(af_bin: Path, tmp_path: Path):
    rp, body = fan_stopped(af_bin, tmp_path, ERR + w_error("context_limit"))
    change_boot(rp, body)
    killed = sh.af(rp, "continue", "--run", body["run"], extra_env={"AF_TEST_KILL_AFTER": "task.failed"})
    need(killed.returncode == -signal.SIGKILL, f"the collector must append task.failed (and die at the seam), exit {killed.returncode}")
    need(kinds(closing(rp, body)) == ["task.failed"], "one close record is durable after the kill: False")
    for _ in range(2):
        sh.cont(rp, body["run"])
        sh.af(rp, "run-tasks", "--collect", "--run", body["run"], "--task", "t1")
    need(kinds(closing(rp, body)) == ["task.failed"], f"closing records after the follow-ups (kinds): {kinds(closing(rp, body))}")
    need(reserved(rp, body) == [1, 2], f"attempts reserved {reserved(rp, body)}, expected [1, 2]")


# --- F3: one branch's close does not stop the others ---------------------------------------------------------

def test_fanout_an_earlier_branch_close_is_not_masked_by_a_later_branch_success(af_bin: Path, tmp_path: Path):
    """t1's boot changed; t2 collects normally in the same `continue` (the same boot). t1 is closed and re-reserved,
    t2 is published, and the report is the run's decision, not an error."""
    rp, body = fan_both_stopped(af_bin, tmp_path, ERR + CLOSE_CASES["consuming_exit1"][0])
    change_boot(rp, body, "t1")
    result = continued(rp, body)
    need(count(rp, body, "task.published", "t2") == 1, "t2 is collected and published in the same continue: False")
    expect_close(rp, body, "task.failed", {"cause": "context_limit"})
    need(reserved(rp, body) == [1, 2], f"t1 attempt 2 is reserved in the same continue: attempts {reserved(rp, body)}")
    report = first_report(result)
    need(report is not None and "error" not in report, "continue printed a JSON report without an error: False")
    need(report["decision"] == {"decision": "spawn"}, "the report is the spawn decision of t1's new attempt: False")
    rows = report.get("collected")
    need(isinstance(rows, list) and bool(rows) and all(isinstance(r, dict) for r in rows), "the report's collected field is a non-empty array of objects: False")
    need(all(isinstance(r.get("task"), str) and isinstance(r.get("attempt"), int) and r.get("result") in ("closed", "closed_unknown", "refused") for r in rows),
         "every collected row has a task, an integer attempt and a result in {closed, closed_unknown, refused}: False")
    need([(r["task"], r["attempt"], r["result"]) for r in rows] == [("t1", 1, "closed")], f"collected rows (count {len(rows)}) are exactly t1's close: False")


def test_fanout_a_later_branch_close_is_not_lost_when_an_earlier_branch_collects(af_bin: Path, tmp_path: Path):
    """The mirror: t2's boot changed, t1 collects first. Both the publish and the close happen."""
    rp, body = fan_both_stopped(af_bin, tmp_path, ERR + DEFAULT_WORKER)
    change_boot(rp, body, "t2")
    continued(rp, body)
    need(count(rp, body, "task.published", "t1") == 1, "t1 is collected and published: False")
    need(kinds(closing(rp, body, "t2")) == ["task.failed"], f"t2's closing records (kinds): {kinds(closing(rp, body, 't2'))}, expected one task.failed")
    need(reserved(rp, body, "t2") == [1, 2], f"t2 attempt 2 is reserved: {reserved(rp, body, 't2')}")


def test_fanout_run_tasks_collect_without_a_task_closes_every_changed_branch_even_when_the_last_succeeds(af_bin: Path, tmp_path: Path):
    rp, body = fan_both_stopped(af_bin, tmp_path, ERR + CLOSE_CASES["clean_exit_0"][0])
    change_boot(rp, body, "t1")
    result = sh.af(rp, "run-tasks", "--collect", "--run", body["run"])
    need(kinds(closing(rp, body, "t1")) == ["task.failed"], f"t1's closing records (kinds): {kinds(closing(rp, body, 't1'))}, expected one task.failed")
    need(count(rp, body, "task.published", "t2") == 1, "t2 is published: False")
    need(result.returncode == 2, f"a close among the rows makes the exit 2: exit {result.returncode}")
    rows = []
    for text in result.stdout.splitlines():
        try:
            rows.append(json.loads(text))
        except ValueError:
            pass
    got = {r.get("task"): r.get("result") for r in rows if isinstance(r, dict)}
    need(len(rows) == 2 and got == {"t1": "closed", "t2": "published"}, f"per-branch rows: {len(rows)} rows, t1 closed and t2 published: {got == {'t1': 'closed', 't2': 'published'}}")


# --- no collector close record -------------------------------------------------------------------------------

NOT_PROVEN = {
    "stop_not_quiescent": {"quiescent": False},
    "stop_interrupted": {"interrupted": True},
    "stop_escaped": {"escaped": True},
    "stop_output_truncated": {"output_truncated": True},
    "stop_spawn_errno": {"spawn_errno": 2},
}


@pytest.mark.parametrize("case", list(NOT_PROVEN))
def test_fanout_no_close_when_the_stop_is_not_a_proven_quiet_one(af_bin: Path, tmp_path: Path, case: str):
    rp, body = fan_stopped(af_bin, tmp_path, ERR + "own()\nfinish()\n")
    change_boot(rp, body)
    edit_stop(rp, body, **NOT_PROVEN[case])
    collect_all(rp, body)
    expect_no_close(rp, body)


def test_fanout_no_close_when_there_is_no_stop_receipt(af_bin: Path, tmp_path: Path):
    rp, body = fan_stopped(af_bin, tmp_path, ERR + "own()\nfinish()\n", NO_STOP_SEAM)
    need(count(rp, body, "managed.stopped", "t1", 1) == 0, "setup: the stop receipt exists")
    change_boot(rp, body)
    collect_all(rp, body)
    expect_no_close(rp, body)


@pytest.mark.parametrize("boot_text", ["", "not-a-boot-id\n", "6f1c2d3e-4a5b-4c6d-8e7f\n"], ids=["empty", "garbage", "truncated_uuid"])
def test_fanout_no_close_when_the_boot_epoch_cannot_be_observed_or_is_malformed(af_bin: Path, tmp_path: Path, sim: Sim, boot_text: str):
    rp, body = fan_stopped(af_bin, tmp_path, ERR + "own()\nfinish()\n")
    change_boot(rp, body)
    for _ in range(2):
        sim.af(rp, "boot", "continue", "--run", body["run"], boot_text=boot_text)
        sim.af(rp, "boot", "run-tasks", "--collect", "--run", body["run"], "--task", "t1", boot_text=boot_text)
    expect_no_close(rp, body)


def test_fanout_a_boot_change_seen_through_the_boot_id_itself_closes_the_attempt(af_bin: Path, tmp_path: Path, sim: Sim):
    """The same close when the ledger is untouched and only the observed /proc boot_id differs (the unshare route)."""
    rp, body = fan_stopped(af_bin, tmp_path, ERR + DEFAULT_WORKER)
    sim.af(rp, "boot", "continue", "--run", body["run"])
    expect_close(rp, body, "task.failed", {"cause": "unknown"})


def test_fanout_a_boot_change_closes_even_when_the_namespace_cannot_be_compared(af_bin: Path, tmp_path: Path, sim: Sim):
    """Boot changed AND another PID namespace: the namespace comparison is not needed (and not required) once the boot differs."""
    rp, body = fan_stopped(af_bin, tmp_path, ERR + w_error("context_limit"))
    change_boot(rp, body)
    sim.af(rp, "pidns", "continue", "--run", body["run"])
    expect_close(rp, body, "task.failed", {"cause": "context_limit"})


def test_fanout_namespace_only_change_records_no_close_says_so_and_the_original_namespace_still_collects(af_bin: Path, tmp_path: Path, sim: Sim):
    rp, body = fan_stopped(af_bin, tmp_path, ERR + "own()\nfinish()\n")
    outputs = []
    for _ in range(2):
        moved = sim.af(rp, "pidns", "continue", "--run", body["run"])
        outputs.append(moved.stdout + moved.stderr)
        collected = sim.af(rp, "pidns", "run-tasks", "--collect", "--run", body["run"], "--task", "t1")
        outputs.append(collected.stdout + collected.stderr)
        need("namespace" in collected.stderr.lower() and not collected.stdout.strip(), "the single-branch collect carries the namespace message on stderr only: False")
    expect_no_close(rp, body)
    for index, text in enumerate(outputs):
        lowered = text.lower()
        need("namespace" in lowered and "abort" in lowered,
             f"output #{index + 1} names the PID namespace and the abort exit: namespace={'namespace' in lowered}, abort={'abort' in lowered}")
    sh.cont(rp, body["run"])
    need(count(rp, body, "task.published", "t1", 1) == 1, "back in the original namespace t1 is collected and published: False")
    need(not closing(rp, body), "no close record exists after the original-namespace collection: False")


# --- single managed path --------------------------------------------------------------------------------------

SINGLE_ERR = so.ERROR


def single_stopped(af_bin: Path, tmp_path: Path, program: str = mh.FINISH, seam: dict[str, str] = STOP_SEAM):
    """A real single managed run whose supervisor died at the seam (a claude-pinned fixture worker, so a worker
    provider.error line is observed)."""
    provider = sh.write(tmp_path / "provider", mh.PROVIDER)
    provider.chmod(0o755)
    rp = sh.setup(af_bin, tmp_path, files={"worker.py": mh.PRELUDE + SINGLE_ERR + program},
                  install_args=("--toolchain", f"claude={provider}"))
    body, _ = sh.ok_start(rp, "--managed", "--profile", "generic", "--model", "worker=claude:claude-sonnet-5-5", "--spec", str(sh.spec_file(rp)))
    sh.commit_spec(rp, sh.ws_of(body))
    need(sh.cont(rp, body["run"]).returncode == 0, "setup: first continue failed")
    need(sh.submit_plan(rp, body["run"], sh.plan_body()).returncode == 0, "setup: plan submit failed")
    need(sh.report(sh.cont(rp, body["run"]))["decision"] == {"decision": "spawn"}, "setup: the run is not at spawn")
    process = subprocess.Popen([str(rp.binary), "run-tasks", "--run", body["run"], "--provider", "claude"], cwd=rp.leader,
                               env=ih.env(rp.home, {"GIT_DIR": str(rp.common), "GIT_WORK_TREE": str(rp.leader), **seam}),
                               stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True, start_new_session=True)
    try:
        process.communicate(timeout=60)
    finally:
        tf.reap(process)
    need(process.returncode == -signal.SIGKILL, f"setup: the supervisor must die at the seam, exit {process.returncode}")
    return rp, body


def single_change_boot(rp, body) -> None:
    mutate(rp, body, edit_payload("managed.started", None, None, boot_epoch=CHANGED_BOOT))


def single_edit_stop(rp, body, **fields) -> None:
    mutate(rp, body, edit_payload("managed.stopped", None, None, **fields))


def single_closing(rp, body) -> list[dict]:
    return closing(rp, body, None, None)


def single_expect_no_close(rp, body) -> None:
    rows = single_closing(rp, body)
    need(not rows, f"the collector appended {len(rows)} closing record(s) ({kinds(rows)}), expected none")
    for kind in ("managed.collected", "managed.applied"):
        need(count(rp, body, kind, None) == 0, f"{count(rp, body, kind, None)} {kind} records, expected 0")


def test_single_boot_change_closes_a_clean_exit_0_stop_and_continue_then_reports_the_decision(af_bin: Path, tmp_path: Path):
    rp, body = single_stopped(af_bin, tmp_path)
    single_change_boot(rp, body)
    single_expect_no_close(rp, body)
    sh.cont(rp, body["run"])
    rows = single_closing(rp, body)
    need(kinds(rows) == ["task.failed"], f"closing records after continue (kinds): {kinds(rows)}, expected exactly one task.failed")
    need(rows[0]["payload"] == {"cause": "unknown"}, "the closing record's payload equals {'cause': 'unknown'}: False")
    for kind in ("managed.collected", "managed.applied"):
        need(count(rp, body, kind, None) == 0, f"{count(rp, body, kind, None)} {kind} records: the output must never be read")
    settled = len(sh.records(rp, body["run"]))
    for index in range(2):
        again = sh.cont(rp, body["run"])
        report = first_report(again)
        need(report is not None, f"continue #{index + 2}: stdout is a JSON report: False (exit {again.returncode}, stderr only: {bool(again.stderr)})")
        need("error" not in report, f"continue #{index + 2}: the report carries an error: True")
        need(report.get("decision") == {"decision": "blocked", "reason": "unknown_unresolved"}, f"continue #{index + 2}: the report is blocked(unknown_unresolved): False")
        need(len(sh.records(rp, body["run"])) == settled, f"continue #{index + 2} appended {len(sh.records(rp, body['run'])) - settled} record(s), expected 0")
    need(kinds(single_closing(rp, body)) == ["task.failed"], "still exactly one closing record: False")
    row = tp.status_row(rp, body)
    need(row["decision"] == {"decision": "blocked", "reason": "unknown_unresolved"}, "status decision is unknown_unresolved: False")
    recovery = row["recovery"]
    need(recovery["class"] == "abort_only" and recovery["exits"] == ["abort"], f"recovery is abort_only with exit [abort]: class={recovery['class']}")
    detail = recovery.get("detail", "").lower()
    need("stop authority is unproven" not in detail, "the recovery text still says the stop authority is unproven: True")
    need("boot" in detail, "the recovery text says the result was not read because the boot changed: False")
    need("not read" in detail or "unread" in detail or "never read" in detail, "the recovery text says the result was not read: False")


def test_single_repeated_and_concurrent_collection_appends_exactly_one_close(af_bin: Path, tmp_path: Path):
    rp, body = single_stopped(af_bin, tmp_path)
    single_change_boot(rp, body)
    jobs = [("continue", "--run", body["run"]), ("run-tasks", "--collect", "--run", body["run"])] * 3
    with concurrent.futures.ThreadPoolExecutor(len(jobs)) as pool:
        list(pool.map(lambda job: sh.af(rp, *job), jobs))
    for _ in range(2):
        sh.cont(rp, body["run"])
        sh.af(rp, "run-tasks", "--collect", "--run", body["run"])
    need(kinds(single_closing(rp, body)) == ["task.failed"], f"closing records (kinds): {kinds(single_closing(rp, body))}, expected exactly one task.failed")


def test_single_a_collector_killed_right_after_the_close_append_leaves_exactly_one_close(af_bin: Path, tmp_path: Path):
    rp, body = single_stopped(af_bin, tmp_path)
    single_change_boot(rp, body)
    killed = sh.af(rp, "continue", "--run", body["run"], extra_env={"AF_TEST_KILL_AFTER": "task.failed"})
    need(killed.returncode == -signal.SIGKILL, f"the collector must append task.failed (and die at the seam), exit {killed.returncode}")
    for _ in range(2):
        sh.cont(rp, body["run"])
    need(kinds(single_closing(rp, body)) == ["task.failed"], f"closing records (kinds): {kinds(single_closing(rp, body))}, expected exactly one task.failed")


def test_single_a_worker_provider_error_keeps_the_stop_as_it_is_today_with_no_close(af_bin: Path, tmp_path: Path):
    rp, body = single_stopped(af_bin, tmp_path, mh.FINISH + '\nerror("overloaded")\n')
    need(count(rp, body, "provider.error", None) == 1, "setup: the worker's provider.error was not observed")
    single_change_boot(rp, body)
    for _ in range(2):
        sh.cont(rp, body["run"])
        sh.af(rp, "run-tasks", "--collect", "--run", body["run"])
    single_expect_no_close(rp, body)
    need(recovery_of(rp, body)["class"] == "abort_only", "recovery is abort_only: False")


@pytest.mark.parametrize("edit", [{"exit_code": 1}, {"exit_code": None, "signal": 9}, {"timed_out": True}], ids=["exit1", "signal", "timeout"])
def test_single_only_a_clean_exit_0_stop_is_closed_by_a_boot_change(af_bin: Path, tmp_path: Path, edit: dict):
    rp, body = single_stopped(af_bin, tmp_path)
    single_change_boot(rp, body)
    single_edit_stop(rp, body, **edit)
    for _ in range(2):
        sh.cont(rp, body["run"])
        sh.af(rp, "run-tasks", "--collect", "--run", body["run"])
    single_expect_no_close(rp, body)


@pytest.mark.parametrize("case", list(NOT_PROVEN))
def test_single_no_close_when_the_stop_is_not_a_proven_quiet_one(af_bin: Path, tmp_path: Path, case: str):
    rp, body = single_stopped(af_bin, tmp_path)
    single_change_boot(rp, body)
    single_edit_stop(rp, body, **NOT_PROVEN[case])
    for _ in range(2):
        sh.cont(rp, body["run"])
        sh.af(rp, "run-tasks", "--collect", "--run", body["run"])
    single_expect_no_close(rp, body)


def test_single_no_close_when_there_is_no_stop_receipt(af_bin: Path, tmp_path: Path):
    rp, body = single_stopped(af_bin, tmp_path, seam=NO_STOP_SEAM)
    need(count(rp, body, "managed.stopped", None) == 0, "setup: the stop receipt exists")
    single_change_boot(rp, body)
    for _ in range(2):
        sh.cont(rp, body["run"])
        sh.af(rp, "run-tasks", "--collect", "--run", body["run"])
    single_expect_no_close(rp, body)


@pytest.mark.parametrize("boot_text", ["", "not-a-boot-id\n", "6f1c2d3e-4a5b-4c6d-8e7f\n"], ids=["empty", "garbage", "truncated_uuid"])
def test_single_no_close_when_the_boot_epoch_cannot_be_observed_or_is_malformed(af_bin: Path, tmp_path: Path, sim: Sim, boot_text: str):
    rp, body = single_stopped(af_bin, tmp_path)
    single_change_boot(rp, body)
    for _ in range(2):
        sim.af(rp, "boot", "continue", "--run", body["run"], boot_text=boot_text)
        sim.af(rp, "boot", "run-tasks", "--collect", "--run", body["run"], boot_text=boot_text)
    single_expect_no_close(rp, body)


def test_single_namespace_only_change_records_no_close_says_so_and_the_original_namespace_still_collects(af_bin: Path, tmp_path: Path, sim: Sim):
    rp, body = single_stopped(af_bin, tmp_path)
    outputs = []
    for _ in range(2):
        moved = sim.af(rp, "pidns", "continue", "--run", body["run"])
        outputs.append(moved.stdout + moved.stderr)
        collected = sim.af(rp, "pidns", "run-tasks", "--collect", "--run", body["run"])
        outputs.append(collected.stdout + collected.stderr)
        need("namespace" in collected.stderr.lower() and not collected.stdout.strip(), "the collect carries the namespace message on stderr only: False")
    single_expect_no_close(rp, body)
    for index, text in enumerate(outputs):
        lowered = text.lower()
        need("namespace" in lowered and "abort" in lowered,
             f"output #{index + 1} names the PID namespace and the abort exit: namespace={'namespace' in lowered}, abort={'abort' in lowered}")
    done = sh.cont(rp, body["run"])
    need(count(rp, body, "managed.applied", None) == 1, f"back in the original namespace the result is applied: {count(rp, body, 'managed.applied', None)} managed.applied (continue exit {done.returncode})")
    need(not single_closing(rp, body), "no close record exists after the original-namespace collection: False")


def test_single_a_boot_change_seen_through_the_boot_id_itself_closes_the_attempt(af_bin: Path, tmp_path: Path, sim: Sim):
    rp, body = single_stopped(af_bin, tmp_path)
    sim.af(rp, "boot", "continue", "--run", body["run"])
    need(kinds(single_closing(rp, body)) == ["task.failed"], f"closing records (kinds): {kinds(single_closing(rp, body))}, expected exactly one task.failed")


def test_single_a_boot_change_closes_even_in_another_pid_namespace(af_bin: Path, tmp_path: Path, sim: Sim):
    rp, body = single_stopped(af_bin, tmp_path)
    single_change_boot(rp, body)
    sim.af(rp, "pidns", "continue", "--run", body["run"])
    need(kinds(single_closing(rp, body)) == ["task.failed"], f"closing records (kinds): {kinds(single_closing(rp, body))}, expected exactly one task.failed")


# --- single: an invalid_output close (same boot) is not collected again --------------------------------------

def test_single_repeated_continue_after_an_invalid_output_close_appends_nothing_and_reports_the_decision(af_bin: Path, tmp_path: Path):
    """A worker that exits 0 without a handoff is closed `task.failed{invalid_output}` by the first collection
    (no host change here). `continue` does not retry that collection: it appends nothing and reports the Decision."""
    rp, body = single_stopped(af_bin, tmp_path, 'print("worker ended without a handoff")\n')
    first = sh.cont(rp, body["run"])
    need(kinds(single_closing(rp, body)) == ["task.failed"], f"closing records after the first continue (kinds): {kinds(single_closing(rp, body))}, expected one task.failed (exit {first.returncode})")
    need(single_closing(rp, body)[0]["payload"] == {"cause": "invalid_output"}, "the close is invalid_output: False")
    rows = (first_report(first) or {}).get("collected")
    need(isinstance(rows, list) and len(rows) == 1 and isinstance(rows[0], dict), "the first continue's collected field holds exactly the single close row: False")
    need((rows[0].get("result"), rows[0].get("cause"), rows[0].get("generation_preserved")) == ("closed", "invalid_output", True), "the collected row is closed/invalid_output with the generation preserved: False")
    need(isinstance(rows[0].get("task"), str) and isinstance(rows[0].get("attempt"), int), "the collected row has a task and an integer attempt: False")
    need("missing" in str(rows[0].get("detail")), "the collected row's detail names the missing-handoff reason: False")
    settled = len(sh.records(rp, body["run"]))
    for index in range(2):
        again = sh.cont(rp, body["run"])
        report = first_report(again)
        need(report is not None, f"continue #{index + 2}: stdout is a JSON report: False (exit {again.returncode}, stderr only: {bool(again.stderr)})")
        need("error" not in report and "decision" in report, f"continue #{index + 2}: the report is a decision report: False")
        need(report["decision"] == {"decision": "blocked", "reason": "unknown_unresolved"}, f"continue #{index + 2}: the report is blocked(unknown_unresolved): False")
        need(len(sh.records(rp, body["run"])) == settled, f"continue #{index + 2} appended {len(sh.records(rp, body['run'])) - settled} record(s), expected 0")


def test_single_a_collection_after_a_close_is_already_closed_with_exit_0(af_bin: Path, tmp_path: Path):
    """A repeated `run-tasks --collect` after a close answers `already_closed` (exit 0), not a stop-authority error."""
    rp, body = single_stopped(af_bin, tmp_path)
    single_change_boot(rp, body)
    first = sh.af(rp, "run-tasks", "--collect", "--run", body["run"])
    report = first_report(first)
    need(first.returncode == 2 and report is not None and report.get("result") == "closed", f"the first collection closes with exit 2: exit {first.returncode}")
    for index in range(2):
        again = sh.af(rp, "run-tasks", "--collect", "--run", body["run"])
        report = first_report(again)
        need(again.returncode == 0, f"collection #{index + 2} exits 0: exit {again.returncode}")
        need(report is not None and report.get("result") == "already_closed" and report.get("cause") == "unknown", f"collection #{index + 2} reports already_closed with the close's cause: False")
    need(kinds(single_closing(rp, body)) == ["task.failed"], "still exactly one closing record: False")


def test_single_the_invalid_output_close_is_a_resolved_report_with_exit_2_and_a_repeat_is_already_closed(af_bin: Path, tmp_path: Path):
    rp, body = single_stopped(af_bin, tmp_path, 'print("worker ended without a handoff")\n')
    first = sh.af(rp, "run-tasks", "--collect", "--run", body["run"])
    report = first_report(first)
    need(first.returncode == 2 and report is not None, f"the close exits 2 with a stdout report: exit {first.returncode}")
    need(report.get("result") == "closed" and report.get("cause") == "invalid_output", "the report is closed with cause invalid_output: False")
    again = sh.af(rp, "run-tasks", "--collect", "--run", body["run"])
    need(again.returncode == 0 and (first_report(again) or {}).get("cause") == "invalid_output" and (first_report(again) or {}).get("result") == "already_closed", f"a repeat is already_closed: exit {again.returncode}")


def test_single_a_worker_provider_error_in_another_namespace_is_the_unknown_error_not_the_namespace_advice(af_bin: Path, tmp_path: Path, sim: Sim):
    rp, body = single_stopped(af_bin, tmp_path, mh.FINISH + '\nerror("overloaded")\n')
    need(count(rp, body, "provider.error", None) == 1, "setup: the worker's provider.error was not observed")
    for command in (("continue", "--run", body["run"]), ("run-tasks", "--collect", "--run", body["run"])):
        moved = sim.af(rp, "pidns", *command)
        text = (moved.stdout + moved.stderr).lower()
        need("original pid namespace" not in text and "another pid namespace" not in text, f"{command[0]}: the output must not give the namespace advice: False")
    collected = sim.af(rp, "pidns", "run-tasks", "--collect", "--run", body["run"])
    need(collected.returncode == 2 and bool(collected.stderr.strip()) and not collected.stdout.strip(), f"the Unknown error goes to stderr with exit 2: exit {collected.returncode}")
    single_expect_no_close(rp, body)


def test_single_continue_reports_the_boot_change_close_in_collected(af_bin: Path, tmp_path: Path):
    rp, body = single_stopped(af_bin, tmp_path)
    single_change_boot(rp, body)
    first = sh.cont(rp, body["run"])
    rows = (first_report(first) or {}).get("collected")
    need(isinstance(rows, list) and len(rows) == 1 and isinstance(rows[0], dict), "the first continue's collected field holds exactly the single close row: False")
    need((rows[0].get("result"), rows[0].get("cause"), rows[0].get("generation_preserved")) == ("closed", "unknown", True), "the collected row is closed/unknown with the generation preserved: False")
    need("boot" in str(rows[0].get("detail")), "the collected row's detail names the boot change: False")
    need(kinds(single_closing(rp, body)) == ["task.failed"], "exactly one close record: False")


# --- review fixes: one refusal contract, repeat summary, collected rows on a later error, no disk read ------------

def test_fanout_a_refused_branch_is_a_stdout_row_with_run_task_and_integer_attempt_in_multi_branch_collect(af_bin: Path, tmp_path: Path):
    """S1: `run-tasks --collect` without --task reports a refusal as a `refused` row (run, task, attempt, result, message)
    on stdout with exit 2; with --task the refusal stays a stderr error."""
    rp, body = fan_both_stopped(af_bin, tmp_path, ERR + DEFAULT_WORKER)
    edit_stop(rp, body, "t1", None, interrupted=True)
    result = sh.af(rp, "run-tasks", "--collect", "--run", body["run"])
    rows = {r.get("task"): r for r in json_lines(result)}
    need(result.returncode == 2, f"a refusal among the rows exits 2: exit {result.returncode}")
    need(sorted(rows) == ["t1", "t2"], f"one row per collectible branch: {len(rows)} rows")
    bad = rows.get("t1", {})
    need(bad.get("result") == "refused" and isinstance(bad.get("message"), str) and bool(bad["message"]), f"t1's row is refused with a message: result={bad.get('result')}")
    need(bad.get("run") == body["run"], "the refused row names the run: False")
    need(isinstance(bad.get("attempt"), int) and not isinstance(bad.get("attempt"), bool) and bad["attempt"] == 1, f"the refused row has the integer attempt 1: {bad.get('attempt')!r}")
    need(rows.get("t2", {}).get("result") == "published", "t2 is published whatever t1 did: False")
    single = sh.af(rp, "run-tasks", "--collect", "--run", body["run"], "--task", "t1")
    need(single.returncode == 2 and bool(single.stderr.strip()) and not single.stdout.strip(), f"--task: the refusal is a stderr error with exit 2 and empty stdout: exit {single.returncode}")


def test_fanout_a_refused_row_without_task_also_when_only_one_branch_is_collectible(af_bin: Path, tmp_path: Path):
    """S1: a single collectible branch without --task is still the multi-branch contract (a row, not stderr)."""
    rp, body = fan_stopped(af_bin, tmp_path, ERR + DEFAULT_WORKER)
    edit_stop(rp, body, "t1", None, interrupted=True)
    result = sh.af(rp, "run-tasks", "--collect", "--run", body["run"])
    rows = json_lines(result)
    need(result.returncode == 2 and len(rows) == 1 and "unproven" not in result.stderr, f"one stdout row, the refusal not on stderr, exit 2: rows {len(rows)}, exit {result.returncode}")
    need(rows[0].get("result") == "refused" and rows[0].get("task") == "t1" and rows[0].get("attempt") == 1 and rows[0].get("run") == body["run"], "the row is refused with run, task t1 and attempt 1: False")


def test_fanout_namespace_only_refusal_is_a_row_with_attempt_in_multi_branch_collect(af_bin: Path, tmp_path: Path, sim: Sim):
    rp, body = fan_stopped(af_bin, tmp_path, ERR + DEFAULT_WORKER)
    moved = sim.af(rp, "pidns", "run-tasks", "--collect", "--run", body["run"])
    rows = [r for r in json_lines(moved) if r.get("task") == "t1"]
    need(moved.returncode == 2 and len(rows) == 1, f"one t1 row, exit 2: rows {len(rows)}, exit {moved.returncode}")
    need(rows[0].get("result") == "refused" and rows[0].get("attempt") == 1 and "namespace" in str(rows[0].get("message")).lower(), "the row is refused, attempt 1, and names the namespace: False")
    expect_no_close(rp, body)


def test_fanout_continue_reports_a_refusal_in_collected_with_an_integer_attempt(af_bin: Path, tmp_path: Path):
    rp, body = fan_both_stopped(af_bin, tmp_path, ERR + DEFAULT_WORKER)
    edit_stop(rp, body, "t1", None, interrupted=True)
    result = continued(rp, body)
    rows = (first_report(result) or {}).get("collected")
    need(isinstance(rows, list), "the report has a collected array: False")
    refused = [r for r in rows if r.get("result") == "refused"]
    need(len(refused) == 1 and refused[0].get("task") == "t1" and refused[0].get("attempt") == 1 and refused[0].get("run") == body["run"],
         f"exactly one refused row with run, task t1 and attempt 1: {len(refused)} refused rows")


def test_fanout_a_repeated_collect_without_task_after_everything_was_collected_is_already_collected_with_exit_0(af_bin: Path, tmp_path: Path):
    """S2: nothing collectible and nothing unresolved -> exit 0 and one summary line, not Unknown."""
    rp, body = fan_both_stopped(af_bin, tmp_path, ERR + DEFAULT_WORKER)
    first = sh.af(rp, "run-tasks", "--collect", "--run", body["run"])
    need(first.returncode == 0 and len(json_lines(first)) == 2, f"setup: the first collect publishes both: exit {first.returncode}")
    for index in range(2):
        again = sh.af(rp, "run-tasks", "--collect", "--run", body["run"])
        rows = json_lines(again)
        need(again.returncode == 0, f"repeat #{index + 1} exits 0: exit {again.returncode}")
        need(len(rows) == 1 and rows[0].get("result") == "already_collected" and rows[0].get("run") == body["run"] and sorted(rows[0].get("tasks") or []) == ["t1", "t2"],
             f"repeat #{index + 1}: one already_collected summary line naming both tasks: {len(rows)} rows")
    need(count(rp, body, "task.published", None) == 2, "no further publication happened: False")


def test_fanout_a_repeated_collect_without_task_keeps_refusing_a_branch_that_is_unresolved_without_a_stop(af_bin: Path, tmp_path: Path):
    """S2: one branch collected, the other launched but never stopped: its refusal is kept (a row, exit 2)."""
    rp, body = tf.setup(af_bin, tmp_path, ERR + DEFAULT_WORKER)
    first = second = None
    try:
        second = tf.launch(rp, body, "t2")
        tp.wait(lambda: tp.of_task(rp, body, "worker.started", "t2"))
        first = tf.launch(rp, body, "t1", NO_STOP_SEAM)
        codes = (tp.done_with(first)[0], tp.done_with(second)[0])
    finally:
        tf.reap(first)
        tf.reap(second)
    need(codes[0] == -signal.SIGKILL, f"setup: t1's supervisor dies before its stop receipt, exit {codes[0]}")
    sh.af(rp, "run-tasks", "--collect", "--run", body["run"])
    again = sh.af(rp, "run-tasks", "--collect", "--run", body["run"])
    rows = {r.get("task"): r for r in json_lines(again)}
    need(again.returncode == 2 and rows.get("t1", {}).get("result") == "refused" and rows.get("t1", {}).get("attempt") == 1,
         f"the unresolved branch is a refused row with exit 2: exit {again.returncode}, tasks {sorted(rows)}")


def test_fanout_continue_keeps_the_collected_rows_on_stdout_when_a_later_step_fails(af_bin: Path, tmp_path: Path):
    """S3: `continue --clear-stale-lock` from the leader collects (a close is appended), then fails the location check.
    The close is durable, so it is on stdout as a `collected` line before the error; the exit code stays 2."""
    rp, body = fan_stopped(af_bin, tmp_path, ERR + DEFAULT_WORKER)
    change_boot(rp, body)
    result = sh.cont(rp, body["run"], "--clear-stale-lock")
    need(result.returncode == 2, f"the later error keeps exit 2: exit {result.returncode}")
    need(bool(result.stderr.strip()), "the error is still on stderr: False")
    rows = [r for r in json_lines(result) if "collected" in r]
    need(len(rows) == 1 and isinstance(rows[0]["collected"], list), f"one stdout line with a collected array: {len(rows)} lines")
    got = [(r.get("task"), r.get("attempt"), r.get("result")) for r in rows[0]["collected"]]
    need(got == [("t1", 1, "closed")], f"the collected line holds exactly t1's close: {len(got)} rows, match {got == [('t1', 1, 'closed')]}")
    expect_close(rp, body, "task.failed", {"cause": "unknown"})


def test_fanout_continue_error_path_survives_a_failing_stdout(af_bin: Path, tmp_path: Path):
    """S3': the collected line is written on a failing stdout (/dev/full): the write is best-effort, never a panic
    (release is panic=abort, so a panic would be a signal and lose the original error and exit code)."""
    rp, body = fan_stopped(af_bin, tmp_path, ERR + DEFAULT_WORKER)
    change_boot(rp, body)
    with open("/dev/full", "w") as full:
        result = subprocess.run(
            [str(rp.binary), "continue", "--run", body["run"], "--clear-stale-lock"], cwd=rp.leader,
            env=ih.env(rp.home), stdout=full, stderr=subprocess.PIPE, text=True, timeout=60, check=False)
    need("panicked" not in result.stderr, f"no panic text on stderr: {'panicked' in result.stderr}")
    need(result.returncode >= 0, f"not killed by a signal: exit {result.returncode}")
    need(result.returncode == 2, f"the original error exit code is kept: exit {result.returncode}")
    need("--clear-stale-lock runs inside the run's integration workspace" in result.stderr,
         "the original location error is still on stderr: False")
    warnings = result.stderr.count("could not write the continue report to stdout")
    need(warnings == 1, f"the failed collected write is reported exactly once (the write path ran): {warnings}")


def test_single_continue_keeps_the_collected_row_on_stdout_when_a_later_step_fails(af_bin: Path, tmp_path: Path):
    rp, body = single_stopped(af_bin, tmp_path)
    single_change_boot(rp, body)
    result = sh.cont(rp, body["run"], "--clear-stale-lock")
    need(result.returncode == 2 and bool(result.stderr.strip()), f"the later error keeps exit 2 on stderr: exit {result.returncode}")
    rows = [r for r in json_lines(result) if "collected" in r]
    need(len(rows) == 1 and [r.get("result") for r in rows[0]["collected"]] == ["closed"], f"one collected line with the single close: {len(rows)} lines")
    need(kinds(single_closing(rp, body)) == ["task.failed"], "exactly one close record: False")


# --- no disk read on a boot change: the generation parent (journal, handoff, checkout) is unreadable --------------

def break_generation(rp, body, task: str | None):
    """Replace the generation's parent directory (journal + checkout) by a regular file: every read below it fails,
    for root too. Returns the undo."""
    rows = [r for r in sh.records(rp, body["run"]) if r["type"] == "managed.allocated" and (task is None or r.get("task") == task)]
    need(len(rows) == 1, f"setup: {len(rows)} allocations")
    parent = Path(rows[0]["payload"]["path"]).parent
    moved = parent.with_name(parent.name + ".moved")
    parent.rename(moved)
    parent.write_text("not a directory")

    def undo():
        if parent.is_file():
            parent.unlink()
        if moved.exists() and not parent.exists():
            moved.rename(parent)
    return undo


def test_fanout_a_boot_change_close_never_reads_the_generation_even_when_it_is_unreadable(af_bin: Path, tmp_path: Path):
    """The boot-change close does not depend on reading the generation: with its parent directory (journal, checkout)
    replaced by a regular file, the close still happens exactly once. This catches a regression that makes the close
    need a read; it does not catch one that reads and discards the result (memo §7a, known test limit)."""
    rp, body = fan_stopped(af_bin, tmp_path, ERR + DEFAULT_WORKER)
    change_boot(rp, body)
    undo = break_generation(rp, body, "t1")
    try:
        first = sh.af(rp, "run-tasks", "--collect", "--run", body["run"], "--task", "t1")
        report = first_report(first)
        need(first.returncode == 2 and report is not None and report.get("result") == "closed", f"the close is a closed report with exit 2: exit {first.returncode}")
        sh.cont(rp, body["run"])
        sh.af(rp, "run-tasks", "--collect", "--run", body["run"])
        expect_close(rp, body, "task.failed", {"cause": "unknown"})
    finally:
        undo()


def test_single_a_boot_change_close_never_reads_the_generation_even_when_it_is_unreadable(af_bin: Path, tmp_path: Path):
    """The boot-change close does not depend on reading the generation: with its parent directory (journal, checkout)
    replaced by a regular file, the close still happens exactly once. This catches a regression that makes the close
    need a read; it does not catch one that reads and discards the result (memo §7a, known test limit)."""
    rp, body = single_stopped(af_bin, tmp_path)
    single_change_boot(rp, body)
    undo = break_generation(rp, body, None)
    try:
        first = sh.af(rp, "run-tasks", "--collect", "--run", body["run"])
        report = first_report(first)
        need(first.returncode == 2 and report is not None and report.get("result") == "closed", f"the close is a closed report with exit 2: exit {first.returncode}")
        sh.cont(rp, body["run"])
        need(kinds(single_closing(rp, body)) == ["task.failed"], f"closing records (kinds): {kinds(single_closing(rp, body))}, expected exactly one task.failed")
        need(single_closing(rp, body)[0]["payload"] == {"cause": "unknown"}, "the close's cause is unknown: False")
        single_expect_no_close_other_than_failed(rp, body)
    finally:
        undo()


def single_expect_no_close_other_than_failed(rp, body) -> None:
    for kind in ("managed.collected", "managed.applied"):
        need(count(rp, body, kind, None) == 0, f"{count(rp, body, kind, None)} {kind} records, expected 0")


@pytest.mark.parametrize(
    "refusal",
    [
        {"interrupted": True},
        {"escaped": True},
        {"output_truncated": True},
        {"spawn_errno": 2},
    ],
    ids=["interrupted", "escaped", "output_truncated", "spawn_errno"],
)
def test_fanout_lone_refused_receipt_surfaces_abort_only_and_abort_closes_run(
    af_bin: Path, tmp_path: Path, refusal: dict
):
    """Issue #148 (INV-9): a lone kept fan-out branch holding a quiescent collector-refused receipt surfaces abort_only in af status, continue leaves it unclosed, and af abort closes the run cleanly."""
    rp, body = fan_stopped(af_bin, tmp_path, ERR + "own()\nfinish()\n")
    edit_stop(rp, body, **refusal)
    sh.cont(rp, body["run"])
    expect_no_close(rp, body)

    status_res = sh.af(rp, "status")
    need(status_res.returncode == 0, f"status exit {status_res.returncode}")
    rows = sh.report(status_res)["runs"]
    [row] = [r for r in rows if r["run"] == body["run"]]
    need(row["active"] is True, "run must be active before abort")
    need(
        row["decision"] == {"decision": "blocked", "reason": "unknown_unresolved"},
        f"unexpected decision {row['decision']}",
    )
    need(row["recovery"]["class"] == "abort_only", f"expected abort_only, got {row['recovery'].get('class')}")
    need(row["recovery"]["exits"] == ["abort"], f"expected [abort], got {row['recovery'].get('exits')}")
    need(row["recovery"]["state"] == "managed_unknown", f"expected managed_unknown, got {row['recovery'].get('state')}")

    sh.cont(rp, body["run"])
    expect_no_close(rp, body)

    aborted = sh.af(rp, "abort", "--run", body["run"])
    need(aborted.returncode == 0, f"abort exit {aborted.returncode}")
    after_res = sh.af(rp, "status")
    need(after_res.returncode == 0, f"post-abort status exit {after_res.returncode}")
    after_rows = sh.report(after_res)["runs"]
    [after_row] = [r for r in after_rows if r["run"] == body["run"]]
    need(after_row["active"] is False, "run must be inactive after abort")
