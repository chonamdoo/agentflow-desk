from __future__ import annotations

import fcntl
import json
import os
import signal
import subprocess
import sys
import time
from pathlib import Path

import pytest

sys.path.insert(0, str(Path(__file__).resolve().parent))
import harness

FAKE_WORKER = Path(__file__).resolve().parent / "fake_worker.py"
HUMAN_ENV = {"AF_HUMAN_SURFACE": "1"}


def _merged_test_env(
    overrides: dict[str, str | None] | None = None,
) -> dict[str, str | None]:
    merged = harness.inherited_test_env(overrides)
    if overrides and overrides.get("AF_TEST_DISABLE"):
        outer = os.environ.get("AF_TEST_DISABLE", "")
        parts: list[str] = []
        for chunk in (outer, overrides["AF_TEST_DISABLE"] or ""):
            for tok in chunk.split(","):
                tok = tok.strip()
                if tok and tok not in parts:
                    parts.append(tok)
        merged["AF_TEST_DISABLE"] = ",".join(parts)
    return merged


def _pid_alive(pid: int) -> bool:
    try:
        os.kill(pid, 0)
    except OSError:
        return False
    st = harness._proc_state(pid)
    return st is not None and st not in ("Z", "X", "x")


def _proc_start_time(pid: int) -> int | None:
    try:
        stat = Path(f"/proc/{pid}/stat").read_text(encoding="utf-8")
        rparen = stat.rfind(")")
        if rparen < 0:
            return None
        fields = stat[rparen + 2 :].split()
        return int(fields[19]) if len(fields) > 19 else None
    except (OSError, ValueError):
        return None


def _safe_kill_pid(pid: int, expected_start_time: int | None, sig: int = signal.SIGKILL) -> None:
    if not isinstance(expected_start_time, int) or expected_start_time <= 0:
        return
    if _proc_start_time(pid) != expected_start_time:
        return
    try:
        os.kill(pid, sig)
    except OSError:
        pass


def _wait_stopped(process: int | subprocess.Popen[str], timeout_s: float = 15.0) -> None:
    pid = process if isinstance(process, int) else process.pid

    def _pred() -> tuple[bool, str]:
        if not isinstance(process, int) and process.poll() is not None:
            out, err = process.communicate(timeout=2.0)
            raise AssertionError(
                f"pid {pid} exited before stopping: rc={process.returncode}, stdout={out!r}, stderr={err!r}"
            )
        st = harness._proc_state(pid)
        if st in ("T", "t"):
            return True, "ok"
        return False, f"pid {pid} state={st!r}"

    harness.wait_until(_pred, timeout_s=timeout_s, interval_s=0.02)


def _kill_proc(proc: subprocess.Popen | None) -> None:
    if proc is None:
        return
    if proc.poll() is None:
        try:
            os.kill(proc.pid, signal.SIGCONT)
        except OSError:
            pass
        try:
            proc.kill()
        except OSError:
            pass
        try:
            proc.wait(timeout=2.0)
        except (subprocess.TimeoutExpired, OSError):
            pass


def _setup_scoped_run(
    tmp_path: Path,
    *,
    binary: Path,
    subdir: str = "case",
    install_args: tuple[str, ...] = ("--ci",),
    spec_text: str = harness.DEFAULT_SPEC,
    extra_env: dict[str, str | None] | None = None,
    extra_files: dict[str, str | bytes] | None = None,
) -> tuple[harness.RepoContext, Path, harness.RunResult, dict[str, str | None]]:
    base = tmp_path / subdir
    base.mkdir(parents=True, exist_ok=True)
    files: dict[str, str | bytes] = dict(extra_files or {})
    ctx = harness.new_repo(
        base / "repo",
        files=files or None,
        binary=binary,
        state_root=base / "state",
        home=base / "home",
        install_args=install_args,
    )
    env: dict[str, str | None] = dict(extra_env or {})
    sroot = harness.scope_root(home=ctx.home, state_root=ctx.state_root, binary=binary, cwd=ctx.path)
    started = harness.start_run(
        ctx,
        binary=binary,
        composition=harness.DEFAULT_COMPOSITION,
        spec_text=spec_text,
        env=env,
    )
    return ctx, sroot, started, env


def _spawn_worker(
    ctx: harness.RepoContext,
    run_id: str,
    *,
    binary: Path,
    worker_args: list[str],
    status_file: Path,
    task: str | None = None,
    attempt: int = 1,
    extra_env: dict[str, str | None] | None = None,
    cwd: Path | None = None,
) -> subprocess.Popen[str]:
    argv = ["scope", "exec", "--run", run_id, "--role", "worker"]
    if task is not None:
        argv.extend(["--task", task])
    argv.extend(
        [
            "--attempt",
            str(attempt),
            "--status-file",
            str(status_file),
            "--",
            sys.executable,
            str(FAKE_WORKER),
            *worker_args,
        ]
    )
    return harness.popen_af_env(
        argv,
        cwd=cwd if cwd is not None else ctx.path,
        binary=binary,
        home=ctx.home,
        state_root=ctx.state_root,
        env=_merged_test_env(extra_env or {}),
    )


def _wait_worker_report(
    report_path: Path, proc: subprocess.Popen[str], timeout_s: float = 15.0
) -> dict:
    def _pred() -> tuple[bool, str]:
        if report_path.is_file():
            raw = report_path.read_text(encoding="utf-8").strip()
            if raw:
                try:
                    data = json.loads(raw)
                    if data.get("all_pids"):
                        return True, "ok"
                except json.JSONDecodeError:
                    pass
        if proc.poll() is not None:
            return False, f"proc exited rc={proc.returncode}"
        return False, f"waiting {report_path}"

    harness.wait_until(_pred, timeout_s=timeout_s, interval_s=0.02)
    return json.loads(report_path.read_text(encoding="utf-8"))


def _wait_for_forks(fork_log: Path, after_ns: int = 0) -> None:
    def _progress() -> tuple[bool, str]:
        if fork_log.is_file():
            latest = fork_log.read_text(encoding="utf-8").split("\n")
            completed = [int(line.split()[1]) for line in latest[:-1]]
            if sum(ns > after_ns for ns in completed) >= 3:
                return True, "ok"
        return False, f"waiting for forks after {after_ns} in {fork_log}"

    harness.wait_until(_progress, timeout_s=10.0, interval_s=0.02)


def _teardown_run(ctx: harness.RepoContext, run_id: str, binary: Path) -> None:
    try:
        harness.run_af_env(
            ["abort", "--run", run_id],
            cwd=ctx.path,
            binary=binary,
            home=ctx.home,
            state_root=ctx.state_root,
            timeout=10.0,
        )
    except (OSError, subprocess.SubprocessError):
        pass


def test_pause_converges(tmp_path: Path) -> None:
    _pause_converges(tmp_path / "normal", fail_sync=False)
    _pause_converges(tmp_path / "durability", fail_sync=True)


def _pause_converges(tmp_path: Path, *, fail_sync: bool) -> None:
    af_bin = harness.seam_af_bin()
    ctx, sroot, started, _ = _setup_scoped_run(tmp_path, binary=af_bin)
    run_id = started.run_id
    assert run_id and started.ws_path
    report = tmp_path / "worker.json"
    wstatus = tmp_path / "worker.status"
    sup = None
    try:
        sup = _spawn_worker(
            ctx,
            run_id,
            binary=af_bin,
            worker_args=["--ignore-term", "--report", str(report)],
            status_file=wstatus,
        )
        data = _wait_worker_report(report, sup)
        pids = list(data["all_pids"])

        git_dir = started.ws_path / ".git"
        if git_dir.is_file():
            text = git_dir.read_text(encoding="utf-8").strip()
            if text.startswith("gitdir:"):
                raw_gd = Path(text.split("gitdir:", 1)[1].strip())
                git_dir = raw_gd if raw_gd.is_absolute() else (started.ws_path / raw_gd).resolve()
        elif not git_dir.is_dir():
            git_dir = ctx.common
        lock_file = git_dir / "index.lock"
        lock_file.write_text("locked", encoding="utf-8")
        assert lock_file.is_file(), "index.lock must be created"

        env = _merged_test_env(HUMAN_ENV)
        if fail_sync:
            env = _merged_test_env({
                **HUMAN_ENV, "AF_TEST_DISABLE": "sweep,guard,timer,sup_watch",
                "AF_TEST_COMMAND_FAULT": "after_rename",
            })

        def af(verb, env):
            return harness.run_af_env(
                [verb, "--run", run_id], cwd=ctx.path, binary=af_bin, home=ctx.home,
                state_root=ctx.state_root, env=env, timeout=20.0,
            )

        res = af("pause", env)
        if fail_sync:
            assert res.returncode == 4, res.stdout + res.stderr
            body = harness.parse_report(res)
            assert body["accepted"] and body["pending"][0]["what"] == "pause_durability"
            ledger = ctx.common / "agent-flow" / "runs" / run_id / "ledger.jsonl"
            paused = ledger.read_bytes()
            scope_dir = sroot / f"run-{run_id}"
            failed = af("reconcile", env)
            assert failed.returncode == 4, failed.stdout + failed.stderr
            body = harness.parse_report(failed)
            assert not body["converged"] and body["pending"][0]["what"] == "pause_durability"
            assert "populated 1" in (scope_dir / "cgroup.events").read_text().splitlines()
            assert (scope_dir / "cgroup.freeze").read_text().strip() == "1"
            assert all(_pid_alive(pid) for pid in pids) and lock_file.is_file()
            res = af("reconcile", {**env, "AF_TEST_COMMAND_FAULT": None})
            assert ledger.read_bytes() == paused
        assert res.returncode == 0, f"rc={res.returncode} out={res.stdout} err={res.stderr}"
        sup.wait(timeout=10.0)

        scope_dir = sroot / f"run-{run_id}"
        ok1a, why1a = harness.p1a_members_dead(pids, scope_dir)
        assert ok1a, why1a
        leaves = [p for p in scope_dir.iterdir() if p.is_dir() and (p.name.startswith("worker-") or p.name.startswith("task-"))] if scope_dir.is_dir() else []
        assert not leaves, f"all worker/task leaves must be removed: {leaves}"

        claim_file = ctx.path / ".agent-flow" / "runs" / run_id / "active"
        assert claim_file.is_file(), f"claim file must remain for paused run: {claim_file}"

        assert not lock_file.exists(), "index.lock must be removed"

        records = harness.ledger_records(ctx.common, run_id)
        assert records, "ledger must not be empty"
        assert records[-1]["type"] == "run.paused", f"last record must be run.paused: {records[-1]}"
    finally:
        _kill_proc(sup)
        _teardown_run(ctx, run_id, binary=af_bin)
        harness.cleanup_scope_root(sroot)


def test_pause_waits_frozen(tmp_path: Path) -> None:
    af_bin = harness.seam_af_bin()
    ctx, sroot, started, _ = _setup_scoped_run(tmp_path, binary=af_bin)
    run_id = started.run_id
    assert run_id and started.ws_path
    report = tmp_path / "worker.json"
    wstatus = tmp_path / "worker.status"
    fork_log = tmp_path / "worker.fork.log"
    pause_log = tmp_path / "pause.fault.log"
    sup = None
    try:
        sup = _spawn_worker(
            ctx,
            run_id,
            binary=af_bin,
            worker_args=["--fork-loop", "--fork-log", str(fork_log), "--report", str(report)],
            status_file=wstatus,
            extra_env={"AF_TEST_DISABLE": "guard,timer,sup_watch"},
        )
        data = _wait_worker_report(report, sup)
        pids = list(data["all_pids"])
        harness.wait_until(
            lambda: (fork_log.is_file() and len(fork_log.read_text().splitlines()) >= 5, "wait forks"),
            timeout_s=10.0,
            interval_s=0.02,
        )

        res = harness.run_af_env(
            ["pause", "--run", run_id],
            cwd=ctx.path,
            binary=af_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env=_merged_test_env(
                {
                    **HUMAN_ENV,
                    "AF_TEST_FAULT": "pause.recorded:kill",
                    "AF_TEST_FAULT_LOG": str(pause_log),
                }
            ),
            timeout=25.0,
        )
        assert res.returncode != 0
        time.sleep(0.5)

        ok7, why7 = harness.p7_no_fork_after_recorded(
            fork_log, pause_log, target_points=("pause.recorded",)
        )
        assert ok7, why7

        scope_dir = sroot / f"run-{run_id}"
        ok1a, why1a = harness.p1a_members_dead(pids, scope_dir)
        assert ok1a, why1a
    finally:
        _kill_proc(sup)
        _teardown_run(ctx, run_id, binary=af_bin)
        harness.cleanup_scope_root(sroot)


