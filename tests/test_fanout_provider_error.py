"""`parallel@1`: a branch worker's `provider.error` closes its generation (proposal
`docs/design/proposals/parallel-fanout.md` §10.5, 2026-11-14).

Before: a worker result with a provider error made the branch collection return Unknown *without a record* — no
`task.failed`, so the branch stayed running forever; the run said ``blocked(provider_unavailable)`` with a
``[continue]`` that could never launch anything (the error counter only clears on a new attempt, and there was none).
Now, after the original supervisor's quiescent stop receipt and the controller's own signal/timeout cause:

- a consuming category (G-P1: ``context_limit``·``max_output_tokens``·``invalid_output``) is
  ``task.failed{cause: <category>}`` and the branch retries with a new attempt (counted against ``max_attempts``);
- any other category is ``task.unknown{reason: provider_error}`` — that generation only, nothing published, no new
  attempt, ``blocked(unknown_unresolved)`` with the abort-only recovery (an automatic provider retry of a worker is
  a separate design);
- the attempt is never a candidate, even when the worker exited 0 with a valid handoff.

The worker is a *claude* fixture (``af run-tasks --provider claude``): only the Claude adapter observes
``provider.error`` from a worker's stdout. It prints the host's structured error result line and exits. No model
is called. Read here: the ledger, ``continue``/``status``/``run-tasks`` reports. Nothing here imports the
implementation.
"""

from __future__ import annotations

import json
import os
import signal
import subprocess
from pathlib import Path

import pytest

import install_helpers as ih
import managed_helpers as mh
import start_helpers as sh
import verify_helpers as vh

import test_parallel as tp

# The Claude host's error result line (structured fields only, design §5 provider.error rule (i)).
ERROR = '''
def error(kind):
    print(json.dumps({"type": "result", "subtype": "success", "is_error": True, "error": kind}), flush=True)
'''


def setup(af_bin: Path, tmp_path: Path, worker: str, *, before_start=None):
    pins = tmp_path / "fixture-bin"
    pins.mkdir(parents=True, exist_ok=True)
    for name in ("codex", "claude"):
        pin = pins / name
        pin.write_text(tp.COMBINED)
        pin.chmod(0o755)
    files = {"worker.py": tp.WORKER + ERROR + worker, "gate.py": tp.GATE_OK, **tp.BASE_FILES}
    rp = sh.setup(af_bin, tmp_path, files=files,
                  install_args=("--toolchain", f"codex={pins / 'codex'}", "--toolchain", f"claude={pins / 'claude'}"))
    sh.write(rp.leader / ".agent-flow" / "profiles" / f"{vh.PROFILE}.yaml",
             vh.profile_yaml([vh.gate("test", ["python3", "gate.py"])], judge_inputs=["gate.py"]))
    if before_start is not None:
        before_start(rp)
    body, _ = sh.ok_start(rp, "--managed", "--profile", vh.PROFILE, "--model", "worker=claude:claude-sonnet-5-5",
                          "--spec", str(sh.spec_file(rp, tp.SPEC)), composition="parallel@1")
    sh.commit_spec(rp, sh.ws_of(body))
    first = sh.cont(rp, body["run"])
    assert first.returncode == 0, first.stdout + first.stderr
    tp.to_spawn(rp, body)
    return rp, body


def launch(rp, body, task: str, extra: dict | None = None) -> subprocess.Popen:
    return subprocess.Popen([str(rp.binary), "run-tasks", "--run", body["run"], "--provider", "claude", "--task", task],
                            cwd=rp.leader, env=ih.env(rp.home, {"GIT_DIR": str(rp.common), "GIT_WORK_TREE": str(rp.leader), **(extra or {})}),
                            stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True, start_new_session=True)


def run_branch(rp, body, task: str) -> int:
    return tp.done_with(launch(rp, body, task))[0]


def run_both(rp, body) -> int:
    """Both first branches launched, the healthy one first and observed started (a branch that is Unknown holds
    every later launch, so two Popen calls in a row would race the healthy branch's launch)."""
    second = launch(rp, body, "t2")
    tp.wait(lambda: tp.of_task(rp, body, "worker.started", "t2"))
    first = launch(rp, body, "t1")
    first_rc = tp.done_with(first)[0]
    assert tp.done_with(second)[0] == 0
    return first_rc


def causes(rp, body, kind: str, task: str) -> list[tuple[int, dict]]:
    return [(r["attempt"], r["payload"]) for r in tp.of_task(rp, body, kind, task)]


