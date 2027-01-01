"""A managed worker the time limit stopped, which then exits 0 (proposal
`docs/design/proposals/managed-timeout-exit0.md`, orchestrate-mode §8 known defect (a)).

The supervisor (`af-sandbox` `supervise`) sends SIGTERM to the worker's group when the time limit expires and records
`managed.stopped{timed_out: true}`. The defect (fixed by A1 on this branch): a worker that handled SIGTERM and exited 0
got `worker.exited{cause: completed}` from `managed.rs` `worker_exit_cause`, which did not look at `timed_out`
(main `3016208` records `completed`; this branch records `unknown`). `completed` is a success observation (`af-core`
`next.rs` `succeed` resets the same attempt's provider-error counter). The worker here has already committed work and
written a final handoff before it blocks: a partial product that looks like a candidate.

What must hold (the cause assertion was RED on main `3016208`, before fix A1; the rest was already true there and is pinned so
a fix keeps it). Each test ends with the cause assertion, so every other assertion has already been exercised when it fails:
- the partial product is never a candidate: single path — no `managed.applied`, `blocked(unknown_unresolved)` with the
  abort-only recovery; fan-out — `task.failed{cause: timeout}`, no `task.published` for that attempt, and the run
  carries on (`spawn`, never a run-level `provider_unavailable`);
- LAST assertion, the only one that was RED on main: `worker.exited.cause` is `unknown` for a timed-out stop (the chosen fix A1;
  never `completed`).
Decisions are compared by their `decision` and `reason` fields only, never as whole dicts, so extra keys a real block
carries (category, retry_after, exhausted, ...) cannot hide it.

Two providers, because only the Claude adapter reads `provider.error` from a worker's stdout (`af-host` `collect`):
- `codex`: no provider error exists; the cause and the Decision are pinned;
- `claude`: before it blocks the worker prints a NON-consuming provider error result line (`overloaded`), so the stop
  carries exactly one `provider.error`. That is the case where `completed` would reset the error counter. Single path:
  the error is kept and the run stays `unknown_unresolved`/`abort_only` (never `provider_unavailable`). Fan-out: the
  branch's error is closed by `task.failed{timeout}`, the run-level check ignores a branch worker's slot, the run is not
  blocked at `provider_unavailable` (the failure mode of the withdrawn `0282280`), and attempt 2 of the same branch is
  launched and published (all of this before the cause assertion).

Two modes (the time limit is 3600 s in `managed.rs` `launch`):
- seam mode (the default; needs `AF_SEAM_BIN`): the test seam `AF_TEST_MANAGED_TIMEOUT_S=15` (proposal §4.2) shortens
  the limit. The seam exists only in a binary built with the default-off `test-seams` feature of af-cli (§4.2.1, S2):
  `cargo build --release --locked --target x86_64-unknown-linux-musl --features af-cli/test-seams`, then copy the
  binary out (the next default build overwrites the same path) and name the copy with `AF_SEAM_BIN` (an absolute path).
  Without `AF_SEAM_BIN` the seam-mode tests are skipped on a developer machine and FAIL under CI (`CI` set to a non-empty value
  other than 0/false/no/off, case-insensitive; GitHub sets `CI=true`: not running them is not passing them); either message says how to build it. The file must contain
  the seam's name (else the test fails: not a feature build). The seam binary is installed into each fixture repo; the
  default `AF_BIN` binary is not used for these tests.
- real-time mode (`AF_E2E_REAL_TIME_LIMIT=1`, wins when both are set): no seam, the default `AF_BIN` binary and the real
  3600 s limit (about an hour per test).
The always-on guard `tests/test_test_seams.py` checks that the default `AF_BIN` binary has no seam reader at all. The
scanner unit tests (`tests/test_timeout_exit0_scan.py`) are always on too.

The fixture worker blocks SIGTERM (`pthread_sigmask`) before any work, so neither the worker nor the git children it
forks (they inherit the blocked mask) die of the supervisor's group-wide SIGTERM during the work. `hold()` installs the
handler (`os._exit(0)`) and then unblocks: a SIGTERM that arrived during the work is delivered at once and the worker
exits 0; otherwise it exits 0 from the handler when the SIGTERM comes. The seam limit (15 s) is far above the work (a
few local git commits), so the worker is stopped while it blocks; if the work still outlasted limit plus the 1 s grace
the worker would be SIGKILLed, which the precondition reports separately.

No model is called. Messages carry only counts, kinds, exit codes and booleans: never ledger payloads or paths.
"""
from __future__ import annotations