def test_pause_busy_changes_nothing(tmp_path: Path) -> None:
    af_bin = harness.seam_af_bin()
    ctx, sroot, started, _ = _setup_scoped_run(tmp_path, binary=af_bin)
    run_id = started.run_id
    assert run_id and started.ws_path
    report = tmp_path / "worker.json"
    wstatus = tmp_path / "worker.status"
    cont_log = tmp_path / "cont.fault.log"
    busy_log = tmp_path / "busy.fault.log"
    fork_log = tmp_path / "worker.fork.log"
    sup = None
    cont_proc = None
    try:
        sup = _spawn_worker(
            ctx,
            run_id,
            binary=af_bin,
            worker_args=[
                "--ignore-term", "--setsid-children", "1",
                "--fork-loop", "--fork-log", str(fork_log), "--report", str(report),
            ],
            status_file=wstatus,
            extra_env={"AF_TEST_DISABLE": "lock_evidence,guard,timer,sup_watch"},
        )
        data = _wait_worker_report(report, sup)
        pids = list(data["all_pids"])
        _wait_for_forks(fork_log)

        gate_env = {**HUMAN_ENV, "AF_TEST_DISABLE": "sweep,guard,timer,sup_watch"}
        for point in ("pause.frozen", "append.checked"):
            prepare = harness.run_af_env(
                ["pause", "--run", run_id],
                cwd=ctx.path,
                binary=af_bin,
                home=ctx.home,
                state_root=ctx.state_root,
                env=_merged_test_env({**gate_env, "AF_TEST_FAULT": f"{point}:fail"}),
                timeout=10.0,
            )
            assert prepare.returncode == 1 and point in prepare.stderr, prepare.stdout + prepare.stderr
            assert (sroot / f"run-{run_id}" / "cgroup.freeze").read_text().strip() == "0"
            assert not any(r["type"] == "run.paused" for r in harness.ledger_records(ctx.common, run_id))
        run_dir = ctx.common / "agent-flow" / "runs" / run_id
        before_busy = harness.ledger_records(ctx.common, run_id)
        gate_path = run_dir / "commit.gate"
        with gate_path.open("rb") as gate:
            fcntl.flock(gate.fileno(), fcntl.LOCK_EX | fcntl.LOCK_NB)
            gate_res = harness.run_af_env(
                ["pause", "--run", run_id],
                cwd=ctx.path,
                binary=af_bin,
                home=ctx.home,
                state_root=ctx.state_root,
                env=_merged_test_env({
                    **HUMAN_ENV,
                    "AF_TEST_DISABLE": "sweep,timer,sup_watch",
                    "AF_TEST_FAULT": "pause.frozen:fail,guard.started:fail",
                    "AF_TEST_FAULT_LOG": str(busy_log),
                }),
                timeout=10.0,
            )
            assert gate_res.returncode == 3, gate_res.stdout + gate_res.stderr
            assert "commit.gate is held" in gate_res.stderr
            assert (sroot / f"run-{run_id}" / "cgroup.freeze").read_text().strip() == "0"
            points = {line.split()[0] for line in busy_log.read_text().splitlines()} if busy_log.exists() else set()
            assert points.isdisjoint({"pause.frozen", "guard.started"}), points
            assert not (run_dir / "guard.pid").exists()
            assert harness.ledger_records(ctx.common, run_id) == before_busy

        _wait_for_forks(fork_log, time.monotonic_ns())

        cont_proc = harness.popen_af_env(
            ["continue", "--run", run_id],
            cwd=ctx.path,
            binary=af_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env=_merged_test_env(
                {
                    "AF_TEST_FAULT": "continue.locked:hang",
                    "AF_TEST_FAULT_LOG": str(cont_log),
                    "AF_TEST_DISABLE": "lock_evidence,guard,timer,sup_watch",
                }
            ),
        )
        hit = harness.wait_fault(cont_log, "continue.locked", timeout=10.0)
        holder_pid = hit.pid
        _wait_stopped(holder_pid)

        t0 = time.monotonic()
        pause_res = harness.run_af_env(
            ["pause", "--run", run_id],
            cwd=ctx.path,
            binary=af_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env=_merged_test_env(
                {
                    **HUMAN_ENV,
                    "AF_TEST_LOCK_DEADLINE_S": "2",
                    "AF_TEST_DISABLE": "lock_evidence,guard,timer,sup_watch",
                }
            ),
            timeout=10.0,
        )
        elapsed = time.monotonic() - t0
        assert pause_res.returncode == 3, f"rc={pause_res.returncode} out={pause_res.stdout} err={pause_res.stderr}"
        assert 1.8 <= elapsed <= 6.0, f"elapsed={elapsed}"

        assert all(_pid_alive(p) for p in pids), "worker processes must keep running"
        assert (sroot / f"run-{run_id}" / "cgroup.freeze").read_text().strip() == "0"
        _wait_for_forks(fork_log, time.monotonic_ns())
        records = harness.ledger_records(ctx.common, run_id)
        assert not any(r["type"] == "run.paused" for r in records), "no run.paused record on exit 3"
    finally:
        _kill_proc(cont_proc)
        _kill_proc(sup)
        _teardown_run(ctx, run_id, binary=af_bin)
        harness.cleanup_scope_root(sroot)


def test_pause_busy_after_freeze_hands_rollback_to_guard(tmp_path: Path) -> None:
    af_bin = harness.seam_af_bin()
    ctx, sroot, started, _ = _setup_scoped_run(tmp_path, binary=af_bin)
    run_id = started.run_id
    assert run_id
    run_dir = ctx.common / "agent-flow" / "runs" / run_id
    freeze = sroot / f"run-{run_id}" / "cgroup.freeze"
    fault_log = tmp_path / "freeze.fault.log"
    fork_log = tmp_path / "worker.fork.log"
    report = tmp_path / "worker.json"
    sup = None
    pause = None
    try:
        sup = _spawn_worker(
            ctx,
            run_id,
            binary=af_bin,
            worker_args=["--ignore-term", "--fork-loop", "--fork-log", str(fork_log), "--report", str(report)],
            status_file=tmp_path / "worker.status",
            extra_env={"AF_TEST_DISABLE": "sweep,guard,timer,sup_watch"},
        )
        worker = _wait_worker_report(report, sup)
        _wait_for_forks(fork_log)
        before = harness.ledger_records(ctx.common, run_id)
        pause = harness.popen_af_env(
            ["pause", "--run", run_id],
            cwd=ctx.path,
            binary=af_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env=_merged_test_env({
                **HUMAN_ENV,
                "AF_TEST_DISABLE": "sweep,timer,sup_watch",
                "AF_TEST_FAULT": "pause.frozen:hang",
                "AF_TEST_FAULT_LOG": str(fault_log),
            }),
        )
        frozen = harness.wait_fault(fault_log, "pause.frozen", timeout=10.0)
        _wait_stopped(frozen.pid)
        assert freeze.read_text().strip() == "1"
        assert (run_dir / "guard.pid").is_file()
        with (run_dir / "commit.gate").open("rb") as gate:
            fcntl.flock(gate.fileno(), fcntl.LOCK_EX | fcntl.LOCK_NB)
            pause.send_signal(signal.SIGCONT)
            out, err = pause.communicate(timeout=10.0)
            assert pause.returncode == 4, out + err
            result = json.loads(out)
            assert result["accepted"] is False
            assert result["pending"] == [{"what": "thaw", "why": "commit.gate is held; try again"}]
            assert "guard" in result["recovery"]
            assert "next_af_call" in result["recovery"]
            assert freeze.read_text().strip() == "1"
            assert harness.ledger_records(ctx.common, run_id) == before

        _wait_for_forks(fork_log, time.monotonic_ns())
        assert freeze.read_text().strip() == "0"
        assert all(_pid_alive(pid) for pid in worker["all_pids"])
        assert harness.ledger_records(ctx.common, run_id) == before
    finally:
        _kill_proc(pause)
        _kill_proc(sup)
        _teardown_run(ctx, run_id, binary=af_bin)
        harness.cleanup_scope_root(sroot)


def test_pause_retries_cleanup_after_guardless_recorded_pause(tmp_path: Path) -> None:
    af_bin = harness.seam_af_bin()
    ctx, sroot, started, _ = _setup_scoped_run(tmp_path, binary=af_bin)
    run_id = started.run_id
    assert run_id
    scope_dir = sroot / f"run-{run_id}"
    env = {**HUMAN_ENV, "AF_TEST_DISABLE": "guard,timer,sup_watch"}
    cli = dict(cwd=ctx.path, binary=af_bin, home=ctx.home, state_root=ctx.state_root, timeout=15.0)
    sup = None
    try:
        report = tmp_path / "worker.json"
        sup = _spawn_worker(
            ctx,
            run_id,
            binary=af_bin,
            worker_args=["--ignore-term", "--report", str(report)],
            status_file=tmp_path / "worker.status",
            extra_env={"AF_TEST_DISABLE": "sweep,guard,timer,sup_watch"},
        )
        _wait_worker_report(report, sup)
        p = harness.run_af_env(
            ["pause", "--run", run_id],
            env=_merged_test_env({**env, "AF_TEST_FAULT": "pause.recorded:kill"}),
            **cli,
        )
        assert p.returncode == -signal.SIGKILL, p.stdout + p.stderr
        assert (scope_dir / "cgroup.freeze").read_text().strip() == "1"
        paused = harness.ledger_records(ctx.common, run_id)
        assert paused[-1]["type"] == "run.paused"

        retry = harness.run_af_env(["pause", "--run", run_id], env=_merged_test_env(env), **cli)
        assert retry.returncode == 2, retry.stdout + retry.stderr
        assert retry.stderr.startswith("af: run_not_live:"), retry.stderr
        assert (scope_dir / "cgroup.freeze").read_text().strip() == "0"
        sup.wait(timeout=10.0)
        assert harness.ledger_records(ctx.common, run_id) == paused
    finally:
        _kill_proc(sup)
        _teardown_run(ctx, run_id, binary=af_bin)
        harness.cleanup_scope_root(sroot)


@pytest.mark.parametrize(
    "observer_stopped, stdout_failure",
    [(False, False), (True, False), (False, True)],
    ids=["active", "stopped", "stdout-failure"],
)
def test_pause_from_inside_leaf(tmp_path: Path, observer_stopped: bool, stdout_failure: bool) -> None:
    af_bin = harness.seam_af_bin()
    ctx, sroot, started, _ = _setup_scoped_run(tmp_path, binary=af_bin)
    run_id = started.run_id
    assert run_id and started.ws_path
    report = tmp_path / "inleaf_report.json"
    worker_status = tmp_path / "worker.status"
    call_ready = tmp_path / "pause-call.ready"
    fault_log = tmp_path / "pause-request.fault.log"
    run_dir = ctx.common / "agent-flow" / "runs" / run_id
    req_file = run_dir / "pause.request"
    faults = "pause.request_dir_sync:fail,pause.request_published:hang"
    if observer_stopped:
        faults += ",pause.request_observed:hang"
    call = f"{af_bin} pause --run {run_id}"
    if stdout_failure:
        call += " > /dev/full"
    sup = None
    try:
        sup = _spawn_worker(
            ctx,
            run_id,
            binary=af_bin,
            worker_args=[
                "--ignore-term",
                "--run",
                run_id,
                "--af-bin",
                str(af_bin),
                "--call",
                call,
                "--check-req-exists",
                str(req_file),
                "--call-ready-file",
                str(call_ready),
                "--report",
                str(report),
            ],
            status_file=worker_status,
            extra_env={
                "AF_TEST_FAULT": faults,
                "AF_TEST_FAULT_LOG": str(fault_log),
            },
        )
        worker = _wait_worker_report(report, sup, timeout_s=15.0)
        ledger = run_dir / "ledger.jsonl"
        before = ledger.read_bytes()

        def _call_finished() -> tuple[bool, str]:
            data = json.loads(report.read_text(encoding="utf-8"))
            return (data.get("call_exit_code") is not None, "waiting call_exit_code")

        with (run_dir / "ledger.lock").open("rb") as lock:
            if not observer_stopped:
                fcntl.flock(lock.fileno(), fcntl.LOCK_EX | fcntl.LOCK_NB)
            call_ready.touch()
            hit = harness.wait_fault(fault_log, "pause.request_published", timeout=10.0)
            _wait_stopped(hit.pid)
            request = json.loads(req_file.read_text(encoding="utf-8"))
            caller_start = _proc_start_time(hit.pid)
            assert caller_start is not None
            observation = harness.wait_fault(fault_log, "pause.request_observed", timeout=10.0)
            assert observation.pid == sup.pid
            if observer_stopped:
                _wait_stopped(sup)
            assert _pid_alive(sup.pid)
            assert _pid_alive(hit.pid)
            assert all(_pid_alive(pid) for pid in worker["all_pids"])
            assert (sroot / f"run-{run_id}" / "cgroup.freeze").read_text().strip() == "0"
            assert ledger.read_bytes() == before

            _safe_kill_pid(hit.pid, caller_start, signal.SIGCONT)
            harness.wait_until(_call_finished, timeout_s=15.0, interval_s=0.02)
            final_data = json.loads(report.read_text(encoding="utf-8"))
            assert (sroot / f"run-{run_id}" / "cgroup.freeze").read_text().strip() == "0"
            assert ledger.read_bytes() == before

        assert final_data["call_exit_code"] == 4, final_data
        stdout_raw = final_data.get("call_stdout", "").strip()
        if stdout_failure:
            assert stdout_raw == ""
            assert request["leaf"] == "worker-1"
        else:
            stdout_json = json.loads(stdout_raw)
            assert stdout_json.get("accepted") is True, f"out={stdout_raw}"
            assert stdout_json.get("pause_request") is True, f"out={stdout_raw}"
            assert stdout_json.get("run") == run_id, f"out={stdout_raw}"
            assert stdout_json.get("leaf"), f"out={stdout_raw}"
            assert {"what": "pause.request", "why": "durability_unconfirmed"} in stdout_json["pending"]
            why = "supervisor_unavailable" if observer_stopped else "awaiting_supervisor"
            assert {"what": "pause.request", "why": why} in stdout_json["pending"]
            assert stdout_json["recovery"] == ([] if observer_stopped else ["supervisor"])
            assert request["leaf"] == stdout_json["leaf"]
        assert final_data["req_file_existed"] is True
        assert set(request) == {"schema", "run", "leaf", "supervisor", "boot_id"}
        assert request["schema"] == 1
        assert request["run"] == run_id
        assert request["supervisor"]["pid"] == sup.pid
        if observer_stopped:
            sup.send_signal(signal.SIGCONT)

        deadline = time.monotonic() + 30.0

        def _converged_to_paused() -> tuple[bool, str]:
            recs = harness.ledger_records(ctx.common, run_id)
            if recs and recs[-1]["type"] == "run.paused":
                payload = recs[-1].get("payload", {})
                if payload.get("cause") == "request":
                    return True, "ok"
            return False, "waiting run.paused with cause=request"

        harness.wait_until(_converged_to_paused, timeout_s=max(1.0, deadline - time.monotonic()), interval_s=0.1)

        req_file = ctx.common / "agent-flow" / "runs" / run_id / "pause.request"
        harness.wait_until(lambda: (not req_file.exists(), "waiting pause.request deletion"), timeout_s=10.0, interval_s=0.05)

        sup.wait(timeout=10.0)
    finally:
        _kill_proc(sup)
        _teardown_run(ctx, run_id, binary=af_bin)
        harness.cleanup_scope_root(sroot)