def fail_t1_once(kind: str, tail: str = "raise SystemExit(1)") -> str:
    """t1's first attempt reports `kind` and ends as `tail`; every other attempt and t2 work normally."""
    return f'''
if TASK == "t1" and ATTEMPT == 1:
    own()
    finish()
    error({kind!r})
    {tail}
own()
finish()
'''


def test_a_consuming_error_fails_the_branch_which_retries_and_the_run_reaches_done(af_bin: Path, tmp_path: Path):
    rp, body = setup(af_bin, tmp_path, fail_t1_once("context_limit"))
    assert run_both(rp, body) == 2, "a consuming close is a closed, unresolved branch (exit 2)"
    assert tp.of_task(rp, body, "provider.error", "t1"), "the worker's error is observed"
    assert causes(rp, body, "task.failed", "t1") == [(1, {"cause": "context_limit"})]
    assert not tp.of_task(rp, body, "task.published", "t1")
    assert not tp.of_task(rp, body, "task.unknown", "t1")
    resumed = sh.cont(rp, body["run"])
    assert tp.decision(resumed) == {"decision": "spawn"}, resumed.stdout + resumed.stderr
    reserved = [(r["payload"]["attempt"], r["payload"]["cause"]) for r in tp.of_task(rp, body, "attempt.reserved", "t1")]
    assert reserved == [(1, "initial"), (2, "retry")], "a consuming error is a counted retry"
    assert run_branch(rp, body, "t1") == 0
    finished = sh.cont(rp, body["run"])
    # Both branches are published, verified and integrated; the run's own review needs two reviewers that are not
    # the worker's provider (a claude worker leaves one), which is unrelated to this guard.
    assert [(r["attempt"], r["payload"]["candidate"] != "") for r in tp.of_task(rp, body, "task.published", "t1")] == [(2, True)]
    assert tp.of_task(rp, body, "task.published", "t2") and tp.records(rp, body, "integration.merged"), finished.stdout
    assert tp.decision(finished) != {"decision": "blocked", "reason": "provider_unavailable"}
    tp.evidenced_only_from_receipts(rp, body)


def test_a_consuming_error_with_a_valid_handoff_and_exit_0_is_never_a_candidate(af_bin: Path, tmp_path: Path):
    rp, body = setup(af_bin, tmp_path, fail_t1_once("max_output_tokens", tail="raise SystemExit(0)"))
    run_both(rp, body)
    assert causes(rp, body, "task.failed", "t1") == [(1, {"cause": "max_output_tokens"})]
    assert not tp.of_task(rp, body, "task.published", "t1"), "a worker that reported a provider error publishes nothing"


def test_a_non_consuming_error_is_task_unknown_provider_error_abort_only_and_consumes_nothing(af_bin: Path, tmp_path: Path):
    rp, body = setup(af_bin, tmp_path, fail_t1_once("overloaded"))
    assert run_both(rp, body) == 2, "a non-consuming close is a closed, unresolved branch (exit 2)"
    errors = tp.of_task(rp, body, "provider.error", "t1")
    assert [e["payload"]["category"] for e in errors] == ["overloaded"]
    stopped = [r["payload"] for r in tp.of_task(rp, body, "managed.stopped", "t1")]
    assert len(stopped) == 1 and stopped[0]["quiescent"], stopped
    assert causes(rp, body, "task.unknown", "t1") == [(1, {"reason": "provider_error"})]
    assert not tp.of_task(rp, body, "task.failed", "t1") and not tp.of_task(rp, body, "task.published", "t1")
    resumed = sh.cont(rp, body["run"])
    row = tp.status_row(rp, body)
    assert row["decision"] == {"decision": "blocked", "reason": "unknown_unresolved"}, (row["decision"], resumed.stdout)
    assert row["recovery"]["class"] == "abort_only", row["recovery"]
    assert row["recovery"]["exits"] == ["abort"], row["recovery"]
    assert "provider error closed its generation as unknown" in row["recovery"]["detail"], row["recovery"]
    assert "branch t1: its worker's provider error (overloaded) closed attempt 1 as unknown" in resumed.stdout, resumed.stdout
    # Nothing could ever launch t1 again, and nothing consumed an attempt: abort is the only exit.
    assert [r["payload"]["attempt"] for r in tp.of_task(rp, body, "attempt.reserved", "t1")] == [1]
    assert len(tp.of_task(rp, body, "worker.started", "t1")) == 1
    again = sh.af(rp, "run-tasks", "--run", body["run"], "--provider", "claude", "--task", "t1")
    assert again.returncode == 2
    assert len(tp.of_task(rp, body, "worker.started", "t1")) == 1