import os
import signal
import subprocess
import time
from collections.abc import Mapping
from pathlib import Path

import pytest

import install_helpers as ih
import managed_helpers as mh
import start_helpers as sh

import test_fanout_provider_error as fpe
import test_managed_stop_order as so
import test_parallel as tp

SEAM = "AF_TEST_MANAGED_TIMEOUT_S"
REAL = os.environ.get("AF_E2E_REAL_TIME_LIMIT") == "1"
BUILD_SEAMS = ("cargo build --release --locked --target x86_64-unknown-linux-musl --features af-cli/test-seams "
               "&& cp target/x86_64-unknown-linux-musl/release/af <absolute path> (then set AF_SEAM_BIN to that path)")
# The wait for the supervisor's end: the real limit plus its grace and collection, or a budget well above the seam limit.
SEAM_LIMIT_S = 15
WAIT_S = 3600 + 240 if REAL else 120
LIMIT_ENV = {} if REAL else {SEAM: str(SEAM_LIMIT_S)}


def ci_requires_seam_bin(env: Mapping[str, str]) -> bool:
    """True under CI (GitHub sets ``CI=true``): any non-empty value except an explicit false (0, false, no, off)."""
    value = env.get("CI", "").strip().lower()
    return value not in ("", "0", "false", "no", "off")


def seam_bin_unset_outcome(env: Mapping[str, str]) -> tuple[str, str]:
    """What to do when ``AF_SEAM_BIN`` is unset in seam mode: ``("fail", message)`` under CI (not running these tests is
    not passing them), else ``("skip", message)`` (a developer machine without the feature build)."""
    if ci_requires_seam_bin(env):
        return ("fail", f"CI is set but AF_SEAM_BIN is not: these end-to-end tests did not run, and not running them is "
                        f"not passing them. Build the feature binary and name it: {BUILD_SEAMS}. The CI pytest jobs "
                        "download it from the build-linux-x64 job's af-linux-x64-seams artifact")
    return ("skip", f"seam mode needs AF_SEAM_BIN, a binary built with the test-seams feature: {BUILD_SEAMS}; "
                    "or set AF_E2E_REAL_TIME_LIMIT=1 for the real 3600 s limit with the default AF_BIN")


@pytest.fixture(scope="session")
def limit_bin(request: pytest.FixtureRequest) -> Path:
    """The binary these tests run: the default ``AF_BIN`` in real-time mode, else the feature build ``AF_SEAM_BIN``."""
    if REAL:
        return request.getfixturevalue("af_bin")
    configured = os.environ.get("AF_SEAM_BIN", "")
    if not configured:
        action, message = seam_bin_unset_outcome(os.environ)
        (pytest.fail if action == "fail" else pytest.skip)(message)
    path = Path(configured)
    if not path.is_absolute():
        pytest.fail(f"AF_SEAM_BIN must be an absolute path, got {configured!r}")
    if not (path.is_file() and os.access(path, os.X_OK)):
        pytest.fail(f"AF_SEAM_BIN does not name an executable file: {path}")
    if SEAM.encode() not in path.read_bytes():
        pytest.fail(f"AF_SEAM_BIN is not a feature build: it does not contain {SEAM}. Build it with: {BUILD_SEAMS}")
    return path


@pytest.mark.parametrize(("env", "action"), (
    ({}, "skip"),
    ({"CI": ""}, "skip"),
    ({"CI": "false"}, "skip"),
    ({"CI": "0"}, "skip"),
    ({"CI": "true"}, "fail"),
    ({"CI": "TRUE"}, "fail"),
    ({"CI": "1"}, "fail"),
    ({"CI": "yes"}, "fail"),
), ids=("unset", "empty", "false", "zero", "true", "TRUE", "one", "yes"))
def test_missing_seam_bin_fails_under_ci_and_skips_locally(env: dict[str, str], action: str):
    """Always on, no binary: the decision for an unset AF_SEAM_BIN (CI must not pass by not running the e2e)."""
    got, message = seam_bin_unset_outcome(env)
    assert got == action
    assert "AF_SEAM_BIN" in message and "--features af-cli/test-seams" in message
    if action == "fail":
        assert "not passing" in message