@pytest.mark.parametrize("outside", [False, True], ids=["supervisor", "outside"])
def test_pause_recovers_from_stopped_request_publisher(tmp_path: Path, outside: bool) -> None:
    af_bin = harness.seam_af_bin()
    ctx, sroot, started, _ = _setup_scoped_run(tmp_path, binary=af_bin)
    run_id = started.run_id
    assert run_id
    fault_log = tmp_path / "request.fault.log"
    env = "sweep,guard,timer" + (",sup_watch" if outside else "")
    sup = None
    try:
        sup = _spawn_worker(
            ctx,
            run_id,
            binary=af_bin,
            worker_args=["--ignore-term", "--call", f"{af_bin} pause --run {run_id}"],
            status_file=tmp_path / "worker.status",
            extra_env={
                "AF_TEST_DISABLE": env,
                "AF_TEST_FAULT": "pause.request_published:hang",
                "AF_TEST_FAULT_LOG": str(fault_log),
            },
        )
        hit = harness.wait_fault(fault_log, "pause.request_published", timeout=10.0)
        _wait_stopped(hit.pid)
        run_dir = ctx.common / "agent-flow" / "runs" / run_id
        assert (run_dir / "pause.request").is_file()
        if outside:
            result = harness.run_af_env(
                ["pause", "--run", run_id],
                cwd=ctx.path,
                binary=af_bin,
                home=ctx.home,
                state_root=ctx.state_root,
                env=_merged_test_env({**HUMAN_ENV, "AF_TEST_DISABLE": env}),
                timeout=15.0,
            )
            assert result.returncode == 0, result.stdout + result.stderr

        sup.wait(timeout=15.0)
        assert not _pid_alive(hit.pid)
        assert not (run_dir / "pause.request").exists()
        records = harness.ledger_records(ctx.common, run_id)
        assert records[-1]["type"] == "run.paused"
        assert records[-1]["payload"]["cause"] == ("user" if outside else "request")
    finally:
        _kill_proc(sup)
        _teardown_run(ctx, run_id, binary=af_bin)
        harness.cleanup_scope_root(sroot)


def test_stale_pause_request_is_dropped(tmp_path: Path) -> None:
    af_bin = harness.seam_af_bin()
    ctx, sroot, started, _ = _setup_scoped_run(tmp_path, binary=af_bin)
    run_id = started.run_id
    assert run_id and started.ws_path
    report = tmp_path / "inleaf_report.json"
    worker_status = tmp_path / "worker.status"
    sup = None
    sup2 = None
    sup3 = None
    try:
        sup = _spawn_worker(
            ctx,
            run_id,
            binary=af_bin,
            worker_args=[
                "--ignore-term",
                "--run",
                run_id,
                "--af-bin",
                str(af_bin),
                "--call",
                f"{af_bin} pause --run {run_id}",
                "--report",
                str(report),
            ],
            status_file=worker_status,
            extra_env={"AF_TEST_DISABLE": "sup_watch"},
        )
        data = _wait_worker_report(report, sup, timeout_s=15.0)

        def _call_finished() -> tuple[bool, str]:
            if report.is_file():
                raw = report.read_text(encoding="utf-8").strip()
                if raw:
                    try:
                        parsed = json.loads(raw)
                        if parsed.get("call_exit_code") is not None:
                            return True, "ok"
                    except json.JSONDecodeError:
                        pass
            return False, "waiting call_exit_code"

        harness.wait_until(_call_finished, timeout_s=15.0, interval_s=0.02)
        req_file = ctx.common / "agent-flow" / "runs" / run_id / "pause.request"
        assert req_file.is_file(), "pause.request must exist"

        for p in data["all_pids"]:
            try:
                os.kill(p, signal.SIGKILL)
            except OSError:
                pass
        try:
            os.kill(sup.pid, signal.SIGKILL)
        except OSError:
            pass
        sup.wait(timeout=5.0)

        assert req_file.is_file(), "stale pause.request must remain on disk before supervisor 2"

        report2 = tmp_path / "worker2.json"
        wstatus2 = tmp_path / "worker2.status"
        sup2 = _spawn_worker(
            ctx,
            run_id,
            binary=af_bin,
            worker_args=["--exit-after", "3", "--report", str(report2)],
            status_file=wstatus2,
            attempt=1,
            extra_env={"AF_TEST_DISABLE": "sweep"},
        )
        _wait_worker_report(report2, sup2, timeout_s=15.0)
        time.sleep(1.0)

        records = harness.ledger_records(ctx.common, run_id)
        assert not any(r["type"] == "run.paused" for r in records), (
            "stale pause.request must not pause the run under supervisor 2"
        )

        rec_res = harness.run_af_env(
            ["reconcile", "--run", run_id],
            cwd=ctx.path,
            binary=af_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env=_merged_test_env(),
            timeout=10.0,
        )
        assert not req_file.exists(), f"reconcile must drop stale pause.request: out={rec_res.stdout}"

        assert sup2.wait(timeout=10.0) == 0
        report3 = tmp_path / "worker3.json"
        sup3 = _spawn_worker(
            ctx,
            run_id,
            binary=af_bin,
            worker_args=[
                "--call", f"{af_bin} pause --run {run_id}",
                "--call", f"{af_bin} pause --run {run_id}",
                "--exit-after", "0", "--report", str(report3),
            ],
            status_file=tmp_path / "worker3.status",
            extra_env={"AF_TEST_DISABLE": "sup_watch"},
        )
        assert sup3.wait(timeout=15.0) == 0
        completed = json.loads(report3.read_text(encoding="utf-8"))
        assert completed["call_exit_code"] == 4
        assert [call["exit_code"] for call in completed["calls"]] == [4, 4]
        assert req_file.is_file()
        board = harness.run_af_env(
            ["status", "--board", "--run", run_id],
            cwd=ctx.path,
            binary=af_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            timeout=10.0,
        )
        assert board.returncode == 0, board.stdout + board.stderr
        row = json.loads(board.stdout)["runs"][0]
        assert row["desired"] == "live"
        assert row["cleanup"]["pending"] == ["pause.request"]

        sweep = harness.run_af_env(
            ["continue", "--run", run_id],
            cwd=ctx.path,
            binary=af_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env=_merged_test_env(HUMAN_ENV),
            timeout=10.0,
        )
        assert not req_file.exists(), f"sweep must drop stale pause.request: {sweep.stdout}{sweep.stderr}"
    finally:
        _kill_proc(sup3)
        _kill_proc(sup2)
        _kill_proc(sup)
        _teardown_run(ctx, run_id, binary=af_bin)
        harness.cleanup_scope_root(sroot)


def test_stale_pause_supervisor_preserves_replacement(tmp_path: Path) -> None:
    af_bin = harness.seam_af_bin()
    ctx, sroot, started, _ = _setup_scoped_run(tmp_path, binary=af_bin)
    run_id = started.run_id
    assert run_id
    fault_log = tmp_path / "old-supervisor.fault.log"
    new_fault_log = tmp_path / "new-supervisor.fault.log"
    old_report = tmp_path / "old-worker.json"
    new_report = tmp_path / "new-worker.json"
    old_sup = None
    new_sup = None
    try:
        old_sup = _spawn_worker(
            ctx,
            run_id,
            binary=af_bin,
            worker_args=[
                "--ignore-term",
                "--call",
                f"{af_bin} pause --run {run_id}",
                "--report",
                str(old_report),
            ],
            status_file=tmp_path / "old-worker.status",
            extra_env={
                "AF_TEST_DISABLE": "guard,timer",
                "AF_TEST_FAULT": "pause.request_observed:hang",
                "AF_TEST_FAULT_LOG": str(fault_log),
            },
        )
        hit = harness.wait_fault(fault_log, "pause.request_observed", timeout=10.0)
        assert hit.pid == old_sup.pid
        _wait_stopped(old_sup.pid)
        old_worker = _wait_worker_report(old_report, old_sup)["pid"]
        old_worker_start = _proc_start_time(old_worker)
        assert old_worker_start is not None
        _safe_kill_pid(old_worker, old_worker_start)
        leaf = sroot / f"run-{run_id}" / "worker-1"
        harness.wait_until(
            lambda: ("populated 0" in (leaf / "cgroup.events").read_text(), "waiting for empty leaf"),
            timeout_s=10.0,
        )

        new_sup = _spawn_worker(
            ctx,
            run_id,
            binary=af_bin,
            worker_args=["--exit-after", "60", "--report", str(new_report)],
            status_file=tmp_path / "new-worker.status",
            extra_env={
                "AF_TEST_DISABLE": "gate_live_sup,sweep,sup_watch",
                "AF_TEST_FAULT": "scope.joined:hang",
                "AF_TEST_FAULT_LOG": str(new_fault_log),
            },
        )
        joining = harness.wait_fault(new_fault_log, "scope.joined", timeout=10.0)
        assert joining.pid == new_sup.pid
        _wait_stopped(new_sup.pid)
        old_sup.send_signal(signal.SIGCONT)
        old_sup.wait(timeout=15.0)

        assert new_sup.poll() is None
        new_sup.send_signal(signal.SIGCONT)
        new_worker = _wait_worker_report(new_report, new_sup)["pid"]
        assert _pid_alive(new_worker)
        assert not any(r["type"] == "run.paused" for r in harness.ledger_records(ctx.common, run_id))
    finally:
        _kill_proc(old_sup)
        _kill_proc(new_sup)
        _teardown_run(ctx, run_id, binary=af_bin)
        harness.cleanup_scope_root(sroot)


def test_resume_reserves_new_attempt(tmp_path: Path) -> None:
    af_bin = harness.seam_af_bin()
    ctx, sroot, started, _ = _setup_scoped_run(tmp_path, binary=af_bin)
    run_id = started.run_id
    assert run_id and started.ws_path
    report = tmp_path / "worker.json"
    wstatus = tmp_path / "worker.status"
    sup = None
    sup_stale = None
    sup_new = None
    try:
        sup = _spawn_worker(
            ctx,
            run_id,
            binary=af_bin,
            worker_args=["--ignore-term", "--report", str(report)],
            status_file=wstatus,
        )
        _wait_worker_report(report, sup)

        p_res = harness.run_af_env(
            ["pause", "--run", run_id],
            cwd=ctx.path,
            binary=af_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env=_merged_test_env(HUMAN_ENV),
            timeout=20.0,
        )
        assert p_res.returncode == 0, f"pause rc={p_res.returncode}"
        sup.wait(timeout=10.0)

        r_res = harness.run_af_env(
            ["resume", "--run", run_id],
            cwd=ctx.path,
            binary=af_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env=_merged_test_env(HUMAN_ENV),
            timeout=20.0,
        )
        assert r_res.returncode == 0, f"resume rc={r_res.returncode} out={r_res.stdout} err={r_res.stderr}"

        records = harness.ledger_records(ctx.common, run_id)
        kinds = [r["type"] for r in records]
        assert "run.resumed" in kinds, f"run.resumed missing in {kinds}"
        resumed_idx = len(kinds) - 1 - kinds[::-1].index("run.resumed")
        assert resumed_idx + 1 < len(records), "attempt.reserved must follow run.resumed"
        attempt_rec = records[resumed_idx + 1]
        assert attempt_rec["type"] == "attempt.reserved"
        assert attempt_rec["payload"]["cause"] == "resume"
        new_attempt = attempt_rec["payload"]["attempt"]
        assert new_attempt == 2

        status_stale = tmp_path / "stale.status"
        sup_stale = _spawn_worker(
            ctx,
            run_id,
            binary=af_bin,
            worker_args=["--ignore-term"],
            status_file=status_stale,
            attempt=1,
        )
        sup_stale.wait(timeout=10.0)
        assert sup_stale.returncode == 2, f"stale attempt must exit 2, got {sup_stale.returncode}"

        report_new = tmp_path / "worker_new.json"
        status_new = tmp_path / "new.status"
        sup_new = _spawn_worker(
            ctx,
            run_id,
            binary=af_bin,
            worker_args=["--ignore-term", "--report", str(report_new)],
            status_file=status_new,
            attempt=new_attempt,
        )
        _wait_worker_report(report_new, sup_new, timeout_s=15.0)
    finally:
        _kill_proc(sup_new)
        _kill_proc(sup_stale)
        _kill_proc(sup)
        _teardown_run(ctx, run_id, binary=af_bin)
        harness.cleanup_scope_root(sroot)


