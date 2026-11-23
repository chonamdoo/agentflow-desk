from __future__ import annotations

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


def _wait_stopped(pid: int, timeout_s: float = 15.0) -> None:
    def _pred() -> tuple[bool, str]:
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
    sroot = harness.scope_root(home=ctx.home, state_root=ctx.state_root, binary=binary)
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

        res = harness.run_af_env(
            ["pause", "--run", run_id],
            cwd=ctx.path,
            binary=af_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env=_merged_test_env(HUMAN_ENV),
            timeout=20.0,
        )
        assert res.returncode == 0, f"rc={res.returncode} out={res.stdout} err={res.stderr}"
        sup.wait(timeout=10.0)

        scope_dir = sroot / f"run-{run_id}"
        ok1a, why1a = harness.p1a_members_dead(pids, scope_dir)
        assert ok1a, why1a
        leaves = [p for p in scope_dir.iterdir() if p.is_dir() and (p.name.startswith("worker-") or p.name.startswith("task-"))]
        assert not leaves, f"all worker/task leaves must be removed: {leaves}"

        claim_file = ctx.common / "agent-flow" / "claims" / run_id
        assert claim_file.is_file(), f"claim file must remain for paused run: {claim_file}"

        git_dir = started.ws_path / ".git"
        if not git_dir.is_dir():
            git_dir = ctx.common
        assert not (git_dir / "index.lock").exists(), "index.lock must be removed"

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
            timeout=10.0,
            interval=0.02,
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
                    "AF_TEST_FAULT_LOG": str(pause_log),
                }
            ),
            timeout=25.0,
        )
        assert res.returncode == 0, f"rc={res.returncode} out={res.stdout} err={res.stderr}"
        sup.wait(timeout=10.0)

        ok7, why7 = harness.p7_no_fork_after_recorded(
            fork_log, pause_log, record_fault="pause.recorded"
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
    sup = None
    cont_proc = None
    try:
        sup = _spawn_worker(
            ctx,
            run_id,
            binary=af_bin,
            worker_args=["--ignore-term", "--setsid-children", "1", "--report", str(report)],
            status_file=wstatus,
            extra_env={"AF_TEST_DISABLE": "lock_evidence,guard,timer,sup_watch"},
        )
        data = _wait_worker_report(report, sup)
        pids = list(data["all_pids"])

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
        records = harness.ledger_records(ctx.common, run_id)
        assert not any(r["type"] == "run.paused" for r in records), "no run.paused record on exit 3"
    finally:
        _kill_proc(cont_proc)
        _kill_proc(sup)
        _teardown_run(ctx, run_id, binary=af_bin)
        harness.cleanup_scope_root(sroot)


def test_pause_from_inside_leaf(tmp_path: Path) -> None:
    af_bin = harness.seam_af_bin()
    ctx, sroot, started, _ = _setup_scoped_run(tmp_path, binary=af_bin)
    run_id = started.run_id
    assert run_id and started.ws_path
    report = tmp_path / "inleaf_report.json"
    worker_status = tmp_path / "worker.status"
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
                f"{af_bin} pause --run {run_id}",
                "--report",
                str(report),
            ],
            status_file=worker_status,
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
            if sup.poll() is not None:
                return False, f"supervisor exited rc={sup.returncode}"
            return False, "waiting call_exit_code"

        harness.wait_until(_call_finished, timeout=15.0, interval=0.02)
        final_data = json.loads(report.read_text(encoding="utf-8"))
        assert final_data["call_exit_code"] == 4, final_data

        deadline = time.monotonic() + 30.0

        def _converged_to_paused() -> tuple[bool, str]:
            recs = harness.ledger_records(ctx.common, run_id)
            if recs and recs[-1]["type"] == "run.paused":
                payload = recs[-1].get("payload", {})
                if payload.get("cause") == "request":
                    return True, "ok"
            return False, "waiting run.paused with cause=request"

        harness.wait_until(_converged_to_paused, timeout=max(1.0, deadline - time.monotonic()), interval=0.1)

        req_file = ctx.common / "agent-flow" / "runs" / run_id / "pause.request"
        harness.wait_until(lambda: (not req_file.exists(), "waiting pause.request deletion"), timeout=10.0, interval=0.05)

        sup.wait(timeout=10.0)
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

        harness.wait_until(_call_finished, timeout=15.0, interval=0.02)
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

        rec_res = harness.run_af_env(
            ["reconcile", "--run", run_id],
            cwd=ctx.path,
            binary=af_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            timeout=10.0,
        )
        assert not req_file.exists(), f"reconcile must drop stale pause.request: out={rec_res.stdout}"

        report2 = tmp_path / "worker2.json"
        wstatus2 = tmp_path / "worker2.status"
        sup2 = _spawn_worker(
            ctx,
            run_id,
            binary=af_bin,
            worker_args=["--ignore-term", "--report", str(report2)],
            status_file=wstatus2,
            attempt=1,
        )
        _wait_worker_report(report2, sup2, timeout_s=15.0)

        records = harness.ledger_records(ctx.common, run_id)
        assert not any(r["type"] == "run.paused" for r in records), "run must not be paused"
    finally:
        _kill_proc(sup2)
        _kill_proc(sup)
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
    sup = None
    rec_proc = None
    sup_new = None
    try:
        sup = _spawn_worker(
            ctx,
            run_id,
            binary=af_bin,
            worker_args=["--ignore-term", "--report", str(report)],
            status_file=wstatus,
            extra_env={"AF_TEST_DISABLE": "sweep,guard,timer,sup_watch"},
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
                    "AF_TEST_DISABLE": "sweep,guard,timer,sup_watch",
                }
            ),
            timeout=10.0,
        )
        assert r_res.returncode == 4, f"resume with members in scope must exit 4, got {r_res.returncode}"

        rec_clean = harness.run_af_env(
            ["reconcile", "--run", run_id],
            cwd=ctx.path,
            binary=af_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env=_merged_test_env(
                {
                    "AF_TEST_DISABLE": "sweep,guard,timer,sup_watch",
                }
            ),
            timeout=15.0,
        )
        assert rec_clean.returncode == 0, f"clean reconcile rc={rec_clean.returncode}"
        sup.wait(timeout=10.0)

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

        assert all(_pid_alive(p) for p in new_pids), "new worker must remain alive after stale reconcile"
    finally:
        _kill_proc(sup_new)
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
            worker_args=["--ignore-term", "--report", str(report)],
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
            timeout=10.0,
            interval=0.02,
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
                }
            ),
            timeout=15.0,
        )
        assert res1.returncode != 0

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
    sup2 = None
    try:
        sup2 = _spawn_worker(
            ctx2,
            run_id2,
            binary=af_bin,
            worker_args=["--ignore-term", "--report", str(report2)],
            status_file=status2,
        )
        data2 = _wait_worker_report(report2, sup2)
        pids2 = list(data2["all_pids"])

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
                }
            ),
            timeout=15.0,
        )
        assert res2.returncode != 0

        harness.wait_until(lambda: (all(_pid_alive(p) for p in pids2), "wait thawed worker"), timeout=15.0, interval=0.1)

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
    sup3 = None
    try:
        sup3 = _spawn_worker(
            ctx3,
            run_id3,
            binary=af_bin,
            worker_args=["--ignore-term", "--report", str(report3)],
            status_file=status3,
        )
        data3 = _wait_worker_report(report3, sup3)
        pids3 = list(data3["all_pids"])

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
                }
            ),
            timeout=15.0,
        )
        assert res3.returncode != 0

        sup3.wait(timeout=15.0)
        scope_dir3 = sroot3 / f"run-{run_id3}"
        harness.wait_until(
            lambda: harness.p1a_members_dead(pids3, scope_dir3),
            timeout=20.0,
            interval=0.1,
        )
        leaves3 = [p for p in scope_dir3.iterdir() if p.is_dir() and (p.name.startswith("worker-") or p.name.startswith("task-"))]
        assert not leaves3, f"all worker/task leaves must be removed: {leaves3}"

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
        leaves = [p for p in scope_dir.iterdir() if p.is_dir() and (p.name.startswith("worker-") or p.name.startswith("task-"))]
        assert not leaves, f"all worker/task leaves must be removed: {leaves}"

        claim_file = ctx.common / "agent-flow" / "claims" / run_id
        assert not claim_file.exists(), "claim file must be released after abort"

        recs = harness.ledger_records(ctx.common, run_id)
        assert recs and recs[-1]["type"] == "run.aborted", f"last record must be run.aborted, got {recs[-1]}"
    finally:
        _kill_proc(sup)
        _teardown_run(ctx, run_id, binary=af_bin)
        harness.cleanup_scope_root(sroot)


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
        assert cont_res.returncode == 2, f"continue must exit 2 (run_not_live), got {cont_res.returncode} {cont_res.stdout} {cont_res.stderr}"
        assert "run_not_live" in cont_res.stderr or "run_not_live" in cont_res.stdout or "paused" in cont_res.stderr or "paused" in cont_res.stdout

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
        assert old_res.returncode == 2, f"old bin must reject paused ledger with rc=2, got rc={old_res.returncode}"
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
            timeout=15.0,
        )
        assert new_status.returncode == 0, f"new af must read old ledger cleanly: {new_status.stdout}{new_status.stderr}"
    finally:
        _teardown_run(ctx_old, run_id_old, binary=af_bin)