# SIGTERM is BLOCKED for the whole work phase, before any work (the supervisor sends it to the worker's whole process
# group; a blocked mask is inherited by forked/exec'd git children, so they survive too). `hold()` installs the handler
# and unblocks: a SIGTERM that is already pending is delivered at once (the worker exits 0), otherwise the handler
# exits 0 when it comes (it runs in the main thread, out of `time.sleep`). The work before `hold()` is a few local git
# commits.
GUARD = '''
import signal as _signal
_signal.pthread_sigmask(_signal.SIG_BLOCK, {_signal.SIGTERM})
def _on_term(*_):
    os._exit(0)
def hold():
    _signal.signal(_signal.SIGTERM, _on_term)
    _signal.pthread_sigmask(_signal.SIG_UNBLOCK, {_signal.SIGTERM})
    print("fixture worker blocks until the time limit", flush=True)
    while True:
        time.sleep(3600)
'''
ERROR_LINE = 'error("overloaded")\n'  # the NON-consuming provider error of the claude variants (ERROR helper: so.ERROR)

PROVIDERS = ["codex", "claude"]


def need(ok: bool, message: str) -> None:
    if not ok:
        raise AssertionError(message)


def reap(process: subprocess.Popen, started, wait_s: float = WAIT_S) -> int | None:
    """Wait for the supervisor; on overrun kill its process group and each worker group ``started()`` names (read
    then: the supervisor starts the worker in a new session, so killing the supervisor leaves it running). If
    ``started()`` raises, the supervisor's group is still killed (and the workers it could not name are not); None."""
    try:
        process.communicate(timeout=wait_s)
        return process.returncode
    except subprocess.TimeoutExpired:
        groups = [process.pid]
        try:
            groups += [r["payload"]["pgid"] for r in started() if r["payload"].get("pgid")]
        except Exception:  # noqa: BLE001 — an unreadable ledger must not leave the supervisor group running
            pass
        for group in groups:
            try:
                os.killpg(group, signal.SIGKILL)
            except (ProcessLookupError, PermissionError):
                pass
        process.communicate(timeout=30)
        return None


def _alive(pid: int) -> bool:
    """A process that has not exited (a zombie nobody reaped yet counts as dead)."""
    try:
        state = Path(f"/proc/{pid}/stat").read_text().rsplit(") ", 1)[1].split()[0]
    except (FileNotFoundError, ProcessLookupError):
        return False
    return state != "Z"


def _wait_dead(pid: int, seconds: float = 10.0) -> bool:
    deadline = time.monotonic() + seconds
    while time.monotonic() < deadline:
        if not _alive(pid):
            return True
        time.sleep(0.05)
    return not _alive(pid)