def test_stale_reconcile_after_resume(tmp_path: Path) -> None:
    af_bin = harness.seam_af_bin()
    ctx, sroot, started, _ = _setup_scoped_run(tmp_path, binary=af_bin)
    run_id = started.run_id
    assert run_id and started.ws_path
    report = tmp_path / "worker.json"
    wstatus = tmp_path / "worker.status"
    rec_log = tmp_path / "rec.fault.log"
    resume_log = tmp_path / "resume.fault.log"
    sup = None
    rec_proc = None
    resume_proc = None
    sup_new = None
    try:
        sup = _spawn_worker(
            ctx,
            run_id,
            binary=af_bin,
            worker_args=["--ignore-term", "--setsid-children", "1", "--report", str(report)],
            status_file=wstatus,
            extra_env={
                "AF_TEST_DISABLE": "sweep,guard,timer,sup_watch",
                "AF_TEST_FAULT": "sup.child_exited:fail",
            },
        )
        data = _wait_worker_report(report, sup)

        p_res = harness.run_af_env(
            ["pause", "--run", run_id],
            cwd=ctx.path,
            binary=af_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env=_merged_test_env(
                {
                    **HUMAN_ENV,
                    "AF_TEST_DISABLE": "sweep,guard,timer,sup_watch",
                    "AF_TEST_FAULT": "reconcile.read:kill",
                }
            ),
            timeout=20.0,
        )

        rec_proc = harness.popen_af_env(
            ["reconcile", "--run", run_id],
            cwd=ctx.path,
            binary=af_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env=_merged_test_env(
                {
                    "AF_TEST_FAULT": "reconcile.read:hang",
                    "AF_TEST_FAULT_LOG": str(rec_log),
                    "AF_TEST_DISABLE": "sweep,guard,timer,sup_watch",
                }
            ),
        )
        hit = harness.wait_fault(rec_log, "reconcile.read", timeout=10.0)
        rec_pid = hit.pid
        _wait_stopped(rec_pid)

        r_res = harness.run_af_env(
            ["resume", "--run", run_id],
            cwd=ctx.path,
            binary=af_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env=_merged_test_env(
                {
                    **HUMAN_ENV,
                    "AF_TEST_DISABLE": "cgroup_kill,sweep,guard,timer,sup_watch",
                }
            ),
            timeout=10.0,
        )
        assert r_res.returncode == 4, f"resume with members in scope must exit 4, got {r_res.returncode} out={r_res.stdout} err={r_res.stderr}"
        out_json = json.loads(r_res.stdout)
        assert {"what": "kill_scope", "why": "members_remain"} in out_json["pending"]
        assert "next_af_call" in out_json["recovery"]

        scope_dir = sroot / f"run-{run_id}"
        resume_proc = harness.popen_af_env(
            ["resume", "--run", run_id],
            cwd=ctx.path,
            binary=af_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env=_merged_test_env({
                **HUMAN_ENV,
                "AF_TEST_DISABLE": "sweep,guard,timer,sup_watch",
                "AF_TEST_FAULT": "reconcile.pause_cleanup:fail,resume.reconciled:hang",
                "AF_TEST_FAULT_LOG": str(resume_log),
            }),
        )
        checked = harness.wait_fault(resume_log, "resume.reconciled", timeout=10.0)
        _wait_stopped(checked.pid)
        events = (scope_dir / "cgroup.events").read_text(encoding="ascii").splitlines()
        assert "populated 0" in events and "frozen 1" in events, events
        resume_proc.send_signal(signal.SIGCONT)
        out, err = resume_proc.communicate(timeout=10.0)
        assert resume_proc.returncode == 4, out + err
        resume_report = json.loads(out)
        assert resume_report["pending"] == [{"what": "thaw", "why": "scope_frozen"}]
        assert "next_af_call" in resume_report["recovery"]

        out, err = sup.communicate(timeout=10.0)
        assert sup.returncode == 1 and "injected fault: sup.child_exited" in err, out + err
        worker_leaf = scope_dir / "worker-1"
        assert [path for path in scope_dir.iterdir() if path.is_dir()] == [worker_leaf]
        leaf_inode = worker_leaf.stat().st_ino
        events_path = scope_dir / "cgroup.events"
        frozen_empty_events = events_path.read_bytes()
        assert {b"populated 0", b"frozen 1"} <= set(frozen_empty_events.splitlines())
        run_dir = ctx.common / "agent-flow" / "runs" / run_id
        gate_path = run_dir / "commit.gate"
        ledger_path = run_dir / "ledger.jsonl"
        before_retry = ledger_path.read_bytes()
        cli = dict(cwd=ctx.path, binary=af_bin, home=ctx.home, state_root=ctx.state_root, timeout=15.0)
        reconcile_env = _merged_test_env({"AF_TEST_DISABLE": "sweep,guard,timer,sup_watch"})
        resume_env = _merged_test_env({**HUMAN_ENV, "AF_TEST_DISABLE": "sweep,guard,timer,sup_watch"})
        with gate_path.open("rb") as gate:
            fcntl.flock(gate.fileno(), fcntl.LOCK_EX | fcntl.LOCK_NB)
            rec_busy = harness.run_af_env(
                ["reconcile", "--run", run_id],
                env=reconcile_env,
                **cli,
            )
            assert rec_busy.returncode == 4, rec_busy.stdout + rec_busy.stderr
            rec_report = json.loads(rec_busy.stdout)
            assert rec_report["converged"] is False and rec_report["desired"] == "paused"
            assert rec_report["pending"] == [{"what": "leaf", "why": "commit.gate is held; try again"}]
            resume_busy = harness.run_af_env(["resume", "--run", run_id], env=resume_env, **cli)
            assert resume_busy.returncode == 4, resume_busy.stdout + resume_busy.stderr
            resume_report = json.loads(resume_busy.stdout)
            assert resume_report["state"] == "paused"
            assert resume_report["pending"] == [{"what": "thaw", "why": "scope_frozen"}]
            assert "next_af_call" in resume_report["recovery"]
            assert worker_leaf.stat().st_ino == leaf_inode
            assert (scope_dir / "cgroup.freeze").read_text().strip() == "1"
            assert events_path.read_bytes() == frozen_empty_events
            assert ledger_path.read_bytes() == before_retry

        rec_clean = harness.run_af_env(["reconcile", "--run", run_id], env=reconcile_env, **cli)
        assert rec_clean.returncode == 0, rec_clean.stdout + rec_clean.stderr
        assert not worker_leaf.exists()
        assert (scope_dir / "cgroup.freeze").read_text().strip() == "0"
        assert ledger_path.read_bytes() == before_retry

        r_res2 = harness.run_af_env(
            ["resume", "--run", run_id],
            cwd=ctx.path,
            binary=af_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env=_merged_test_env(
                {
                    **HUMAN_ENV,
                    "AF_TEST_DISABLE": "sweep,guard,timer,sup_watch",
                }
            ),
            timeout=15.0,
        )
        assert r_res2.returncode == 0, f"resume rc={r_res2.returncode} out={r_res2.stdout} err={r_res2.stderr}"

        report_new = tmp_path / "worker_new.json"
        wstatus_new = tmp_path / "new.status"
        sup_new = _spawn_worker(
            ctx,
            run_id,
            binary=af_bin,
            worker_args=["--ignore-term", "--report", str(report_new)],
            status_file=wstatus_new,
            attempt=2,
            extra_env={"AF_TEST_DISABLE": "sweep,guard,timer,sup_watch"},
        )
        data_new = _wait_worker_report(report_new, sup_new, timeout_s=15.0)
        new_pids = list(data_new["all_pids"])

        rec_st = _proc_start_time(rec_pid)
        _safe_kill_pid(rec_pid, rec_st, signal.SIGCONT)
        rec_proc.wait(timeout=10.0)

        assert sup_new.poll() is None
        assert all(_pid_alive(p) for p in new_pids), "new worker must remain alive after stale reconcile"
        assert (scope_dir / "cgroup.freeze").read_text().strip() == "0"
    finally:
        _kill_proc(sup_new)
        _kill_proc(resume_proc)
        _kill_proc(rec_proc)
        _kill_proc(sup)
        _teardown_run(ctx, run_id, binary=af_bin)
        harness.cleanup_scope_root(sroot)


def test_stale_thaw_after_second_pause(tmp_path: Path) -> None:
    af_bin = harness.seam_af_bin()
    ctx, sroot, started, _ = _setup_scoped_run(tmp_path, binary=af_bin)
    run_id = started.run_id
    assert run_id and started.ws_path
    report = tmp_path / "worker.json"
    wstatus = tmp_path / "worker.status"
    rec1_log = tmp_path / "rec1.fault.log"
    pause2_log = tmp_path / "pause2.fault.log"
    sup = None
    rec1_proc = None
    sup2 = None
    pause2_proc = None
    try:
        sup = _spawn_worker(
            ctx,
            run_id,
            binary=af_bin,
            worker_args=["--ignore-term", "--setsid-children", "1", "--report", str(report)],
            status_file=wstatus,
            extra_env={"AF_TEST_DISABLE": "sweep,guard,timer,sup_watch"},
        )
        _wait_worker_report(report, sup)

        harness.run_af_env(
            ["pause", "--run", run_id],
            cwd=ctx.path,
            binary=af_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env=_merged_test_env(
                {
                    **HUMAN_ENV,
                    "AF_TEST_DISABLE": "sweep,guard,timer,sup_watch",
                    "AF_TEST_FAULT": "reconcile.read:kill",
                }
            ),
            timeout=20.0,
        )

        rec1_proc = harness.popen_af_env(
            ["reconcile", "--run", run_id],
            cwd=ctx.path,
            binary=af_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env=_merged_test_env(
                {
                    "AF_TEST_FAULT": "reconcile.killed:hang",
                    "AF_TEST_FAULT_LOG": str(rec1_log),
                    "AF_TEST_DISABLE": "sweep,guard,timer,sup_watch",
                }
            ),
        )
        hit1 = harness.wait_fault(rec1_log, "reconcile.killed", timeout=10.0)
        rec1_pid = hit1.pid
        _wait_stopped(rec1_pid)

        r_res = harness.run_af_env(
            ["resume", "--run", run_id],
            cwd=ctx.path,
            binary=af_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env=_merged_test_env(
                {
                    **HUMAN_ENV,
                    "AF_TEST_DISABLE": "sweep,guard,timer,sup_watch",
                }
            ),
            timeout=15.0,
        )
        assert r_res.returncode == 0, f"resume rc={r_res.returncode}"

        report2 = tmp_path / "worker2.json"
        wstatus2 = tmp_path / "worker2.status"
        fork_log2 = tmp_path / "worker2.fork.log"
        sup2 = _spawn_worker(
            ctx,
            run_id,
            binary=af_bin,
            worker_args=["--fork-loop", "--fork-log", str(fork_log2), "--report", str(report2)],
            status_file=wstatus2,
            attempt=2,
            extra_env={"AF_TEST_DISABLE": "sweep,guard,timer,sup_watch"},
        )
        _wait_worker_report(report2, sup2, timeout_s=15.0)
        harness.wait_until(
            lambda: (fork_log2.is_file() and len(fork_log2.read_text().splitlines()) >= 3, "wait forks"),
            timeout_s=10.0,
            interval_s=0.02,
        )

        pause2_proc = harness.popen_af_env(
            ["pause", "--run", run_id],
            cwd=ctx.path,
            binary=af_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env=_merged_test_env(
                {
                    **HUMAN_ENV,
                    "AF_TEST_FAULT": "pause.recorded:hang",
                    "AF_TEST_FAULT_LOG": str(pause2_log),
                    "AF_TEST_DISABLE": "sweep,guard,timer,sup_watch",
                }
            ),
        )
        hit2 = harness.wait_fault(pause2_log, "pause.recorded", timeout=10.0)
        pause2_pid = hit2.pid
        _wait_stopped(pause2_pid)

        count_before = len(fork_log2.read_text().splitlines())

        rec1_st = _proc_start_time(rec1_pid)
        _safe_kill_pid(rec1_pid, rec1_st, signal.SIGCONT)
        rec1_proc.wait(timeout=10.0)

        time.sleep(1.0)
        count_after = len(fork_log2.read_text().splitlines())
        assert count_after == count_before, f"scope must not thaw: before={count_before} after={count_after}"

        scope_dir = sroot / f"run-{run_id}"
        events_text = (scope_dir / "cgroup.events").read_text(encoding="utf-8")
        assert "frozen 1" in events_text, f"events must show frozen 1: {events_text}"
        assert (scope_dir / "cgroup.freeze").read_text().strip() == "1", "cgroup.freeze must be 1"

        pause2_st = _proc_start_time(pause2_pid)
        _safe_kill_pid(pause2_pid, pause2_st, signal.SIGCONT)
        pause2_proc.wait(timeout=10.0)
    finally:
        _kill_proc(pause2_proc)
        _kill_proc(sup2)
        _kill_proc(rec1_proc)
        _kill_proc(sup)
        _teardown_run(ctx, run_id, binary=af_bin)
        harness.cleanup_scope_root(sroot)


def test_pause_crash_points(tmp_path: Path) -> None:
    af_bin = harness.seam_af_bin()

    ctx1, sroot1, started1, _ = _setup_scoped_run(tmp_path, subdir="crash_locked", binary=af_bin)
    run_id1 = started1.run_id
    assert run_id1
    fault_log1 = tmp_path / "pause_locked.fault.log"
    try:
        res1 = harness.run_af_env(
            ["pause", "--run", run_id1],
            cwd=ctx1.path,
            binary=af_bin,
            home=ctx1.home,
            state_root=ctx1.state_root,
            env=_merged_test_env(
                {
                    **HUMAN_ENV,
                    "AF_TEST_FAULT": "pause.locked:kill",
                    "AF_TEST_FAULT_LOG": str(fault_log1),
                }
            ),
            timeout=15.0,
        )
        assert res1.returncode == -signal.SIGKILL
        assert harness.wait_fault(fault_log1, "pause.locked", timeout=2.0).pid > 0

        recs1 = harness.ledger_records(ctx1.common, run_id1)
        assert not any(r["type"] == "run.paused" for r in recs1), "run must remain live after pause.locked:kill"
    finally:
        _teardown_run(ctx1, run_id1, binary=af_bin)
        harness.cleanup_scope_root(sroot1)

    ctx2, sroot2, started2, _ = _setup_scoped_run(tmp_path, subdir="crash_frozen", binary=af_bin)
    run_id2 = started2.run_id
    assert run_id2
    report2 = tmp_path / "worker_frozen.json"
    status2 = tmp_path / "worker_frozen.status"
    fork_log2 = tmp_path / "worker_frozen.fork.log"
    fault_log2 = tmp_path / "pause_frozen.fault.log"
    sup2 = None
    try:
        sup2 = _spawn_worker(
            ctx2,
            run_id2,
            binary=af_bin,
            worker_args=[
                "--ignore-term", "--fork-loop", "--fork-log", str(fork_log2), "--report", str(report2),
            ],
            status_file=status2,
            extra_env={"AF_TEST_DISABLE": "sweep,timer,sup_watch"},
        )
        _wait_worker_report(report2, sup2)
        _wait_for_forks(fork_log2)

        res2 = harness.run_af_env(
            ["pause", "--run", run_id2],
            cwd=ctx2.path,
            binary=af_bin,
            home=ctx2.home,
            state_root=ctx2.state_root,
            env=_merged_test_env(
                {
                    **HUMAN_ENV,
                    "AF_TEST_FAULT": "pause.frozen:kill",
                    "AF_TEST_FAULT_LOG": str(fault_log2),
                    "AF_TEST_DISABLE": "sweep,timer,sup_watch",
                }
            ),
            timeout=15.0,
        )
        assert res2.returncode != 0
        hit2 = harness.wait_fault(fault_log2, "pause.frozen", timeout=2.0)

        scope_dir2 = sroot2 / f"run-{run_id2}"
        harness.wait_until(
            lambda: ("frozen 0" in (scope_dir2 / "cgroup.events").read_text(), "wait thawed cgroup"),
            timeout_s=10.0,
            interval_s=0.05,
        )

        _wait_for_forks(fork_log2, hit2.monotonic_ns)

        recs2 = harness.ledger_records(ctx2.common, run_id2)
        assert not any(r["type"] == "run.paused" for r in recs2), "run must remain live"
    finally:
        _kill_proc(sup2)
        _teardown_run(ctx2, run_id2, binary=af_bin)
        harness.cleanup_scope_root(sroot2)

    ctx3, sroot3, started3, _ = _setup_scoped_run(tmp_path, subdir="crash_recorded", binary=af_bin)
    run_id3 = started3.run_id
    assert run_id3 and started3.ws_path
    report3 = tmp_path / "worker_recorded.json"
    status3 = tmp_path / "worker_recorded.status"
    fork_log3 = tmp_path / "worker_recorded.fork.log"
    fault_log3 = tmp_path / "pause_recorded.fault.log"
    sup3 = None
    try:
        sup3 = _spawn_worker(
            ctx3,
            run_id3,
            binary=af_bin,
            worker_args=[
                "--ignore-term", "--fork-loop", "--fork-log", str(fork_log3), "--report", str(report3),
            ],
            status_file=status3,
            extra_env={"AF_TEST_DISABLE": "sweep,timer,sup_watch"},
        )
        data3 = _wait_worker_report(report3, sup3)
        pids3 = list(data3["all_pids"])
        _wait_for_forks(fork_log3)

        res3 = harness.run_af_env(
            ["pause", "--run", run_id3],
            cwd=ctx3.path,
            binary=af_bin,
            home=ctx3.home,
            state_root=ctx3.state_root,
            env=_merged_test_env(
                {
                    **HUMAN_ENV,
                    "AF_TEST_FAULT": "pause.recorded:kill",
                    "AF_TEST_FAULT_LOG": str(fault_log3),
                    "AF_TEST_DISABLE": "sweep,timer,sup_watch",
                }
            ),
            timeout=15.0,
        )
        assert res3.returncode != 0
        harness.wait_fault(fault_log3, "pause.recorded", timeout=2.0)

        sup3.wait(timeout=15.0)
        scope_dir3 = sroot3 / f"run-{run_id3}"
        harness.wait_until(
            lambda: harness.p1a_members_dead(pids3, scope_dir3),
            timeout_s=20.0,
            interval_s=0.1,
        )
        harness.wait_until(
            lambda: ((scope_dir3 / "cgroup.freeze").read_text().strip() == "0", "wait guard thaw"),
            timeout_s=10.0,
        )
        leaves3 = [p for p in scope_dir3.iterdir() if p.is_dir() and (p.name.startswith("worker-") or p.name.startswith("task-"))]
        assert not leaves3, f"all worker/task leaves must be removed: {leaves3}"
        stopped_forks, why = harness.p7_no_fork_after_recorded(
            fork_log3, fault_log3, target_points=("pause.recorded",)
        )
        assert stopped_forks, why

        recs3 = harness.ledger_records(ctx3.common, run_id3)
        assert recs3 and recs3[-1]["type"] == "run.paused", "last record must be run.paused"
    finally:
        _kill_proc(sup3)
        _teardown_run(ctx3, run_id3, binary=af_bin)
        harness.cleanup_scope_root(sroot3)


