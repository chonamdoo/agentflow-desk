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


def setup(af_bin: Path, tmp_path: Path, worker: str):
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
             vh.profile_yaml([vh.gate("test", ["python3", "gate.py"])]))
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


def run_both(rp, body) -> None:
    """Both first branches launched, the healthy one first and observed started (a branch that is Unknown holds
    every later launch, so two Popen calls in a row would race the healthy branch's launch)."""
    second = launch(rp, body, "t2")
    tp.wait(lambda: tp.of_task(rp, body, "worker.started", "t2"))
    first = launch(rp, body, "t1")
    tp.done_with(first)
    assert tp.done_with(second)[0] == 0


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
    run_both(rp, body)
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
    run_both(rp, body)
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


class KnownGapFalseCandidate(AssertionError):
    """Raised only by the known-gap guard's final check, so its `xfail(raises=…)` never hides a broken precondition."""


def expect_followup(result: subprocess.CompletedProcess[str], what: str, *, results: tuple[str, ...] = ()) -> None:
    """A follow-up CLI call of the known-gap guard answered as intended (a plain AssertionError otherwise, never
    `KnownGapFalseCandidate`, so a broken CLI call fails the strict xfail instead of hiding inside it). Messages carry
    only the exit code, the key count and fixed-key booleans, never output text or key names (it may carry ledger payloads)."""
    first = result.stdout.splitlines()[0] if result.stdout else ""
    try:
        report = json.loads(first)
    except ValueError:
        report = None
    if not isinstance(report, dict):
        raise AssertionError(f"{what}: exit {result.returncode}, the first output line is not a JSON report")
    if "error" in report or result.returncode not in (0, 2):
        raise AssertionError(
            f"{what}: exit {result.returncode}, {len(report)} keys; has_error={'error' in report}, "
            f"has_decision={isinstance(report.get('decision'), dict)}, has_result={'result' in report}")
    # `continue` here ends blocked (exit 2, no reviewer in the fixture) with a decision; `--collect` answers `result`.
    if results:
        if report.get("result") not in results or result.returncode != 0:
            got = report.get("result")
            raise AssertionError(f"{what}: exit {result.returncode}, result is {type(got).__name__}, one of the expected values: {got in results}")
    elif not isinstance(report.get("decision"), dict):
        raise AssertionError(f"{what}: exit {result.returncode}, no decision in the report ({len(report)} keys; has_decision={isinstance(report.get('decision'), dict)}, has_result={'result' in report}, has_error={'error' in report})")


@pytest.mark.xfail(strict=True, raises=KnownGapFalseCandidate, reason="§10.5 남은 틈: managed.stopped 뒤 supervisor crash → 오류 worker 산출물이 후보·통합됨 (harness PREREG d)")
def test_a_supervisor_that_dies_after_the_stop_receipt_leaves_no_false_candidate_known_gap(af_bin: Path, tmp_path: Path):
    """Pre-registered RED guard (`crates/af-core/src/next/HARNESS-PREREG.md` §4; proposal §10.5 "남은 틈").

    The supervisor appends `managed.stopped`, then each `provider.error`, then `cost.call`, then `worker.exited` as
    separate appends. If it dies right after `managed.stopped` (the `AF_TEST_KILL_AFTER=managed.stopped` seam, given
    to t1's supervisor only), only the quiescent stop receipt is left. `collect_branch` then sees no provider error
    and, the worker having exited 0 with a valid handoff, publishes a candidate: a false candidate for a worker that
    reported a provider error. The rule "a worker that reported a provider error is never a candidate" holds only
    when that record exists. This asserts the CORRECT behaviour and is expected to fail on current code."""
    rp, body = setup(af_bin, tmp_path, fail_t1_once("overloaded", tail="raise SystemExit(0)"))
    second = launch(rp, body, "t2")
    tp.wait(lambda: tp.of_task(rp, body, "worker.started", "t2"))
    first = launch(rp, body, "t1", {"AF_TEST_KILL_AFTER": "managed.stopped"})
    code, _, _ = tp.done_with(first)
    second_code = tp.done_with(second)[0]
    # No bare `assert` over records or CLI output below: pytest's assertion rewriting would print the evaluated
    # expressions (payloads, stdout). Messages carry only counts, kinds, seq, attempt and exit codes.
    if second_code != 0:
        raise AssertionError(f"t2's supervisor exit {second_code}")
    if code != -signal.SIGKILL:
        raise AssertionError(f"t1's supervisor must die at the seam, exit {code}")
    stopped = [r["payload"] for r in tp.of_task(rp, body, "managed.stopped", "t1")]
    stop_ok = len(stopped) == 1 and bool(stopped[0]["quiescent"]) and stopped[0].get("exit_code") == 0
    if not stop_ok:
        raise AssertionError(
            f"precondition: t1 has {len(stopped)} managed.stopped, first quiescent={bool(stopped[0]['quiescent']) if stopped else None}, "
            f"exit_code_zero={stopped[0].get('exit_code') == 0 if stopped else None}")
    # A fix that writes provider.error before managed.stopped trips this precondition by design; the message names the seam.
    n_error = len(tp.of_task(rp, body, "provider.error", "t1"))
    if n_error:
        raise AssertionError(f"precondition: the seam (after managed.stopped) hit after provider.error ({n_error} records)")
    n_exited = len(tp.of_task(rp, body, "worker.exited", "t1"))
    if n_exited:
        raise AssertionError(f"precondition: the seam (after managed.stopped) hit after worker.exited ({n_exited} records)")
    followups = []
    for i in range(2):
        followups.append((sh.cont(rp, body["run"]), f"continue #{i + 1}", ()))
        followups.append((
            sh.af(rp, "run-tasks", "--collect", "--run", body["run"], "--task", "t1"),
            f"run-tasks --collect #{i + 1}", ("collected", "already_collected")))
    followups.append((sh.cont(rp, body["run"]), "continue #3", ()))
    ledger = [(r["seq"], r["type"], r.get("attempt")) for r in tp.records(rp, body) if r.get("task") == "t1"]
    published = [r for r in tp.of_task(rp, body, "task.published", "t1") if r["attempt"] == 1]
    if published:
        # Only here do the follow-ups matter: an unexpected CLI error after the false publish must fail the strict
        # xfail as an error, not hide inside the XFAIL. When nothing is published the test XPASSes (strict: the gap is fixed).
        for result, what, results in followups:
            expect_followup(result, what, results=results)
        raise KnownGapFalseCandidate(
            "a worker that reported a provider error (overloaded) became a candidate because the supervisor died after "
            f"managed.stopped and before provider.error; t1 records after collection (seq, kind, attempt): {ledger}")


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