def test_a_non_consuming_error_with_exit_0_and_a_valid_handoff_is_never_a_candidate(af_bin: Path, tmp_path: Path):
    rp, body = setup(af_bin, tmp_path, fail_t1_once("rate_limit", tail="raise SystemExit(0)"))
    run_both(rp, body)
    assert causes(rp, body, "task.unknown", "t1") == [(1, {"reason": "provider_error"})]
    assert not tp.of_task(rp, body, "task.published", "t1")


def test_a_consuming_category_outranks_a_non_consuming_one_of_the_same_attempt(af_bin: Path, tmp_path: Path):
    worker = '''
if TASK == "t1" and ATTEMPT == 1:
    error("overloaded")
    error("context_limit")
    raise SystemExit(1)
own()
finish()
'''
    rp, body = setup(af_bin, tmp_path, worker)
    run_both(rp, body)
    assert causes(rp, body, "task.failed", "t1") == [(1, {"cause": "context_limit"})]
    assert not tp.of_task(rp, body, "task.unknown", "t1")


def test_a_signal_the_controller_sees_outranks_a_provider_error(af_bin: Path, tmp_path: Path):
    worker = '''
if TASK == "t1" and ATTEMPT == 1:
    error("overloaded")
    import signal
    os.kill(os.getpid(), signal.SIGKILL)
own()
finish()
'''
    rp, body = setup(af_bin, tmp_path, worker)
    run_both(rp, body)
    assert causes(rp, body, "task.failed", "t1") == [(1, {"cause": "signal"})]
    assert not tp.of_task(rp, body, "task.unknown", "t1")


def test_collecting_a_closed_branch_again_records_nothing_more(af_bin: Path, tmp_path: Path):
    rp, body = setup(af_bin, tmp_path, fail_t1_once("overloaded"))
    run_both(rp, body)
    sh.cont(rp, body["run"])
    settled = [r["seq"] for r in tp.records(rp, body)]
    for _ in range(2):
        sh.af(rp, "run-tasks", "--collect", "--run", body["run"], "--task", "t1")
        sh.cont(rp, body["run"])
    again = tp.records(rp, body)
    new = [r["type"] for r in again if r["seq"] not in settled]
    assert not [t for t in new if t in ("task.unknown", "task.failed", "task.published", "attempt.reserved",
                                        "managed.allocated")], new
    closing = [r for r in again if r["type"] in ("task.unknown", "task.failed") and r.get("task") == "t1"]
    assert len(closing) == 1 and closing[0]["payload"] == {"reason": "provider_error"}, closing


API_RETRY = '''
def api_retry(kind):
    print(json.dumps({"type": "system", "subtype": "api_retry", "error": kind, "retry_delay_ms": 1000}), flush=True)
'''


def test_an_api_retry_the_cli_got_over_does_not_close_the_branch(af_bin: Path, tmp_path: Path):
    """A 529 the CLI retried by itself and then succeeded is an `api_retry` observation, not what ended the worker:
    the branch publishes."""
    worker = API_RETRY + '''
if TASK == "t1" and ATTEMPT == 1:
    api_retry("overloaded")
own()
finish()
'''
    rp, body = setup(af_bin, tmp_path, worker)
    run_both(rp, body)
    assert [e["payload"]["observed_from"] for e in tp.of_task(rp, body, "provider.error", "t1")] == ["api_retry"]
    sh.cont(rp, body["run"])
    assert [r["attempt"] for r in tp.of_task(rp, body, "task.published", "t1")] == [1]
    assert not tp.of_task(rp, body, "task.unknown", "t1") and not tp.of_task(rp, body, "task.failed", "t1")


ASSISTANT = '''
def assistant():
    print(json.dumps({"type": "assistant", "message": {"role": "assistant", "content": []}}), flush=True)
'''