def test_abort_while_paused(tmp_path: Path) -> None:
    af_bin = harness.seam_af_bin()
    ctx, sroot, started, _ = _setup_scoped_run(tmp_path, binary=af_bin)
    run_id = started.run_id
    assert run_id and started.ws_path
    report = tmp_path / "worker.json"
    wstatus = tmp_path / "worker.status"
    sup = None
    try:
        sup = _spawn_worker(
            ctx,
            run_id,
            binary=af_bin,
            worker_args=["--ignore-term", "--report", str(report)],
            status_file=wstatus,
        )
        data = _wait_worker_report(report, sup)
        pids = list(data["all_pids"])

        p_res = harness.run_af_env(
            ["pause", "--run", run_id],
            cwd=ctx.path,
            binary=af_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env=_merged_test_env(HUMAN_ENV),
            timeout=20.0,
        )
        assert p_res.returncode == 0, f"pause rc={p_res.returncode}"
        sup.wait(timeout=10.0)

        ab_res = harness.run_af_env(
            ["abort", "--run", run_id],
            cwd=ctx.path,
            binary=af_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env=_merged_test_env(HUMAN_ENV),
            timeout=20.0,
        )
        assert ab_res.returncode == 0, f"abort rc={ab_res.returncode} out={ab_res.stdout} err={ab_res.stderr}"

        scope_dir = sroot / f"run-{run_id}"
        ok1a, why1a = harness.p1a_members_dead(pids, scope_dir)
        assert ok1a, why1a
        leaves = [p for p in scope_dir.iterdir() if p.is_dir() and (p.name.startswith("worker-") or p.name.startswith("task-"))] if scope_dir.is_dir() else []
        assert not leaves, f"all worker/task leaves must be removed: {leaves}"

        claim_file = ctx.path / ".agent-flow" / "runs" / run_id / "active"
        assert not claim_file.exists(), "claim file must be released after abort"

        recs = harness.ledger_records(ctx.common, run_id)
        assert recs and recs[-1]["type"] == "run.aborted", f"last record must be run.aborted, got {recs[-1]}"
    finally:
        _kill_proc(sup)
        _teardown_run(ctx, run_id, binary=af_bin)
        harness.cleanup_scope_root(sroot)


@pytest.mark.parametrize("verb,point", [
    ("pause", "pause.frozen"),
    ("resume", "resume.before_append"),
])
def test_pause_resume_promote_intent_seen_at_append(tmp_path: Path, verb: str, point: str) -> None:
    af_bin = harness.seam_af_bin()
    ctx, sroot, started, _ = _setup_scoped_run(tmp_path, binary=af_bin)
    run_id = started.run_id
    assert run_id
    env = {**HUMAN_ENV, "AF_TEST_DISABLE": "sweep,guard,timer,sup_watch"}
    cli = dict(cwd=ctx.path, binary=af_bin, home=ctx.home, state_root=ctx.state_root)
    fault_log = tmp_path / "append.fault.log"
    command = None
    try:
        if verb == "resume":
            pause = harness.run_af_env(["pause", "--run", run_id], env=_merged_test_env(env), **cli)
            assert pause.returncode == 0, pause.stdout + pause.stderr
        before = harness.ledger_records(ctx.common, run_id)
        command = harness.popen_af_env(
            [verb, "--run", run_id],
            env=_merged_test_env({
                **env,
                "AF_TEST_FAULT": f"{point}:hang",
                "AF_TEST_FAULT_LOG": str(fault_log),
            }),
            **cli,
        )
        hit = harness.wait_fault(fault_log, point, timeout=10.0)
        _wait_stopped(hit.pid)
        abort = harness.run_af_env(
            ["abort", "--run", run_id],
            env=_merged_test_env({**env, "AF_TEST_FAULT": "abort.intent_written:kill"}),
            **cli,
        )
        assert abort.returncode == -signal.SIGKILL, abort.stdout + abort.stderr
        assert harness.ledger_records(ctx.common, run_id) == before

        command.send_signal(signal.SIGCONT)
        out, err = command.communicate(timeout=10.0)
        assert command.returncode == 2, out + err
        assert err.startswith("af: run_not_live:"), err
        records = harness.ledger_records(ctx.common, run_id)
        assert records[:-1] == before
        assert records[-1]["type"] == "run.aborted"
        assert records[-1]["payload"]["via"] == "promotion"
    finally:
        _kill_proc(command)
        _teardown_run(ctx, run_id, binary=af_bin)
        harness.cleanup_scope_root(sroot)


def test_abort_intent_blocks_paused_leaf_removal_and_thaw(tmp_path: Path) -> None:
    af_bin = harness.seam_af_bin()
    ctx, sroot, started, _ = _setup_scoped_run(tmp_path, binary=af_bin)
    run_id = started.run_id
    assert run_id
    env = {**HUMAN_ENV, "AF_TEST_DISABLE": "sweep,guard,timer,sup_watch"}
    cli = dict(cwd=ctx.path, binary=af_bin, home=ctx.home, state_root=ctx.state_root)
    scope_dir = sroot / f"run-{run_id}"
    fault_log = tmp_path / "cleanup.fault.log"
    sup = None
    pause = None
    try:
        report = tmp_path / "worker.json"
        sup = _spawn_worker(
            ctx, run_id, binary=af_bin,
            worker_args=["--ignore-term", "--report", str(report)],
            status_file=tmp_path / "worker.status",
            extra_env=env,
        )
        _wait_worker_report(report, sup)
        leaves = list(scope_dir.glob("worker-*"))
        assert len(leaves) == 1
        sup.send_signal(signal.SIGSTOP)
        _wait_stopped(sup.pid)
        pause = harness.popen_af_env(
            ["pause", "--run", run_id],
            env=_merged_test_env({
                **env,
                "AF_TEST_FAULT": "reconcile.pause_cleanup:hang",
                "AF_TEST_FAULT_LOG": str(fault_log),
            }),
            **cli,
        )
        hit = harness.wait_fault(fault_log, "reconcile.pause_cleanup", timeout=10.0)
        _wait_stopped(hit.pid)
        assert "populated 0" in (scope_dir / "cgroup.events").read_text().splitlines()
        assert leaves[0].is_dir()
        abort = harness.run_af_env(
            ["abort", "--run", run_id],
            env=_merged_test_env({**env, "AF_TEST_FAULT": "abort.intent_written:kill"}),
            **cli,
        )
        assert abort.returncode == -signal.SIGKILL, abort.stdout + abort.stderr

        pause.send_signal(signal.SIGCONT)
        out, err = pause.communicate(timeout=10.0)
        assert pause.returncode == 4, out + err
        assert leaves[0].is_dir()
        assert (scope_dir / "cgroup.freeze").read_text().strip() == "1"
        assert harness.ledger_records(ctx.common, run_id)[-1]["type"] == "run.paused"

        sup.send_signal(signal.SIGCONT)
        sup.wait(timeout=10.0)
        assert leaves[0].is_dir()
    finally:
        _kill_proc(pause)
        _kill_proc(sup)
        _teardown_run(ctx, run_id, binary=af_bin)
        harness.cleanup_scope_root(sroot)


def test_continue_does_not_collect_branch_if_pause_commits_after_observation(tmp_path: Path) -> None:
    import install_helpers as ih
    import start_helpers as sh
    import test_fanout_provider_error as fanout

    af_bin = harness.seam_af_bin()
    repo, body = fanout.setup(af_bin, tmp_path, "raise SystemExit(1)\n")
    run_id = body["run"]
    disable = "sweep,guard,timer,sup_watch"
    env = {**HUMAN_ENV, "AF_TEST_DISABLE": disable}
    fault_log = tmp_path / "continue.fault.log"
    branch = fanout.launch(repo, body, "t1", {"AF_TEST_KILL_AFTER": "managed.stopped"})
    continuing = None
    try:
        out, err = branch.communicate(timeout=30.0)
        assert branch.returncode == -signal.SIGKILL, f"rc={branch.returncode} stdout={out!r} stderr={err!r}"
        records = harness.ledger_records(repo.common, run_id)
        stops = [r for r in records if r["type"] == "managed.stopped" and r.get("task") == "t1"]
        assert len(stops) == 1, stops
        assert stops[0]["payload"]["quiescent"] is True, stops
        assert stops[0]["payload"]["exit_code"] == 1, stops
        assert not any(r["type"] in {"task.failed", "task.unknown", "task.published"} for r in records)

        continuing = subprocess.Popen(
            [str(repo.binary), "continue", "--run", run_id],
            cwd=repo.leader, text=True, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
            env=ih.env(repo.home, {
                **env,
                "AF_TEST_FAULT": "continue.before_collect:hang",
                "AF_TEST_FAULT_LOG": str(fault_log),
            }),
        )
        _wait_stopped(continuing)
        assert harness.wait_fault(fault_log, "continue.before_collect", timeout=0).pid == continuing.pid
        pause = sh.af(repo, "pause", "--run", run_id, extra_env=env)
        assert pause.returncode == 0, pause.stdout + pause.stderr
        paused_records = harness.ledger_records(repo.common, run_id)
        assert paused_records[-1]["type"] == "run.paused"

        continuing.send_signal(signal.SIGCONT)
        out, err = continuing.communicate(timeout=10.0)
        assert continuing.returncode == 2, out + err
        assert err.startswith("af: run_not_live:"), err
        assert harness.ledger_records(repo.common, run_id) == paused_records
    finally:
        _kill_proc(continuing)
        _kill_proc(branch)
        sh.af(repo, "abort", "--run", run_id, extra_env=env)


def test_managed_admission_refuses_if_pause_commits_after_allocation(tmp_path: Path) -> None:
    import start_helpers as sh
    import test_fanout_provider_error as fanout

    af_bin = harness.seam_af_bin()
    scope_root = None

    def init_scope(repo):
        nonlocal scope_root
        scope_root = harness.scope_root(
            home=repo.home, state_root=repo.home / ".local/state/agent-flow",
            binary=repo.binary, cwd=repo.leader,
        )

    repo, body = fanout.setup(
        af_bin, tmp_path, "raise SystemExit(1)\n", before_start=init_scope,
    )
    assert scope_root is not None
    run_id = body["run"]
    env = {**HUMAN_ENV, "AF_TEST_DISABLE": "sweep,guard,timer,sup_watch"}
    point = "managed.before_admission"
    fault_log = tmp_path / "managed.fault.log"
    for seed_task in ("t1", "t2"):
        cut = fanout.launch(repo, body, seed_task, {
            "AF_TEST_KILL_AFTER": "managed.allocated",
        })
        cut.communicate(timeout=15.0)
        assert cut.returncode != 0
    branch = fanout.launch(repo, body, "t1", {
        "AF_TEST_FAULT": f"{point}:hang",
        "AF_TEST_FAULT_LOG": str(fault_log),
    })
    stale = retry = None
    try:
        _wait_stopped(branch)
        assert harness.wait_fault(fault_log, point, timeout=0).pid == branch.pid
        records = harness.ledger_records(repo.common, run_id)
        allocated = [r for r in records if r["type"] == "managed.allocated" and r.get("task") == "t1"]
        assert len(allocated) == 1, allocated
        assert not any(r["type"] in {"managed.started", "worker.started"} for r in records)
        claim = Path(allocated[0]["payload"]["path"]).parent / ".af-managed-task" / "launch.json"
        assert claim.parent.is_dir()
        assert not claim.exists()

        stale = fanout.launch(repo, body, "t2", {
            "AF_TEST_FAULT": f"{point}:hang",
            "AF_TEST_FAULT_LOG": str(fault_log),
        })
        _wait_stopped(stale)
        assert harness.wait_fault(fault_log, point, timeout=0, occurrence=2).pid == stale.pid
        stale_allocation, = [
            r for r in harness.ledger_records(repo.common, run_id)
            if r["type"] == "managed.allocated" and r.get("task") == "t2"
        ]
        stale_claim = Path(stale_allocation["payload"]["path"]).parent / ".af-managed-task" / "launch.json"
        assert stale_claim.parent.is_dir()
        assert not stale_claim.exists(), stale_claim

        pause = sh.af(repo, "pause", "--run", run_id, extra_env=env)
        assert pause.returncode == 0, pause.stdout + pause.stderr
        paused_records = harness.ledger_records(repo.common, run_id)
        assert paused_records[-1]["type"] == "run.paused"
        ledger = repo.common / "agent-flow" / "runs" / run_id / "ledger.jsonl"
        paused_bytes = ledger.read_bytes()

        branch.send_signal(signal.SIGCONT)
        out, err = branch.communicate(timeout=10.0)
        assert ledger.read_bytes() == paused_bytes, out + err
        assert not claim.exists(), claim
        assert branch.returncode == 2, out + err
        assert err.startswith("af: run_not_live:"), err

        resumed = sh.af(repo, "resume", "--run", run_id, extra_env=env)
        assert resumed.returncode == 0, resumed.stdout + resumed.stderr
        old_attempt = allocated[0]["attempt"]
        resumed_records = harness.ledger_records(repo.common, run_id)
        resumed_attempts = {
            (r["task"], r["attempt"], r["payload"]["supersedes_attempt"])
            for r in resumed_records[len(paused_records):]
            if r["type"] == "attempt.reserved" and r.get("task") in {"t1", "t2"}
            and r["payload"]["cause"] == "resume"
        }
        stale_attempt = stale_allocation["attempt"]
        assert resumed_attempts == {
            ("t1", old_attempt + 1, old_attempt),
            ("t2", stale_attempt + 1, stale_attempt),
        }

        resumed_bytes = ledger.read_bytes()
        stale.send_signal(signal.SIGCONT)
        out, err = stale.communicate(timeout=10.0)
        assert stale.returncode == 2, out + err
        assert err.startswith("af: stale_attempt:"), err
        assert ledger.read_bytes() == resumed_bytes, out + err
        assert not stale_claim.exists(), stale_claim

        joined = "scope.joined"
        retry = fanout.launch(repo, body, "t1", {
            "AF_TEST_FAULT": f"{joined}:hang",
            "AF_TEST_FAULT_LOG": str(fault_log),
        })
        _wait_stopped(retry)
        assert harness.wait_fault(fault_log, joined, timeout=0).pid == retry.pid
        scope_dir = scope_root / f"run-{run_id}"
        task_leaf, = scope_dir.glob("task-t1-*")
        pid, = (task_leaf / "cgroup.procs").read_text().splitlines()
        assert int(pid) > 0
        assert not any(
            r["type"] in {"managed.started", "worker.started"} and r.get("task") == "t1"
            for r in harness.ledger_records(repo.common, run_id)
        )
        retry.send_signal(signal.SIGCONT)
        out, err = retry.communicate(timeout=30.0)
        assert retry.returncode == 2, out + err
        assert json.loads(out.splitlines()[0])["cause"] == "crash", out + err
        started = [r for r in harness.ledger_records(repo.common, run_id)
                   if r["type"] == "worker.started" and r.get("task") == "t1"]
        assert [(r["attempt"], r["payload"]["pid"]) for r in started] == [
            (old_attempt + 1, int(pid)),
        ]
        assert not claim.exists(), claim
    finally:
        _kill_proc(retry)
        _kill_proc(stale)
        _kill_proc(branch)
        sh.af(repo, "abort", "--run", run_id, extra_env=env)
        harness.cleanup_scope_root(scope_root)