@pytest.mark.parametrize("named_worker", (False, True), ids=("started-raises", "started-names-a-worker-group"))
def test_reap_kills_the_supervisor_group_on_overrun_even_when_started_fails(tmp_path: Path, named_worker: bool):
    """원장 해당 없음 — 시험 도우미 `reap`의 성질(`docs/design/proposals/managed-timeout-exit0.md`): 감독자가 시간 안에 끝나지 않으면, `started()`가 예외를 던져도(원장 읽기 실패) 감독자 프로세스 그룹은 죽이고 `None`을 돌려준다. `started()`가 이름 붙인 worker 그룹은(읽을 수 있을 때) 함께 죽인다."""
    sleeper_file = tmp_path / "sleeper.pid"
    worker_file = tmp_path / "worker.pid"
    # The "supervisor": a shell with a sleeping child in its own (new-session) group; for the named case it also
    # starts a worker in a further new session, as the real supervisor does.
    script = f"sleep 300 & echo $! > {sleeper_file}; "
    if named_worker:
        script += f"setsid sh -c 'echo $$ > {worker_file}; exec sleep 300' & "
    script += "wait"
    process = subprocess.Popen(["sh", "-c", script], start_new_session=True,
                               stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
    deadline = time.monotonic() + 10
    while time.monotonic() < deadline and not (
            sleeper_file.exists() and sleeper_file.read_text().strip()
            and (not named_worker or (worker_file.exists() and worker_file.read_text().strip()))):
        time.sleep(0.02)
    sleeper = int(sleeper_file.read_text())
    worker = int(worker_file.read_text()) if named_worker else None
    assert _alive(sleeper) and (worker is None or _alive(worker))
    try:
        if named_worker:
            started = lambda: [{"payload": {"pgid": worker}}]  # noqa: E731 — the worker is its own group leader
        else:
            def started():
                raise OSError("unreadable ledger")

        assert reap(process, started, wait_s=0.5) is None
        assert process.poll() is not None, "the supervisor was left running"
        assert _wait_dead(sleeper), "the supervisor's group survived (its child is still alive)"
        if worker is not None:
            assert _wait_dead(worker), "the worker group started() named survived"
    finally:
        for pid in (sleeper, worker):
            if pid is not None and _alive(pid):
                os.kill(pid, signal.SIGKILL)


def stopped_by_the_limit(stops: list[dict]) -> None:
    need(len(stops) == 1, f"precondition: {len(stops)} managed.stopped records, expected 1 "
                          f"(the time limit did not stop the worker within {WAIT_S} s; real limit: {REAL})")
    stop = stops[0]["payload"]
    need(stop["timed_out"] is True, f"precondition: timed_out is {stop['timed_out']!r}, expected True")
    need(stop["signal"] != 9, "precondition: the worker was killed by SIGKILL (the work outlasted the 1 s grace after "
                              "the time limit, or SIGTERM was not handled); expected exit 0 after SIGTERM")
    need(stop["exit_code"] == 0 and stop["signal"] is None,
         f"precondition: exit_code {stop['exit_code']!r}, signal {stop['signal']!r}; expected exit 0 (SIGTERM handled)")
    need(stop["quiescent"] is True, f"precondition: quiescent is {stop['quiescent']!r}")


def unknown_cause(exits: list[dict]) -> None:
    """A1: a stop the time limit caused is never `completed` (a success observation); it is `unknown`."""
    need(len(exits) == 1, f"{len(exits)} worker.exited records, expected 1")
    cause = exits[0]["payload"]["cause"]
    need(cause == "unknown", f"worker.exited.cause is unknown for a worker the time limit stopped: False "
                             f"(completed: {cause == 'completed'}; completed is a success observation that "
                             f"resets the provider-error counter)")


def is_decision(decision: dict, kind: str, reason: str | None = None) -> bool:
    """The Decision's `decision` (and `reason`) fields only: a real block carries more keys than these two."""
    return decision.get("decision") == kind and (reason is None or decision.get("reason") == reason)


def single_row(rp, body) -> dict:
    return next(r for r in sh.report(sh.af(rp, "status", "--run", body["run"]))["runs"] if r["run"] == body["run"])


def count(rp, body, kind: str) -> int:
    return len(mh.records(rp, body, kind))


# --- single path --------------------------------------------------------------------------------------------

@pytest.mark.parametrize("provider", PROVIDERS)
def test_single_managed_worker_stopped_by_the_time_limit_that_exits_0_is_unknown_not_completed(
        limit_bin: Path, tmp_path: Path, monkeypatch, provider: str):
    # The work and a final handoff are already there when the worker blocks: a partial product.
    if provider == "claude":
        # The claude adapter reads the worker's stdout: one NON-consuming provider error, then the block.
        monkeypatch.setattr(so, "W1", GUARD + so.ERROR + mh.FINISH + "\n" + ERROR_LINE + "hold()\n")
        rp, body = so.setup(limit_bin, tmp_path)
    else:
        rp, body = mh.setup(limit_bin, tmp_path, GUARD + mh.FINISH + "\nhold()\n")
    process = subprocess.Popen(
        [str(rp.binary), "run-tasks", "--run", body["run"], "--provider", provider], cwd=rp.leader,
        env=ih.env(rp.home, {"GIT_DIR": str(rp.common), "GIT_WORK_TREE": str(rp.leader), **LIMIT_ENV}),
        stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True, start_new_session=True)
    code = reap(process, lambda: mh.records(rp, body, "worker.started"))
    need(code is not None, f"the supervisor did not end within {WAIT_S} s (real limit: {REAL}; seam {SEAM} not read by this binary?)")
    stopped_by_the_limit(mh.records(rp, body, "managed.stopped"))
    expected_errors = 1 if provider == "claude" else 0
    need(count(rp, body, "provider.error") == expected_errors,
         f"precondition: {count(rp, body, 'provider.error')} provider.error records, expected {expected_errors}")
    # Already true on main: the partial product is never applied, the run stays at the managed Unknown, and only
    # abort is left (never a provider_unavailable that a retry could clear).
    need(count(rp, body, "managed.applied") == 0, "a timed-out generation was applied")
    row = single_row(rp, body)
    need(is_decision(row["decision"], "blocked", "unknown_unresolved"),
         f"decision is unknown_unresolved: {is_decision(row['decision'], 'blocked', 'unknown_unresolved')}; "
         f"provider_unavailable: {is_decision(row['decision'], 'blocked', 'provider_unavailable')}")
    need(row["recovery"]["class"] == "abort_only", f"recovery is abort_only: {row['recovery']['class'] == 'abort_only'}")
    need(count(rp, body, "provider.error") == expected_errors, "a follow-up changed the provider.error count")
    # LAST, and the only assertion that is RED on main.
    unknown_cause(mh.records(rp, body, "worker.exited"))


# --- fan-out ------------------------------------------------------------------------------------------------

@pytest.mark.parametrize("provider", PROVIDERS)
def test_fanout_branch_worker_stopped_by_the_time_limit_that_exits_0_is_unknown_not_completed(
        limit_bin: Path, tmp_path: Path, provider: str):
    error = "    " + ERROR_LINE if provider == "claude" else ""
    worker = GUARD + "if TASK == 't1' and ATTEMPT == 1:\n    own()\n    finish()\n" + error + "    hold()\nown()\nfinish()\n"
    if provider == "claude":
        rp, body = fpe.setup(limit_bin, tmp_path, worker)
    else:
        rp, body = tp.setup(limit_bin, tmp_path, worker=worker)
        tp.to_spawn(rp, body)
    process = subprocess.Popen(
        [str(rp.binary), "run-tasks", "--run", body["run"], "--provider", provider, "--task", "t1"], cwd=rp.leader,
        env=ih.env(rp.home, {"GIT_DIR": str(rp.common), "GIT_WORK_TREE": str(rp.leader), **LIMIT_ENV}),
        stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True, start_new_session=True)
    code = reap(process, lambda: tp.of_task(rp, body, "worker.started", "t1"))
    need(code is not None, f"the supervisor did not end within {WAIT_S} s (real limit: {REAL}; seam {SEAM} not read by this binary?)")

    def attempt1(kind: str) -> list[dict]:
        return [r for r in tp.of_task(rp, body, kind, "t1") if r.get("attempt") == 1]

    stopped_by_the_limit(attempt1("managed.stopped"))
    expected_errors = 1 if provider == "claude" else 0
    need(len(attempt1("provider.error")) == expected_errors,
         f"precondition: {len(attempt1('provider.error'))} provider.error records for t1 attempt 1, expected {expected_errors}")
    # Already true on main: the controller's own timeout outranks the exit code and any provider error; nothing is
    # published and nothing is left Unknown.
    failed = [r["payload"].get("cause") for r in attempt1("task.failed")]
    need(failed == ["timeout"], f"t1 attempt 1: {len(failed)} task.failed records; timeout cause: {[c == 'timeout' for c in failed]}")
    need(not attempt1("task.published"), "a timed-out branch generation was published")
    need(not attempt1("task.unknown"), "a timed-out branch generation was closed unknown")
    # The run carries on: a timed-out branch is a counted retry, never a run-level block (a branch worker's provider
    # error slot is not the run's: the failure mode of the withdrawn 0282280).
    resumed = sh.cont(rp, body["run"])
    after = tp.decision(resumed)
    need(is_decision(after, "spawn"), f"after the timeout the decision is spawn: {is_decision(after, 'spawn')}; "
                                      f"provider_unavailable: {is_decision(after, 'blocked', 'provider_unavailable')}")
    need(is_decision(tp.status_row(rp, body)["decision"], "spawn"), "status decision is spawn: False")
    if provider == "claude":
        # With the branch error in the ledger, t2 and attempt 2 of t1 still run and attempt 2 is published.
        reserved = [(r["payload"]["attempt"], r["payload"]["cause"]) for r in tp.of_task(rp, body, "attempt.reserved", "t1")]
        need(reserved == [(1, "initial"), (2, "retry")], f"t1 reservations: {len(reserved)}; as expected: "
                                                         f"{reserved == [(1, 'initial'), (2, 'retry')]}")
        fpe.run_both(rp, body)
        published = [(r["attempt"], r["payload"]["candidate"] != "") for r in tp.of_task(rp, body, "task.published", "t1")]
        need(published == [(2, True)], f"t1 published records: {len(published)}; attempt 2 only: {published == [(2, True)]}")
        need(bool(tp.of_task(rp, body, "task.published", "t2")), "t2 was not published")
        need(len(attempt1("provider.error")) == expected_errors, "a later launch changed t1 attempt 1's provider.error count")
        need(not attempt1("task.published"), "a timed-out branch generation was published (later)")
        finished = tp.decision(sh.cont(rp, body["run"]))
        need(not is_decision(finished, "blocked", "provider_unavailable"), "the run is blocked at provider_unavailable")
        need(not is_decision(finished, "blocked", "unknown_unresolved"), "the run is blocked at unknown_unresolved")
    # LAST, and the only assertion that is RED on main.
    unknown_cause(attempt1("worker.exited"))