def test_a_worker_that_started_to_answer_and_died_without_a_result_is_a_crash_that_retries(af_bin: Path, tmp_path: Path):
    """The adapter's `response_incomplete` guess (observed from the exit code, §5 rule (iv)) is not something the
    provider reported: the branch is a counted crash that retries, not an abort-only provider error."""
    worker = ASSISTANT + '''
if TASK == "t1" and ATTEMPT == 1:
    assistant()
    raise SystemExit(1)
own()
finish()
'''
    rp, body = setup(af_bin, tmp_path, worker)
    run_both(rp, body)
    errors = tp.of_task(rp, body, "provider.error", "t1")
    assert [(e["payload"]["category"], e["payload"]["observed_from"]) for e in errors] == [("response_incomplete", "exit_code")]
    assert causes(rp, body, "task.failed", "t1") == [(1, {"cause": "crash"})]
    assert not tp.of_task(rp, body, "task.unknown", "t1")
    resumed = sh.cont(rp, body["run"])
    assert tp.decision(resumed) == {"decision": "spawn"}, resumed.stdout
    reserved = [(r["payload"]["attempt"], r["payload"]["cause"]) for r in tp.of_task(rp, body, "attempt.reserved", "t1")]
    assert reserved == [(1, "initial"), (2, "retry")]


def test_an_api_retry_and_then_a_death_without_a_result_is_a_crash(af_bin: Path, tmp_path: Path):
    worker = API_RETRY + ASSISTANT + '''
if TASK == "t1" and ATTEMPT == 1:
    api_retry("overloaded")
    assistant()
    raise SystemExit(1)
own()
finish()
'''
    rp, body = setup(af_bin, tmp_path, worker)
    run_both(rp, body)
    observed = [e["payload"]["observed_from"] for e in tp.of_task(rp, body, "provider.error", "t1")]
    assert observed == ["api_retry", "exit_code"], observed
    assert causes(rp, body, "task.failed", "t1") == [(1, {"cause": "crash"})]
    assert not tp.of_task(rp, body, "task.unknown", "t1")


def test_an_api_retry_alone_and_then_a_plain_exit_1_is_a_crash(af_bin: Path, tmp_path: Path):
    """No assistant line: the adapter observes only the `api_retry`."""
    worker = API_RETRY + '''
if TASK == "t1" and ATTEMPT == 1:
    api_retry("overloaded")
    raise SystemExit(1)
own()
finish()
'''
    rp, body = setup(af_bin, tmp_path, worker)
    run_both(rp, body)
    assert causes(rp, body, "task.failed", "t1") == [(1, {"cause": "crash"})]
    assert not tp.of_task(rp, body, "task.unknown", "t1")


def test_an_api_retry_then_a_terminal_provider_error_with_exit_0_closes_the_branch_unknown(af_bin: Path, tmp_path: Path):
    """The result the provider reported decides, not the earlier retry: `rate_limit` closes the branch even though the
    worker exited 0 with a valid handoff."""
    worker = API_RETRY + '''
if TASK == "t1" and ATTEMPT == 1:
    own()
    finish()
    api_retry("overloaded")
    error("rate_limit")
    raise SystemExit(0)
own()
finish()
'''
    rp, body = setup(af_bin, tmp_path, worker)
    run_both(rp, body)
    assert [e["payload"]["observed_from"] for e in tp.of_task(rp, body, "provider.error", "t1")] == ["api_retry", "result"]
    assert causes(rp, body, "task.unknown", "t1") == [(1, {"reason": "provider_error"})]
    assert not tp.of_task(rp, body, "task.published", "t1")
    resumed = sh.cont(rp, body["run"])
    assert "provider error (rate_limit)" in resumed.stdout, resumed.stdout


@pytest.mark.parametrize("category", ["context_limit", "max_output_tokens", "invalid_output"])
def test_every_consuming_category_fails_the_branch_with_its_own_cause(af_bin: Path, tmp_path: Path, category: str):
    rp, body = setup(af_bin, tmp_path, fail_t1_once(category))
    run_both(rp, body)
    assert causes(rp, body, "task.failed", "t1") == [(1, {"cause": category})]
    assert not tp.of_task(rp, body, "task.unknown", "t1")