def test_progress_verbs_refuse_while_paused(tmp_path: Path) -> None:
    af_bin = harness.seam_af_bin()
    ctx, sroot, started, _ = _setup_scoped_run(tmp_path, binary=af_bin)
    run_id = started.run_id
    assert run_id and started.ws_path
    report = tmp_path / "worker.json"
    wstatus = tmp_path / "worker.status"
    sup = None
    try:
        sup = _spawn_worker(
            ctx,
            run_id,
            binary=af_bin,
            worker_args=["--ignore-term", "--report", str(report)],
            status_file=wstatus,
        )
        _wait_worker_report(report, sup)

        p_res = harness.run_af_env(
            ["pause", "--run", run_id],
            cwd=ctx.path,
            binary=af_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env=_merged_test_env(HUMAN_ENV),
            timeout=20.0,
        )
        assert p_res.returncode == 0, f"pause rc={p_res.returncode}"
        sup.wait(timeout=10.0)

        cont_res = harness.run_af_env(
            ["continue", "--run", run_id],
            cwd=ctx.path,
            binary=af_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env=_merged_test_env(HUMAN_ENV),
            timeout=15.0,
        )
        assert cont_res.returncode == 2, (cont_res.returncode, cont_res.stdout, cont_res.stderr)
        first_line = cont_res.stderr.partition("\n")[0]
        assert first_line.startswith("af: run_not_live: ") and "paused" in first_line, cont_res.stderr

        recs = harness.ledger_records(ctx.common, run_id)
        assert recs[-1]["type"] == "run.paused", "ledger must remain paused without append"
    finally:
        _kill_proc(sup)
        _teardown_run(ctx, run_id, binary=af_bin)
        harness.cleanup_scope_root(sroot)


def test_old_kit_cannot_read_paused_ledger(tmp_path: Path) -> None:
    af_bin = harness.seam_af_bin()
    old_bin = harness.old_af_bin()

    ctx, sroot, started, _ = _setup_scoped_run(tmp_path, subdir="old_read_new", binary=af_bin)
    run_id = started.run_id
    assert run_id
    try:
        p_res = harness.run_af_env(
            ["pause", "--run", run_id],
            cwd=ctx.path,
            binary=af_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env=_merged_test_env(HUMAN_ENV),
            timeout=20.0,
        )
        assert p_res.returncode == 0, f"pause rc={p_res.returncode}"

        export_file = tmp_path / "paused.afexport"
        exp_res = harness.run_af_env(
            ["export", "--run", run_id, "--out", str(export_file)],
            cwd=ctx.path,
            binary=af_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            timeout=15.0,
        )
        assert exp_res.returncode == 0, f"export rc={exp_res.returncode} {exp_res.stdout}{exp_res.stderr}"
        assert export_file.is_file()

        old_replay = harness.run_af_env(
            ["replay", "--export", str(export_file)],
            cwd=tmp_path,
            binary=old_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            timeout=15.0,
        )
        assert old_replay.returncode == 2, f"old replay must fail on paused ledger: {old_replay.stdout}{old_replay.stderr}"
        old_report = json.loads(old_replay.stdout)
        paused_line = next(
            line for line, record in enumerate(harness.ledger_records(ctx.common, run_id), 1)
            if record["type"] == "run.paused"
        )
        assert old_report["error"]["line"] == paused_line
        assert old_report["error"]["kind"] == "ledger_corrupt"
        assert old_report["error"]["detail"] == 'unknown record type "run.paused"'

        old_res = harness.run_af_env(
            ["continue", "--run", run_id],
            cwd=ctx.path,
            binary=old_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env=_merged_test_env(HUMAN_ENV),
            timeout=15.0,
        )
        assert old_res.returncode == 2, f"old bin must reject paused ledger with rc=2 (run_not_live), got rc={old_res.returncode}"
    finally:
        _teardown_run(ctx, run_id, binary=af_bin)
        harness.cleanup_scope_root(sroot)

    base_old = tmp_path / "new_read_old"
    ctx_old = harness.new_repo(
        base_old / "repo",
        binary=old_bin,
        state_root=base_old / "state",
        home=base_old / "home",
        install_args=("--ci",),
    )
    started_old = harness.start_run(
        ctx_old,
        binary=old_bin,
        composition=harness.DEFAULT_COMPOSITION,
        spec_text=harness.DEFAULT_SPEC,
    )
    run_id_old = started_old.run_id
    assert run_id_old
    try:
        old_export = tmp_path / "old.afexport"
        old_exp_res = harness.run_af_env(
            ["export", "--run", run_id_old, "--out", str(old_export)],
            cwd=ctx_old.path,
            binary=old_bin,
            home=ctx_old.home,
            state_root=ctx_old.state_root,
            timeout=15.0,
        )
        assert old_exp_res.returncode == 0, f"old export rc={old_exp_res.returncode} {old_exp_res.stdout}{old_exp_res.stderr}"
        assert old_export.is_file()

        new_replay = harness.run_af_env(
            ["replay", "--export", str(old_export)],
            cwd=tmp_path,
            binary=af_bin,
            home=ctx_old.home,
            state_root=ctx_old.state_root,
            timeout=15.0,
        )
        assert new_replay.returncode == 0, f"new replay must succeed on old ledger: {new_replay.stdout}{new_replay.stderr}"

        new_status = harness.run_af_env(
            ["status", "--run", run_id_old],
            cwd=ctx_old.path,
            binary=af_bin,
            home=ctx_old.home,
            state_root=ctx_old.state_root,
            env=_merged_test_env({"AF_TEST_DISABLE": "relay_capability"}),
            timeout=15.0,
        )
        assert new_status.returncode == 0, f"new af must read old ledger cleanly: {new_status.stdout}{new_status.stderr}"
    finally:
        _teardown_run(ctx_old, run_id_old, binary=af_bin)


def test_replacement_worker_inleaf_pause_replaces_stale_request(tmp_path: Path) -> None:
    af_bin = harness.seam_af_bin()
    ctx, sroot, started, _ = _setup_scoped_run(tmp_path, binary=af_bin)
    run_id = started.run_id
    assert run_id and started.ws_path
    report1 = tmp_path / "worker1.json"
    report2 = tmp_path / "worker2.json"
    req_file = ctx.common / "agent-flow" / "runs" / run_id / "pause.request"
    sup1 = None
    sup2 = None
    try:
        sup1 = _spawn_worker(
            ctx,
            run_id,
            binary=af_bin,
            worker_args=[
                "--ignore-term",
                "--call",
                f"{af_bin} pause --run {run_id}",
                "--report",
                str(report1),
            ],
            status_file=tmp_path / "worker1.status",
            extra_env={"AF_TEST_DISABLE": "sup_watch"},
        )
        data1 = _wait_worker_report(report1, sup1, timeout_s=15.0)

        def _first_call_done() -> tuple[bool, str]:
            if report1.is_file():
                parsed = json.loads(report1.read_text(encoding="utf-8"))
                if parsed.get("call_exit_code") is not None:
                    return True, "ok"
            return False, "waiting worker1 pause call"

        harness.wait_until(_first_call_done, timeout_s=15.0, interval_s=0.02)
        assert json.loads(report1.read_text(encoding="utf-8"))["call_exit_code"] == 4
        assert req_file.is_file()

        for p in data1["all_pids"]:
            try:
                os.kill(p, signal.SIGKILL)
            except OSError:
                pass
        try:
            os.kill(sup1.pid, signal.SIGKILL)
        except OSError:
            pass
        sup1.wait(timeout=5.0)
        assert req_file.is_file()

        sup2 = _spawn_worker(
            ctx,
            run_id,
            binary=af_bin,
            worker_args=[
                "--ignore-term",
                "--call",
                f"{af_bin} pause --run {run_id}",
                "--report",
                str(report2),
            ],
            status_file=tmp_path / "worker2.status",
            extra_env={"AF_TEST_DISABLE": "sweep"},
        )

        def _paused_by_request() -> tuple[bool, str]:
            recs = harness.ledger_records(ctx.common, run_id)
            if recs and recs[-1]["type"] == "run.paused":
                if recs[-1].get("payload", {}).get("cause") == "request":
                    return True, "ok"
            return False, "waiting run.paused cause=request"

        harness.wait_until(_paused_by_request, timeout_s=20.0, interval_s=0.05)
        harness.wait_until(lambda: (not req_file.exists(), "waiting pause.request cleanup"), timeout_s=10.0, interval_s=0.05)
        sup2.wait(timeout=15.0)

        data2 = json.loads(report2.read_text(encoding="utf-8"))
        assert data2["call_exit_code"] == 4, data2
        stdout_json = json.loads(data2["call_stdout"].strip())
        assert stdout_json.get("accepted") is True, stdout_json
        assert stdout_json.get("pause_request") is True, stdout_json
        assert stdout_json.get("run") == run_id, stdout_json
        assert stdout_json.get("leaf") == "worker-1", stdout_json

        scope_dir = sroot / f"run-{run_id}"
        if scope_dir.is_dir():
            events = (scope_dir / "cgroup.events").read_text(encoding="ascii").splitlines()
            assert "populated 0" in events, events
            assert (scope_dir / "cgroup.freeze").read_text(encoding="ascii").strip() == "0"
            leaves = [p for p in scope_dir.iterdir() if p.is_dir() and p.name.startswith("worker-")]
            assert not leaves, leaves
    finally:
        _kill_proc(sup2)
        _kill_proc(sup1)
        _teardown_run(ctx, run_id, binary=af_bin)
        harness.cleanup_scope_root(sroot)


def _hold_unowned_ledger_lock(lock_path: Path) -> subprocess.Popen[str]:
    proc = subprocess.Popen(
        [
            sys.executable,
            "-c",
            "import fcntl, sys, time\n"
            "with open(sys.argv[1], 'rb') as fh:\n"
            "    fcntl.flock(fh.fileno(), fcntl.LOCK_EX)\n"
            "    print('locked', flush=True)\n"
            "    time.sleep(60)\n",
            str(lock_path),
        ],
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        text=True,
    )
    assert proc.stdout is not None
    line = proc.stdout.readline().strip()
    assert line == "locked", f"failed holding lock: {line!r}"
    os.kill(proc.pid, signal.SIGSTOP)
    _wait_stopped(proc.pid)
    return proc