def test_pause_and_resume_scope_and_principal_refusals(tmp_path: Path) -> None:
    af_bin = harness.seam_af_bin()
    ctx, sroot, started_a, _ = _setup_scoped_run(tmp_path, subdir="scope_refuse", binary=af_bin)
    run_a = started_a.run_id
    assert run_a
    started_b = harness.start_run(
        ctx,
        request_id=_uuid(),
        origin="card:scope-refuse-b",
        binary=af_bin,
        composition=harness.DEFAULT_COMPOSITION,
        env=_merged_test_env(HUMAN_ENV),
    )
    run_b = started_b.run_id
    assert run_b and run_b != run_a
    probe = tmp_path / "inleaf_probe.py"
    result_file = tmp_path / "inleaf_probe.json"
    probe.write_text(
        "import json, os, subprocess, sys\n"
        "af, run_a, run_b, out_path = sys.argv[1:5]\n"
        "env = dict(os.environ)\n"
        "env['AF_HUMAN_SURFACE'] = '1'\n"
        "cross = subprocess.run([af, 'pause', '--run', run_b], env=env, capture_output=True, text=True)\n"
        "res = subprocess.run([af, 'resume', '--run', run_a], env=env, capture_output=True, text=True)\n"
        "open(out_path, 'w').write(json.dumps({\n"
        "    'cross_rc': cross.returncode, 'cross_err': cross.stderr,\n"
        "    'resume_rc': res.returncode, 'resume_err': res.stderr,\n"
        "}))\n",
        encoding="utf-8",
    )
    wstatus = tmp_path / "probe.status"
    try:
        proc = harness.popen_af_env(
            [
                "scope",
                "exec",
                "--run",
                run_a,
                "--role",
                "worker",
                "--attempt",
                "1",
                "--status-file",
                str(wstatus),
                "--",
                sys.executable,
                str(probe),
                str(af_bin),
                run_a,
                run_b,
                str(result_file),
            ],
            cwd=ctx.path,
            binary=af_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env=_merged_test_env(HUMAN_ENV),
        )
        proc.communicate(timeout=20.0)
        assert proc.returncode == 0
        out = json.loads(result_file.read_text(encoding="utf-8"))
        assert out["cross_rc"] == 2 and "forbidden_in_leaf" in out["cross_err"], out
        assert out["resume_rc"] == 2 and "forbidden_in_leaf" in out["resume_err"], out
        assert not (ctx.common / "agent-flow" / "runs" / run_b / "pause.request").exists()

        ci_env = _merged_test_env({"CI": "1", "AF_HUMAN_SURFACE": None})
        ci_pause = harness.run_af_env(
            ["pause", "--run", run_a],
            cwd=ctx.path,
            binary=af_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env=ci_env,
            timeout=15.0,
        )
        assert ci_pause.returncode == 2 and "needs_human" in ci_pause.stderr, ci_pause.stderr

        ok_pause = harness.run_af_env(
            ["pause", "--run", run_a],
            cwd=ctx.path,
            binary=af_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env=_merged_test_env(HUMAN_ENV),
            timeout=15.0,
        )
        assert ok_pause.returncode == 0, ok_pause.stderr

        ci_resume = harness.run_af_env(
            ["resume", "--run", run_a],
            cwd=ctx.path,
            binary=af_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env=ci_env,
            timeout=15.0,
        )
        assert ci_resume.returncode == 2 and "needs_human" in ci_resume.stderr, ci_resume.stderr
        assert harness.ledger_records(ctx.common, run_a)[-1]["type"] == "run.paused"
    finally:
        _teardown_run(ctx, run_a, binary=af_bin)
        _teardown_run(ctx, run_b, binary=af_bin)
        harness.cleanup_scope_root(sroot)