def test_a_closed_branch_is_named_beside_whatever_block_comes_first_and_that_blocks_recovery_stands(af_bin: Path, tmp_path: Path):
    """A host commit to the integration workspace makes `int_moved` (exits git / continue) the block the run shows.
    The block keeps its own class and exits (restoring the head and a confirmed revision can still release the closed
    branch); every detail names the branch a provider error closed Unknown and where the run ends unless it is released."""
    rp, body = setup(af_bin, tmp_path, fail_t1_once("overloaded"))
    run_both(rp, body)
    ws = sh.ws_of(body)
    rp.commit(ws, "host.txt", "host work\n", "host session commit")
    moved = sh.cont(rp, body["run"])
    assert tp.decision(moved) == {"decision": "blocked", "reason": "int_moved"}, moved.stdout + moved.stderr
    row = tp.status_row(rp, body)
    assert row["recovery"]["class"] == "resume_closed" and row["recovery"]["exits"] == ["git", "continue"], row["recovery"]
    assert "state" not in row["recovery"], row["recovery"]
    assert "unless a SPEC or plan revision gives the branch a new attempt (or drops it)" in row["recovery"]["detail"], row["recovery"]
    assert "branch t1: its worker's provider error (overloaded) closed attempt 1 as unknown" in moved.stdout, moved.stdout
    assert "unless a SPEC or plan revision gives it a new attempt (or drops it)" in moved.stdout, moved.stdout


def test_a_response_incomplete_the_provider_itself_reported_is_not_a_crash(af_bin: Path, tmp_path: Path):
    """The contrast to the adapter's own `exit_code` guess: an error result naming `response_incomplete` is the
    provider's report, a non-consuming category, so the branch closes Unknown even though the worker died."""
    worker = ASSISTANT + '''
if TASK == "t1" and ATTEMPT == 1:
    assistant()
    error("response_incomplete")
    raise SystemExit(1)
own()
finish()
'''
    rp, body = setup(af_bin, tmp_path, worker)
    run_both(rp, body)
    errors = [(e["payload"]["category"], e["payload"]["observed_from"]) for e in tp.of_task(rp, body, "provider.error", "t1")]
    assert errors == [("response_incomplete", "result")], errors
    assert causes(rp, body, "task.unknown", "t1") == [(1, {"reason": "provider_error"})]
    assert not tp.of_task(rp, body, "task.failed", "t1")


def test_a_single_managed_run_with_an_unproven_stop_beside_a_leader_drift_keeps_its_managed_unknown_state(af_bin: Path, tmp_path: Path):
    """Not a fan-out run: the single managed path is unchanged. Its generation has no stop receipt (the supervisor
    died), and a user edit of the leader checkout makes `leader_status_drift` the block the run shows. The recovery
    keeps that block's own class and exits and still carries the `managed_unknown` state and its stop-authority detail,
    as it did before the fan-out rules."""
    rp, body = mh.setup(af_bin, tmp_path, mh.FINISH + '\nPath("ready").write_text(str(os.getpid()))\ntime.sleep(60)\n')
    process = mh.start(rp, body)
    checkout = Path(mh.allocated(rp, body)["path"])
    child = int(mh.wait(lambda: (checkout / "ready").read_text() if (checkout / "ready").exists() else None))
    process.kill()
    process.communicate(timeout=10)
    try:
        (rp.leader / "worker.py").write_text((rp.leader / "worker.py").read_text() + "# a user edit\n")
        drifted = sh.af(rp, "continue", "--run", body["run"], cwd=sh.ws_of(body))
        assert sh.report(drifted)["decision"] == {"decision": "blocked", "reason": "leader_status_drift"}, drifted.stdout
        row = next(r for r in sh.report(sh.af(rp, "status", "--run", body["run"]))["runs"] if r["run"] == body["run"])
        assert row["recovery"]["class"] == "resume_closed" and row["recovery"]["exits"] == ["approve", "git"], row["recovery"]
        assert row["recovery"]["state"] == "managed_unknown", row["recovery"]
        assert "stop authority is unproven" in row["recovery"]["detail"], row["recovery"]
    finally:
        os.kill(child, signal.SIGKILL)


# --- managed-stop-order A' (docs/design/proposals/managed-stop-order.md §3 A', §7): the stop receipt is written LAST --------
#
# Order after the fix: provider.error* -> cost.call -> worker.exited -> managed.stopped (the commit marker). These
# guards assert that CORRECT behaviour and fail on the old order (managed.stopped first). Messages carry only counts,
# kinds, seq, attempt, exit codes and booleans: never ledger payloads, key names or paths (no bare `assert` over records).

W1 = fail_t1_once("overloaded", tail="raise SystemExit(0)")
W2 = '''
if TASK == "t1" and ATTEMPT == 1:
    own()
    finish()
    error("overloaded")
    error("context_limit")
    raise SystemExit(0)
own()
finish()
'''
WORKERS = {"W1": (W1, 1), "W2": (W2, 2)}