def test_pause_recovers_from_stalled_unowned_ledger_lock(tmp_path: Path) -> None:
    af_bin = harness.seam_af_bin()

    ctx1, sroot1, started1, _ = _setup_scoped_run(tmp_path, subdir="supervised_lock", binary=af_bin)
    run_id1 = started1.run_id
    assert run_id1
    run_dir1 = ctx1.common / "agent-flow" / "runs" / run_id1
    lock_path1 = run_dir1 / "ledger.lock"
    owner_file1 = run_dir1 / "ledger.lock.owner"
    req_file1 = run_dir1 / "pause.request"
    call_ready1 = tmp_path / "sup_lock_ready"
    report1 = tmp_path / "sup_lock_report.json"
    sup1 = None
    holder1 = None
    try:
        sup1 = _spawn_worker(
            ctx1,
            run_id1,
            binary=af_bin,
            worker_args=[
                "--ignore-term",
                "--call",
                f"{af_bin} pause --run {run_id1}",
                "--call-ready-file",
                str(call_ready1),
                "--report",
                str(report1),
            ],
            status_file=tmp_path / "sup_lock.status",
            extra_env={"AF_TEST_DISABLE": "sweep,guard,timer"},
        )
        _wait_worker_report(report1, sup1, timeout_s=15.0)
        holder1 = _hold_unowned_ledger_lock(lock_path1)
        assert not owner_file1.exists()
        call_ready1.touch()

        def _paused1() -> tuple[bool, str]:
            recs = harness.ledger_records(ctx1.common, run_id1)
            if recs and recs[-1]["type"] == "run.paused" and recs[-1]["payload"].get("cause") == "request":
                return True, "ok"
            return False, "waiting supervised pause after unowned lock recovery"

        harness.wait_until(_paused1, timeout_s=25.0, interval_s=0.1)
        harness.wait_until(lambda: (not req_file1.exists(), "waiting req cleanup"), timeout_s=10.0, interval_s=0.05)
        sup1.wait(timeout=15.0)
        assert holder1.wait(timeout=10.0) == -signal.SIGKILL
        holder1 = None

        scope_dir1 = sroot1 / f"run-{run_id1}"
        if scope_dir1.is_dir():
            events1 = (scope_dir1 / "cgroup.events").read_text(encoding="ascii").splitlines()
            assert "populated 0" in events1, events1
            assert (scope_dir1 / "cgroup.freeze").read_text(encoding="ascii").strip() == "0"
            assert not [p for p in scope_dir1.iterdir() if p.is_dir() and p.name.startswith("worker-")]
    finally:
        _kill_proc(holder1)
        _kill_proc(sup1)
        _teardown_run(ctx1, run_id1, binary=af_bin)
        harness.cleanup_scope_root(sroot1)

    ctx2, sroot2, started2, _ = _setup_scoped_run(tmp_path, subdir="reconcile_lock", binary=af_bin)
    run_id2 = started2.run_id
    assert run_id2
    run_dir2 = ctx2.common / "agent-flow" / "runs" / run_id2
    lock_path2 = run_dir2 / "ledger.lock"
    owner_file2 = run_dir2 / "ledger.lock.owner"
    fault_log2 = tmp_path / "rec_lock.fault.log"
    report2 = tmp_path / "rec_lock_report.json"
    sup2 = None
    holder2 = None
    try:
        sup2 = _spawn_worker(
            ctx2,
            run_id2,
            binary=af_bin,
            worker_args=["--ignore-term", "--report", str(report2)],
            status_file=tmp_path / "rec_lock.status",
            extra_env={"AF_TEST_DISABLE": "sweep,guard,timer,sup_watch"},
        )
        data2 = _wait_worker_report(report2, sup2, timeout_s=15.0)
        pids2 = list(data2["all_pids"])

        p2_res = harness.run_af_env(
            ["pause", "--run", run_id2],
            cwd=ctx2.path,
            binary=af_bin,
            home=ctx2.home,
            state_root=ctx2.state_root,
            env=_merged_test_env(
                {
                    **HUMAN_ENV,
                    "AF_TEST_DISABLE": "sweep,guard,timer,sup_watch",
                    "AF_TEST_FAULT": "pause.recorded:kill",
                    "AF_TEST_FAULT_LOG": str(fault_log2),
                }
            ),
            timeout=15.0,
        )
        assert p2_res.returncode == -signal.SIGKILL
        assert harness.wait_fault(fault_log2, "pause.recorded", timeout=2.0).pid > 0

        holder2 = _hold_unowned_ledger_lock(lock_path2)
        assert not owner_file2.exists()

        rec2 = harness.run_af_env(
            ["reconcile", "--run", run_id2],
            cwd=ctx2.path,
            binary=af_bin,
            home=ctx2.home,
            state_root=ctx2.state_root,
            env=_merged_test_env({"AF_TEST_DISABLE": "sweep,guard,timer,sup_watch"}),
            timeout=25.0,
        )
        assert rec2.returncode == 0, rec2.stdout + rec2.stderr
        assert holder2.wait(timeout=10.0) == -signal.SIGKILL
        holder2 = None
        sup2.wait(timeout=15.0)

        scope_dir2 = sroot2 / f"run-{run_id2}"
        ok1a, why1a = harness.p1a_members_dead(pids2, scope_dir2)
        assert ok1a, why1a
        assert (scope_dir2 / "cgroup.freeze").read_text(encoding="ascii").strip() == "0"
        assert not [p for p in scope_dir2.iterdir() if p.is_dir() and p.name.startswith("worker-")]
    finally:
        _kill_proc(holder2)
        _kill_proc(sup2)
        _teardown_run(ctx2, run_id2, binary=af_bin)
        harness.cleanup_scope_root(sroot2)


def test_resume_collects_original_successful_single_managed_candidate(tmp_path: Path) -> None:
    import install_helpers as ih
    import managed_helpers as mh
    import start_helpers as sh

    binary = harness.seam_af_bin()
    repo, body = mh.setup(binary, tmp_path)
    run = body["run"]
    env = {**HUMAN_ENV, "AF_TEST_DISABLE": "sweep,guard,timer,sup_watch"}
    worker = mh.start(repo, body, {**env, "AF_TEST_KILL_AFTER": "managed.stopped"})
    try:
        out, err = worker.communicate(timeout=45)
        assert worker.returncode == -signal.SIGKILL, out + err
        [allocation] = mh.records(repo, body, "managed.allocated")
        [stop] = mh.records(repo, body, "managed.stopped")
        assert stop["payload"]["quiescent"] and stop["payload"]["exit_code"] == 0
        original = allocation["attempt"]
        candidate = json.loads(
            (Path(allocation["payload"]["path"]) / "history.json").read_text()
        )["sha"]
        assert not mh.records(repo, body, "managed.collected")
        for attempt in (original + 1, original + 2):
            paused = sh.af(repo, "pause", "--run", run, extra_env=env)
            assert paused.returncode == 0, paused.stdout + paused.stderr
            resumed = sh.af(repo, "resume", "--run", run, extra_env=env)
            assert resumed.returncode == 0, resumed.stdout + resumed.stderr
            reservation = mh.records(repo, body, "attempt.reserved")[-1]
            assert reservation["payload"]["cause"] == "resume"
            assert reservation["attempt"] == attempt

        collected = sh.af(repo, "run-tasks", "--collect", "--run", run, extra_env=env)
        assert collected.returncode == 0, collected.stdout + collected.stderr
        assert sh.report(collected)["candidate"] == candidate
        assert ih.git(sh.ws_of(body), "rev-parse", "HEAD") == candidate
        for kind in ("managed.collected", "managed.applied", "worker.started"):
            [record] = mh.records(repo, body, kind)
            assert record["attempt"] == original
        checkpoint = mh.records(repo, body, "handoff.written")[-1]
        assert checkpoint["payload"]["valid"] and checkpoint["attempt"] == original
        assert mh.records(repo, body, "attempt.reserved")[-1]["attempt"] == original + 2

        repeated = sh.af(repo, "run-tasks", "--collect", "--run", run, extra_env=env)
        assert repeated.returncode == 0, repeated.stdout + repeated.stderr
        assert sh.report(repeated)["result"] == "already_applied"
        assert len(mh.records(repo, body, "managed.applied")) == 1
    finally:
        _kill_proc(worker)
        sh.af(repo, "abort", "--run", run, extra_env=env)


def test_resume_replaces_a_running_single_managed_worker(tmp_path: Path) -> None:
    for timed_out in (False, True):
        case = tmp_path / ("timeout" if timed_out else "normal")
        case.mkdir()
        _resume_replaces_a_running_single_managed_worker(case, timed_out=timed_out)


def _resume_replaces_a_running_single_managed_worker(tmp_path: Path, *, timed_out: bool) -> None:
    import install_helpers as ih
    import managed_helpers as mh
    import start_helpers as sh

    binary = harness.seam_af_bin()
    root = None

    def scope_repo(repo) -> None:
        nonlocal root
        root = harness.scope_root(
            home=repo.home, state_root=repo.home / ".local/state/agent-flow",
            binary=binary, cwd=repo.leader,
        )

    program = (
        'if json.loads(os.environ["AF_MANAGED_BINDING"])["attempt"] == 1:\n'
        '    Path("running").write_text(str(os.getpid()))\n'
        '    time.sleep(90)\n'
        + mh.FINISH
    )
    repo, body = mh.setup(binary, tmp_path, program, configure=scope_repo)
    run = body["run"]
    assert root is not None
    env = {**HUMAN_ENV, "AF_TEST_DISABLE": "sweep,guard,timer,sup_watch"}
    worker = mh.start(repo, body, {**env, "AF_TEST_MANAGED_TIMEOUT_S": "6"} if timed_out else env)
    pause_process = None
    replacement = None
    try:
        [allocation] = mh.wait(lambda: mh.records(repo, body, "managed.allocated"))
        old_attempt = allocation["attempt"]
        assert old_attempt == 1
        leaf_name = f"task-{allocation['task']}-{old_attempt}"
        scope = root / f"run-{run}"
        leaf = scope / leaf_name
        run_dir = repo.common / "agent-flow" / "runs" / run
        receipt = run_dir / "scope" / f"{leaf_name}.json"
        marker = Path(allocation["payload"]["path"]) / "running"
        mh.wait(lambda: marker.is_file() and marker.read_text().isdigit())
        child_pid = int(marker.read_text())
        admitted = json.loads(receipt.read_bytes())
        assert admitted["state"] == "admitted"
        assert admitted["supervisor"] == {"pid": worker.pid, "start_time": _proc_start_time(worker.pid)}
        assert admitted["child"] == {"pid": child_pid, "start_time": _proc_start_time(child_pid)}
        assert str(child_pid) in (leaf / "cgroup.procs").read_text().splitlines()
        assert "populated 1" in (leaf / "cgroup.events").read_text().splitlines()
        assert worker.poll() is None and not mh.records(repo, body, "managed.stopped")

        if timed_out:
            fault_log = tmp_path / "pause.fault.log"
            pause_process = subprocess.Popen(
                [str(binary), "pause", "--run", run], cwd=repo.leader,
                env=ih.env(repo.home, {
                    **env, "AF_TEST_FAULT": "pause.frozen:hang", "AF_TEST_FAULT_LOG": str(fault_log),
                }),
                stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True,
            )
            assert harness.wait_fault(fault_log, "pause.frozen", timeout=10.0).pid == pause_process.pid
            _wait_stopped(pause_process)
            lock = (run_dir / "ledger.lock").stat()

            def supervisor_waits_for_lock() -> tuple[bool, str]:
                for line in Path("/proc/locks").read_text().splitlines():
                    fields = line.split()
                    if len(fields) < 7 or fields[1:3] != ["->", "FLOCK"] or fields[5] != str(worker.pid):
                        continue
                    major, minor, inode = fields[6].split(":")
                    if (int(major, 16), int(minor, 16), int(inode)) == (
                        os.major(lock.st_dev), os.minor(lock.st_dev), lock.st_ino,
                    ):
                        return True, "supervisor is waiting for the run lock"
                return False, "waiting for the timed-out supervisor to request the run lock"

            harness.wait_until(supervisor_waits_for_lock, timeout_s=10.0, interval_s=0.02)
            assert "populated 1" in (leaf / "cgroup.events").read_text().splitlines()
        worker.send_signal(signal.SIGSTOP)
        _wait_stopped(worker)
        if pause_process is not None:
            pause_process.send_signal(signal.SIGCONT)
            out, err = pause_process.communicate(timeout=15)
            paused = subprocess.CompletedProcess(pause_process.args, pause_process.returncode, out, err)
        else:
            paused = sh.af(repo, "pause", "--run", run, extra_env=env)
        assert paused.returncode == 4, paused.stdout + paused.stderr
        assert {"what": "receipt", "why": "managed_supervisor_cleanup"} in sh.report(paused)["pending"]
        assert not leaf.exists() and json.loads(receipt.read_bytes()) == admitted
        assert "populated 0" in (scope / "cgroup.events").read_text().splitlines()
        assert (scope / "cgroup.freeze").read_text().strip() == "0"
        assert not mh.records(repo, body, "managed.stopped")
        before = (run_dir / "ledger.jsonl").read_bytes()
        refused = sh.af(repo, "resume", "--run", run, extra_env=env)
        assert refused.returncode == 2 and refused.stderr.startswith("af: unknown_unresolved:"), refused
        assert (run_dir / "ledger.jsonl").read_bytes() == before

        worker.send_signal(signal.SIGCONT)
        out, err = worker.communicate(timeout=20)
        assert worker.returncode == 2, out + err
        [pause] = mh.records(repo, body, "run.paused")
        [started] = mh.records(repo, body, "managed.started")
        [stop] = mh.records(repo, body, "managed.stopped")
        assert started["seq"] < pause["seq"] < stop["seq"]
        assert started["payload"]["supervisor_pid"] == worker.pid
        assert stop["attempt"] == old_attempt
        assert stop["payload"]["generation"] == allocation["payload"]["generation"]
        assert stop["payload"]["invocation"] == allocation["payload"]["invocation"]
        assert stop["payload"]["quiescent"] and stop["payload"]["signal"] == signal.SIGKILL
        assert stop["payload"]["timed_out"] is timed_out
        assert not _pid_alive(child_pid) and not leaf.exists()
        assert "populated 0" in (scope / "cgroup.events").read_text().splitlines()
        assert not mh.records(repo, body, "managed.collected")
        assert not mh.records(repo, body, "managed.applied")
        original_head = ih.git(sh.ws_of(body), "rev-parse", "HEAD")

        resumed = sh.af(repo, "resume", "--run", run, extra_env=env)
        assert resumed.returncode == 0, resumed.stdout + resumed.stderr
        assert sh.report(resumed)["attempt"] == old_attempt + 1
        reservation = mh.records(repo, body, "attempt.reserved")[-1]
        assert reservation["payload"]["cause"] == "resume"
        assert reservation["payload"]["supersedes_attempt"] == old_attempt
        assert reservation["attempt"] == old_attempt + 1
        rejected = sh.af(repo, "run-tasks", "--collect", "--run", run, extra_env=env)
        assert rejected.returncode == 2, rejected.stdout + rejected.stderr
        assert ih.git(sh.ws_of(body), "rev-parse", "HEAD") == original_head
        assert not mh.records(repo, body, "managed.collected")

        replacement = mh.start(repo, body, env)
        result = mh.finish(replacement)
        first, second = mh.records(repo, body, "managed.allocated")
        assert first == allocation and second["attempt"] == old_attempt + 1
        assert second["payload"]["generation"] == allocation["payload"]["generation"] + 1
        for kind in ("managed.collected", "managed.applied"):
            [record] = mh.records(repo, body, kind)
            assert record["attempt"] == second["attempt"]
        assert ih.git(sh.ws_of(body), "rev-parse", "HEAD") == result["candidate"]
    finally:
        _kill_proc(pause_process)
        _kill_proc(replacement)
        _kill_proc(worker)
        sh.af(repo, "abort", "--run", run, extra_env=env)
        harness.cleanup_scope_root(root)