def need(ok: bool, message: str) -> None:
    if not ok:
        raise AssertionError(message)


def t1_attempt1(rp, body, kind: str) -> list[dict]:
    return [r for r in tp.of_task(rp, body, kind, "t1") if r.get("attempt") == 1]


def reap(process: subprocess.Popen | None) -> None:
    """Kill the supervisor's whole process group if anything of it is still alive, then reap it (no-op once it exited)."""
    if process is None:
        return
    try:
        os.killpg(process.pid, signal.SIGKILL)
    except (ProcessLookupError, PermissionError):
        pass
    try:
        process.communicate(timeout=10)
    except Exception:
        process.kill()
        process.wait()


def die_at(af_bin: Path, tmp_path: Path, worker: str, seam: dict[str, str]):
    """t2 runs healthy to its end first; t1's supervisor gets the kill seam and must die by SIGKILL at it."""
    rp, body = setup(af_bin, tmp_path, worker)
    first = second = None
    try:
        second = launch(rp, body, "t2")
        tp.wait(lambda: tp.of_task(rp, body, "worker.started", "t2"))
        first = launch(rp, body, "t1", seam)
        code = tp.done_with(first)[0]
        second_code = tp.done_with(second)[0]
        need(second_code == 0, f"t2's supervisor exit {second_code}")
        need(code == -signal.SIGKILL, f"t1's supervisor must die at the seam, exit {code}")
    finally:
        reap(first)
        reap(second)
    return rp, body


def nothing_published(rp, body) -> None:
    for kind in ("task.published", "task.evidenced"):
        n = len(t1_attempt1(rp, body, kind))
        need(n == 0, f"{n} {kind} records for t1 attempt 1")
    n = len(tp.records(rp, body, "integration.merged"))
    need(n == 0, f"{n} integration.merged records")


def final_cost_call(rp, body) -> None:
    n = len([r for r in t1_attempt1(rp, body, "cost.call") if r["payload"].get("status") != "incomplete"])
    need(n == 1, f"{n} final (non-incomplete) cost.call records for t1 attempt 1, expected 1")


def abort_only_unknown(rp, body) -> None:
    # A `continue` first: `status` alone still shows t2's advance (same as test_parallel f2b).
    sh.cont(rp, body["run"])
    row = tp.status_row(rp, body)
    need(row["decision"] == {"decision": "blocked", "reason": "unknown_unresolved"},
         f"decision is unknown_unresolved: {row['decision'] == {'decision': 'blocked', 'reason': 'unknown_unresolved'}}")
    need(row["recovery"]["class"] == "abort_only", f"recovery is abort_only: {row['recovery']['class'] == 'abort_only'}")
    need(row["recovery"].get("state") == "managed_unknown", f"state is managed_unknown: {row['recovery'].get('state') == 'managed_unknown'}")


def test_a_supervisor_that_dies_between_two_provider_errors_leaves_no_stop_receipt_and_publishes_nothing(af_bin: Path, tmp_path: Path):
    rp, body = die_at(af_bin, tmp_path, W2, {"AF_TEST_KILL_AFTER": "provider.error"})
    n_errors = len(t1_attempt1(rp, body, "provider.error"))
    need(n_errors == 1, f"{n_errors} provider.error records for t1 attempt 1, expected 1 (the seam fires after the first)")
    n_stop = len(t1_attempt1(rp, body, "managed.stopped"))
    need(n_stop == 0, f"{n_stop} managed.stopped records for t1 attempt 1, expected 0 (the stop receipt is written last)")
    nothing_published(rp, body)
    abort_only_unknown(rp, body)


@pytest.mark.parametrize("seam", [{"AF_TEST_KILL_AFTER": "worker.exited"}, {"AF_TEST_KILL_BEFORE": "managed.stopped"}],
                         ids=["after_worker_exited", "before_managed_stopped"])