def test_pause_keeps_run_caches_until_abort(tmp_path: Path) -> None:
    import install_helpers as ih

    binary = harness.seam_af_bin()
    ctx, root, started, _ = _setup_scoped_run(tmp_path, binary=binary)
    run = started.run_id
    assert run and started.ws_path
    repo_id = (ctx.common / "agent-flow" / "repo-id").read_text().strip()
    verify = ctx.state_root / "verify" / repo_id / run / "1" / "artifact"
    caches = [
        ctx.state_root / "cache" / run / "marker",
        ctx.common / "agent-flow" / "cache" / run / "marker",
    ]
    git_dir = Path(ih.git(started.ws_path, "rev-parse", "--absolute-git-dir"))
    index_lock = git_dir / "index.lock"
    for path in [verify, *caches, index_lock]:
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(b"marker")

    def af(verb: str) -> subprocess.CompletedProcess[str]:
        return harness.run_af_env(
            [verb, "--run", run], cwd=ctx.path, binary=binary, home=ctx.home,
            state_root=ctx.state_root, env=HUMAN_ENV, timeout=25.0,
        )

    try:
        paused = af("pause")
        assert paused.returncode == 0, paused.stdout + paused.stderr
        assert not verify.parent.parent.exists() and not index_lock.exists()
        assert [path.read_bytes() for path in caches] == [b"marker", b"marker"]
        board = harness.run_af_env(
            ["status", "--board", "--run", run], cwd=ctx.path, binary=binary, home=ctx.home,
            state_root=ctx.state_root, env=HUMAN_ENV, timeout=10.0,
        )
        assert board.returncode == 0, board.stdout + board.stderr
        [row] = json.loads(board.stdout)["runs"]
        assert row["run"] == run and row["cleanup"]["pending"] == []
        aborted = af("abort")
        assert aborted.returncode == 0, aborted.stdout + aborted.stderr
        assert all(not path.parent.exists() for path in caches)
    finally:
        _teardown_run(ctx, run, binary)
        harness.cleanup_scope_root(root)


def test_fanout_stop_rechecks_proof_after_cleanup_lock_timeout(tmp_path: Path) -> None:
    import install_helpers as ih
    import start_helpers as sh
    import test_fanout_provider_error as fanout

    binary = harness.seam_af_bin()
    root = None

    def scope_repo(repo) -> None:
        nonlocal root
        root = harness.scope_root(
            home=repo.home, state_root=repo.home / ".local/state/agent-flow",
            binary=binary, cwd=repo.leader,
        )

    repo, body = fanout.setup(binary, tmp_path, "time.sleep(90)\n", before_start=scope_repo)
    run = body["run"]
    assert root is not None
    env = {
        **HUMAN_ENV,
        "AF_TEST_DISABLE": "sweep,guard,timer,sup_watch,pause_cancels_tasks",
    }
    pause_fault = tmp_path / "pause.fault.log"
    worker = fanout.launch(repo, body, "t1", {**env, "AF_TEST_KILL_AFTER": "managed.stopped"})
    pause = None
    try:
        run_dir = repo.common / "agent-flow" / "runs" / run
        receipt = run_dir / "scope" / "task-t1-1.json"
        leaf = root / f"run-{run}" / "task-t1-1"
        harness.wait_until(
            lambda: (
                receipt.is_file()
                and json.loads(receipt.read_bytes())["state"] == "admitted"
                and "populated 1" in (leaf / "cgroup.events").read_text(),
                "waiting for the admitted task leaf",
            ),
            timeout_s=15.0,
        )
        before = receipt.read_bytes()
        admitted = json.loads(before)
        supervisor_start = _proc_start_time(worker.pid)
        assert supervisor_start is not None
        assert admitted["supervisor"] == {"pid": worker.pid, "start_time": supervisor_start}
        lock_stat = (run_dir / "ledger.lock").stat()
        lock_id = (os.major(lock_stat.st_dev), os.minor(lock_stat.st_dev), lock_stat.st_ino)
        harness.wait_until(
            lambda: (
                not any(
                    len(fields) >= 6
                    and fields[1] == "FLOCK"
                    and int(fields[4]) == worker.pid
                    and tuple(int(p, 16) if idx < 2 else int(p) for idx, p in enumerate(fields[5].split(":"))) == lock_id
                    for line in Path("/proc/locks").read_text().splitlines()
                    for fields in [line.split()]
                ),
                "waiting for task supervisor to release admission run lock",
            ),
            timeout_s=15.0,
            interval_s=0.02,
        )
        worker.send_signal(signal.SIGSTOP)
        _wait_stopped(worker)
        child = admitted["child"]
        assert _proc_start_time(child["pid"]) == child["start_time"]
        assert str(child["pid"]) in (leaf / "cgroup.procs").read_text().splitlines()
        assert "populated 1" in (leaf / "cgroup.events").read_text().splitlines()

        pause = subprocess.Popen(
            [str(repo.binary), "pause", "--run", run], cwd=repo.leader,
            env=ih.env(repo.home, _merged_test_env({
                **env, "AF_TEST_FAULT": "reconcile.pause_cleanup:hang",
                "AF_TEST_FAULT_LOG": str(pause_fault),
            })),
            text=True, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
        )
        hit = harness.wait_fault(pause_fault, "reconcile.pause_cleanup", timeout=10.0)
        assert hit.pid == pause.pid
        _wait_stopped(pause)
        assert "populated 0" in (leaf / "cgroup.events").read_text().splitlines()
        assert receipt.read_bytes() == before

        lock_stat = (run_dir / "ledger.lock").stat()
        lock_id = (os.major(lock_stat.st_dev), os.minor(lock_stat.st_dev), lock_stat.st_ino)

        def lock_waiter(after: float) -> tuple[bool, str]:
            waiters = set()
            holders = set()
            for line in Path("/proc/locks").read_text().splitlines():
                fields = line.split()
                waiting = fields[1:2] == ["->"]
                entry = fields[2 if waiting else 1 :]
                if len(entry) < 5 or entry[0] != "FLOCK":
                    continue
                major, minor, inode = entry[4].split(":")
                if (int(major, 16), int(minor, 16), int(inode)) == lock_id:
                    (waiters if waiting else holders).add(int(entry[3]))
            assert holders == {pause.pid}, holders
            assert worker.poll() is None
            return time.monotonic() >= after and worker.pid in waiters, "waiting for task supervisor flock contention"

        assert _proc_start_time(worker.pid) == supervisor_start
        worker.send_signal(signal.SIGCONT)
        harness.wait_until(lambda: lock_waiter(0.0), timeout_s=5.0, interval_s=0.02)
        after_cleanup_timeout = time.monotonic() + 5.25
        harness.wait_until(lambda: lock_waiter(after_cleanup_timeout), timeout_s=10.0, interval_s=0.02)
        assert not fanout.causes(repo, body, "managed.stopped", "t1")
        pause.send_signal(signal.SIGCONT)
        out, err = pause.communicate(timeout=15)
        assert pause.returncode == 4, out + err
        assert json.loads(out.splitlines()[0])["pending"] == [
            {"what": "receipt", "why": "managed_supervisor_cleanup"},
        ]
        assert not leaf.exists() and receipt.read_bytes() == before

        out, err = worker.communicate(timeout=15)
        assert worker.returncode == -signal.SIGKILL, out + err
        [(attempt, stop)] = fanout.causes(repo, body, "managed.stopped", "t1")
        assert attempt == 1 and stop["signal"] == signal.SIGKILL and stop["quiescent"]
        resumed = sh.af(repo, "resume", "--run", run, extra_env=env)
        assert resumed.returncode == 0, resumed.stdout + resumed.stderr
        collected = sh.af(repo, "run-tasks", "--collect", "--run", run, "--task", "t1", extra_env=env)
        assert collected.returncode == 2, collected.stdout + collected.stderr
        assert sh.report(collected)["cause"] == "signal"
        assert fanout.causes(repo, body, "task.failed", "t1") == [(1, {"cause": "signal"})]
    finally:
        _kill_proc(pause)
        _kill_proc(worker)
        sh.af(repo, "abort", "--run", run, extra_env=env)
        harness.cleanup_scope_root(root)


def test_pause_and_resume_preserve_0_and_4_on_stdout_write_error(tmp_path: Path) -> None:
    binary = harness.seam_af_bin()
    ctx, root, started, _ = _setup_scoped_run(tmp_path, binary=binary)
    run = started.run_id
    assert run
    report = tmp_path / "worker.json"
    wstatus = tmp_path / "worker.status"
    sup = None

    def run_broken_stdout(args: list[str], extra_env: dict[str, str | None]) -> tuple[int, str]:
        r_fd, w_fd = os.pipe()
        os.close(r_fd)
        proc = subprocess.Popen(
            [str(binary), *args],
            cwd=ctx.path,
            stdout=w_fd,
            stderr=subprocess.PIPE,
            text=True,
            env=harness._build_env(
                _merged_test_env(extra_env),
                state_root=ctx.state_root,
                home=ctx.home,
            ),
            umask=0o022,
        )
        os.close(w_fd)
        _, err = proc.communicate(timeout=25.0)
        return proc.returncode, err

    def board_row() -> dict:
        board = harness.run_af_env(
            ["status", "--board", "--run", run],
            cwd=ctx.path,
            binary=binary,
            home=ctx.home,
            state_root=ctx.state_root,
            env=HUMAN_ENV,
            timeout=10.0,
        )
        assert board.returncode == 0, board.stdout + board.stderr
        [row] = json.loads(board.stdout)["runs"]
        return row

    try:
        sup = _spawn_worker(
            ctx,
            run,
            binary=binary,
            worker_args=["--ignore-term", "--report", str(report)],
            status_file=wstatus,
        )
        _wait_worker_report(report, sup)

        rc_pause4, err_pause4 = run_broken_stdout(
            ["pause", "--run", run],
            {**HUMAN_ENV, "AF_TEST_DISABLE": "cgroup_kill,sweep,guard,timer,sup_watch"},
        )
        assert rc_pause4 == 4, err_pause4
        assert board_row()["card_state"] == "PAUSED"

        rc_resume4, err_resume4 = run_broken_stdout(
            ["resume", "--run", run],
            {**HUMAN_ENV, "AF_TEST_DISABLE": "cgroup_kill,sweep,guard,timer,sup_watch"},
        )
        assert rc_resume4 == 4, err_resume4
        assert board_row()["card_state"] == "PAUSED"

        _kill_proc(sup)
        sup = None
        rec = harness.run_af_env(
            ["reconcile", "--run", run],
            cwd=ctx.path,
            binary=binary,
            home=ctx.home,
            state_root=ctx.state_root,
            env=_merged_test_env({**HUMAN_ENV, "AF_TEST_DISABLE": "sweep,guard,timer,sup_watch"}),
            timeout=20.0,
        )
        assert rec.returncode == 0, rec.stdout + rec.stderr

        rc_resume0, err_resume0 = run_broken_stdout(["resume", "--run", run], HUMAN_ENV)
        assert rc_resume0 == 0, err_resume0
        resumed_row = board_row()
        assert resumed_row["card_state"] == "IDLE"
        assert resumed_row["attempt"]["n"] == 2

        rc_pause0, err_pause0 = run_broken_stdout(["pause", "--run", run], HUMAN_ENV)
        assert rc_pause0 == 0, err_pause0
        assert board_row()["card_state"] == "PAUSED"
    finally:
        _kill_proc(sup)
        _teardown_run(ctx, run, binary)
        harness.cleanup_scope_root(root)


def test_reconcile_paused_cleans_stale_files_and_board_projects_stale_files(tmp_path: Path) -> None:
    binary = harness.seam_af_bin()
    ctx, root, started, _ = _setup_scoped_run(tmp_path, binary=binary)
    run = started.run_id
    assert run
    run_dir = ctx.common / "agent-flow" / "runs" / run
    report = tmp_path / "worker.json"
    wstatus = tmp_path / "worker.status"
    sup = None

    def board_row() -> dict:
        board = harness.run_af_env(
            ["status", "--board", "--run", run],
            cwd=ctx.path,
            binary=binary,
            home=ctx.home,
            state_root=ctx.state_root,
            env=HUMAN_ENV,
            timeout=10.0,
        )
        assert board.returncode == 0, board.stdout + board.stderr
        [row] = json.loads(board.stdout)["runs"]
        return row

    try:
        sup = _spawn_worker(
            ctx,
            run,
            binary=binary,
            worker_args=["--ignore-term", "--report", str(report)],
            status_file=wstatus,
        )
        _wait_worker_report(report, sup)

        paused = harness.run_af_env(
            ["pause", "--run", run],
            cwd=ctx.path,
            binary=binary,
            home=ctx.home,
            state_root=ctx.state_root,
            env=_merged_test_env({**HUMAN_ENV, "AF_TEST_DISABLE": "guard,sup_watch,timer,sweep"}),
            timeout=25.0,
        )
        assert paused.returncode == 0, paused.stdout + paused.stderr
        _kill_proc(sup)
        sup = None

        rec_dead = harness.run_af_env(
            ["reconcile", "--run", run],
            cwd=ctx.path,
            binary=binary,
            home=ctx.home,
            state_root=ctx.state_root,
            env=_merged_test_env(
                {
                    "AF_TEST_FAULT": "reconcile.pause_cleanup:kill",
                    "AF_TEST_DISABLE": "guard,sup_watch,timer,sweep",
                }
            ),
            timeout=20.0,
        )
        assert rec_dead.returncode != 0
        owner_sidecar = run_dir / "ledger.lock.owner"
        assert owner_sidecar.is_file(), list(run_dir.iterdir())

        before = board_row()
        assert before["card_state"] == "PAUSED"
        assert "stale_files" in before["cleanup"]["pending"], before

        rec = harness.run_af_env(
            ["reconcile", "--run", run],
            cwd=ctx.path,
            binary=binary,
            home=ctx.home,
            state_root=ctx.state_root,
            env=HUMAN_ENV,
            timeout=25.0,
        )
        assert rec.returncode == 0, rec.stdout + rec.stderr
        body = json.loads(rec.stdout)
        assert body["converged"] is True, body
        assert body["pending"] == [], body
        assert "stale_files" in body["done"], body
        assert not owner_sidecar.exists()

        after = board_row()
        assert after["cleanup"]["pending"] == [], after
    finally:
        _kill_proc(sup)
        _teardown_run(ctx, run, binary)
        harness.cleanup_scope_root(root)