@pytest.mark.parametrize("which", ["W1", "W2"])
def test_a_supervisor_that_dies_with_everything_but_the_stop_receipt_written_leaves_no_stop(af_bin: Path, tmp_path: Path, which: str, seam: dict[str, str]):
    worker, expected = WORKERS[which]
    rp, body = die_at(af_bin, tmp_path, worker, seam)
    n_errors = len(t1_attempt1(rp, body, "provider.error"))
    need(n_errors == expected, f"{n_errors} provider.error records for t1 attempt 1, expected {expected} (all of the worker's errors)")
    n_exited = len(t1_attempt1(rp, body, "worker.exited"))
    need(n_exited == 1, f"{n_exited} worker.exited records for t1 attempt 1, expected 1")
    n_stop = len(t1_attempt1(rp, body, "managed.stopped"))
    need(n_stop == 0, f"{n_stop} managed.stopped records for t1 attempt 1, expected 0")
    final_cost_call(rp, body)
    nothing_published(rp, body)
    abort_only_unknown(rp, body)


@pytest.mark.parametrize("which", ["W1", "W2"])
def test_a_supervisor_that_dies_right_after_the_stop_receipt_is_closed_by_continue_from_its_recorded_errors(af_bin: Path, tmp_path: Path, which: str):
    worker, expected = WORKERS[which]
    rp, body = die_at(af_bin, tmp_path, worker, {"AF_TEST_KILL_AFTER": "managed.stopped"})
    n_errors = len(t1_attempt1(rp, body, "provider.error"))
    need(n_errors == expected, f"precondition: {n_errors} provider.error records for t1 attempt 1, expected {expected} before any follow-up")
    n_stop = len(t1_attempt1(rp, body, "managed.stopped"))
    need(n_stop == 1, f"precondition: {n_stop} managed.stopped records for t1 attempt 1, expected 1")
    final_cost_call(rp, body)
    # What the run actually reaches once the stop receipt is closed from the recorded errors: W1's non-consuming error
    # closes as task.unknown (blocked: unknown_unresolved, exit 2); W2's consuming error closes as task.failed (retry: spawn, exit 0).
    want_rc, want_decision = (2, {"decision": "blocked", "reason": "unknown_unresolved"}) if which == "W1" else (0, {"decision": "spawn"})
    for i in range(2):
        result = sh.cont(rp, body["run"])
        need(result.returncode == want_rc, f"continue #{i + 1}: exit {result.returncode}, expected {want_rc}")
        first_line = result.stdout.splitlines()[0] if result.stdout else ""
        try:
            report = json.loads(first_line)
        except ValueError:
            report = None
        need(isinstance(report, dict), f"continue #{i + 1}: first stdout line is a JSON object: False")
        need("error" not in report, f"continue #{i + 1}: report carries an error: True")
        need(report.get("decision") == want_decision, f"continue #{i + 1}: decision differs from the expected {want_decision}")
        collected = sh.af(rp, "run-tasks", "--collect", "--run", body["run"], "--task", "t1")
        need(collected.returncode == 0, f"run-tasks --collect #{i + 1}: exit {collected.returncode}, expected 0")
        try:
            got = json.loads(collected.stdout.splitlines()[0]).get("result")
        except (ValueError, IndexError, AttributeError):
            got = None
        need(got == "already_collected", f"run-tasks --collect #{i + 1}: result is already_collected: False")
    nothing_published(rp, body)
    n_errors = len(t1_attempt1(rp, body, "provider.error"))
    need(n_errors == expected, f"{n_errors} provider.error records after the follow-ups, expected {expected}")
    closed = [r for r in tp.records(rp, body) if r.get("task") == "t1" and r.get("attempt") == 1 and r["type"] in ("task.unknown", "task.failed")]
    if which == "W1":
        need([r["type"] for r in closed] == ["task.unknown"], f"closing records for t1 attempt 1 (kinds): {[r['type'] for r in closed]}")
        need(closed[0]["payload"] == {"reason": "provider_error"}, "task.unknown reason is provider_error: False")
        need([r["attempt"] for r in tp.of_task(rp, body, "attempt.reserved", "t1")] == [1], "a non-consuming error reserves no new attempt")
    else:
        need([r["type"] for r in closed] == ["task.failed"], f"closing records for t1 attempt 1 (kinds): {[r['type'] for r in closed]}")
        need(closed[0]["payload"] == {"cause": "context_limit"}, "task.failed cause is context_limit: False")
        categories = [r["payload"].get("category") for r in t1_attempt1(rp, body, "provider.error")]
        need(categories == ["overloaded", "context_limit"], f"provider.error categories for t1 attempt 1 (in order): {categories}, expected ['overloaded', 'context_limit']")
        reserved = [r["attempt"] for r in tp.of_task(rp, body, "attempt.reserved", "t1")]
        need(reserved == [1, 2], f"attempt.reserved attempts for t1: {reserved}")
