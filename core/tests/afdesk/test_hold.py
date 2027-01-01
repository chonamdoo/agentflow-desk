from __future__ import annotations

import errno
import fcntl
import hashlib
import json
import os
import shutil
import signal
import subprocess
import sys
import time
import uuid
from pathlib import Path

import pytest

sys.path.insert(0, str(Path(__file__).resolve().parent))
import harness
import review_helpers as rh
import start_helpers as sh
import verify_helpers as vh
from fsync_fault import watch_fsync
from test_budget_admission import real_run, reviewer_costs
from test_start_request import _write_hook_git_wrapper

FAKE_WORKER = Path(__file__).resolve().parent / "fake_worker.py"
HUMAN_ENV = {"AF_HUMAN_SURFACE": "1"}


def _uuid() -> str:
    return str(uuid.uuid4())


def _is_uuid(s: str) -> bool:
    try:
        uuid.UUID(s)
        return True
    except Exception:
        return False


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
        if sys.platform == "linux":
            st = harness._proc_state(pid)
        else:
            status = os.waitid(os.P_PID, pid, os.WSTOPPED | os.WNOHANG | os.WNOWAIT)
            st = "T" if status is not None else None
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


def _cleanup_sroot(sroot: Path) -> None:
    if sroot.is_dir():
        for sub in list(sroot.iterdir()):
            if sub.is_dir():
                try:
                    for leaf in list(sub.iterdir()):
                        try:
                            leaf.rmdir()
                        except OSError:
                            pass
                    sub.rmdir()
                except OSError:
                    pass
    harness.cleanup_scope_root(sroot)


def test_hold_blocks_start(tmp_path: Path) -> None:
    af_bin = harness.seam_af_bin()
    base = tmp_path / "case"
    base.mkdir(parents=True, exist_ok=True)
    ctx = harness.new_repo(
        base / "repo",
        binary=af_bin,
        state_root=base / "state",
        home=base / "home",
    )
    sroot = harness.scope_root(home=ctx.home, state_root=ctx.state_root, binary=af_bin)
    spec_path = base / "spec.md"
    spec_path.write_text(harness.DEFAULT_SPEC, encoding="utf-8")
    try:
        h_res = harness.run_af_env(
            ["hold", "--pause"],
            cwd=ctx.path,
            binary=af_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env=_merged_test_env(HUMAN_ENV),
            timeout=15.0,
        )
        assert h_res.returncode == 0, f"hold rc={h_res.returncode} {h_res.stderr}"

        st_res = harness.run_af_env(
            [
                "start",
                "--composition",
                harness.DEFAULT_COMPOSITION,
                "--spec",
                str(spec_path),
                "--request-id",
                _uuid(),
            ],
            cwd=ctx.path,
            binary=af_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env=_merged_test_env(HUMAN_ENV),
            timeout=15.0,
        )
        assert st_res.returncode == 2, f"start rc={st_res.returncode} {st_res.stdout} {st_res.stderr}"
        assert "on_hold" in st_res.stderr or "on_hold" in st_res.stdout
    finally:
        _cleanup_sroot(sroot)


def test_hold_serializes_with_final_check(tmp_path: Path) -> None:
    af_bin = harness.seam_af_bin()
    base = tmp_path / "case"
    base.mkdir(parents=True, exist_ok=True)
    ctx = harness.new_repo(
        base / "repo",
        binary=af_bin,
        state_root=base / "state",
        home=base / "home",
    )
    sroot = harness.scope_root(home=ctx.home, state_root=ctx.state_root, binary=af_bin)
    spec_path = base / "spec.md"
    spec_path.write_text(harness.DEFAULT_SPEC, encoding="utf-8")
    fault_log = base / "start_fault.log"
    start_proc = None
    hold_proc = None
    req_id = _uuid()
    try:
        start_proc = harness.popen_af_env(
            [
                "start",
                "--composition",
                harness.DEFAULT_COMPOSITION,
                "--spec",
                str(spec_path),
                "--request-id",
                req_id,
                "--origin",
                "card:ser-1",
            ],
            cwd=ctx.path,
            binary=af_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env=_merged_test_env(
                {
                    **HUMAN_ENV,
                    "AF_TEST_FAULT": "start.final_checked:hang",
                    "AF_TEST_FAULT_LOG": str(fault_log),
                    "AF_TEST_DISABLE": "sweep,guard,timer,sup_watch",
                }
            ),
        )
        hit = harness.wait_fault(fault_log, "start.final_checked", timeout=10.0)
        _wait_stopped(hit.pid)

        hold_proc = harness.popen_af_env(
            ["hold", "--pause"],
            cwd=ctx.path,
            binary=af_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env=_merged_test_env(
                {
                    **HUMAN_ENV,
                    "AF_TEST_LOCK_DEADLINE_S": "5",
                    "AF_TEST_DISABLE": "sweep,guard,timer,sup_watch",
                }
            ),
        )
        owner_file = ctx.common / "agent-flow" / "control.lock.owner"
        assert owner_file.exists()
        owner_data = json.loads(owner_file.read_text(encoding="utf-8"))
        assert owner_data["pid"] == hit.pid
        lock_file = ctx.common / "agent-flow" / "control.lock"
        assert lock_file.exists()
        lock_stat = lock_file.stat()
        lock_key = f"{os.major(lock_stat.st_dev):02x}:{os.minor(lock_stat.st_dev):02x}:{lock_stat.st_ino}"
        harness.wait_until(
            lambda: (
                any(
                    line.split()[1:7] == ["->", "FLOCK", "ADVISORY", "WRITE", str(hold_proc.pid), lock_key]
                    for line in Path("/proc/locks").read_text(encoding="utf-8").splitlines()
                ),
                "hold must enter the kernel wait queue for control.lock",
            ),
            timeout_s=4.0,
            interval_s=0.02,
        )

        st = _proc_start_time(hit.pid)
        _safe_kill_pid(hit.pid, st, signal.SIGCONT)
        start_out, start_err = start_proc.communicate(timeout=10.0)
        assert start_proc.returncode == 0, f"start rc={start_proc.returncode} {start_out} {start_err}"

        hold_out, hold_err = hold_proc.communicate(timeout=10.0)
        assert hold_proc.returncode == 0, f"hold rc={hold_proc.returncode} {hold_out} {hold_err}"

        board_res = harness.run_af_env(
            ["status", "--board"],
            cwd=ctx.path,
            binary=af_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env=_merged_test_env(HUMAN_ENV),
            timeout=10.0,
        )
        assert board_res.returncode == 0
        board = json.loads(board_res.stdout)
        runs = board.get("runs", [])
        assert len(runs) == 1
        assert runs[0].get("desired") == "held"
        cards = board.get("cards", [])
        assert len(cards) == 1
        assert cards[0].get("card_state") == "PAUSED"

        sp_res = harness.run_af_env(
            [
                "scope",
                "exec",
                "--run",
                cards[0]["run"],
                "--role",
                "worker",
                "--attempt",
                "1",
                "--",
                "true",
            ],
            cwd=ctx.path,
            binary=af_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env=_merged_test_env(HUMAN_ENV),
            timeout=10.0,
        )
        assert sp_res.returncode == 2, f"worker admit under hold must be 2, got {sp_res.returncode}"
        assert "on_hold" in sp_res.stderr or "on_hold" in sp_res.stdout

        st_after = harness.run_af_env(
            [
                "start",
                "--composition",
                harness.DEFAULT_COMPOSITION,
                "--spec",
                str(spec_path),
                "--request-id",
                _uuid(),
            ],
            cwd=ctx.path,
            binary=af_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env=_merged_test_env(HUMAN_ENV),
            timeout=10.0,
        )
        assert st_after.returncode == 2
        assert "on_hold" in st_after.stderr or "on_hold" in st_after.stdout
    finally:
        _kill_proc(start_proc)
        _kill_proc(hold_proc)
        _cleanup_sroot(sroot)


def test_hold_blocks_spawn(tmp_path: Path) -> None:
    af_bin = harness.seam_af_bin()
    ctx, sroot, started, _ = _setup_scoped_run(tmp_path, binary=af_bin)
    run_id = started.run_id
    assert run_id
    try:
        h_res = harness.run_af_env(
            ["hold", "--pause"],
            cwd=ctx.path,
            binary=af_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env=_merged_test_env(HUMAN_ENV),
            timeout=15.0,
        )
        assert h_res.returncode == 0

        sp_res = harness.run_af_env(
            ["scope", "exec", "--run", run_id, "--role", "worker", "--attempt", "1", "--", "true"],
            cwd=ctx.path,
            binary=af_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env=_merged_test_env(HUMAN_ENV),
            timeout=10.0,
        )
        assert sp_res.returncode == 2, f"scope exec rc={sp_res.returncode} {sp_res.stdout} {sp_res.stderr}"
        assert "on_hold" in sp_res.stderr or "on_hold" in sp_res.stdout
    finally:
        _teardown_run(ctx, run_id, binary=af_bin)
        _cleanup_sroot(sroot)


def test_hold_pause_ends_workers_and_clear_restores(tmp_path: Path) -> None:
    af_bin = harness.seam_af_bin()
    ctx, sroot, started1, env = _setup_scoped_run(tmp_path, binary=af_bin, subdir="case1")
    r1 = started1.run_id
    assert r1
    started2 = harness.start_run(
        ctx,
        binary=af_bin,
        composition=harness.DEFAULT_COMPOSITION,
        env=env,
        request_id=_uuid(),
    )
    r2 = started2.run_id
    assert r2

    rep1 = tmp_path / "w1.json"
    rep2 = tmp_path / "w2.json"
    st1 = tmp_path / "w1.status"
    st2 = tmp_path / "w2.status"
    sup1 = None
    sup2 = None
    sup3 = None
    try:
        sup1 = _spawn_worker(
            ctx,
            r1,
            binary=af_bin,
            worker_args=["--ignore-term", "--report", str(rep1)],
            status_file=st1,
            attempt=1,
        )
        sup2 = _spawn_worker(
            ctx,
            r2,
            binary=af_bin,
            worker_args=["--ignore-term", "--report", str(rep2)],
            status_file=st2,
            attempt=1,
        )
        _wait_worker_report(rep1, sup1)
        _wait_worker_report(rep2, sup2)

        h_res = harness.run_af_env(
            ["hold", "--pause"],
            cwd=ctx.path,
            binary=af_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env=_merged_test_env(HUMAN_ENV),
            timeout=20.0,
        )
        assert h_res.returncode == 0, f"hold rc={h_res.returncode} {h_res.stderr}"

        sup1.wait(timeout=10.0)
        sup2.wait(timeout=10.0)

        for rid in (r1, r2):
            scope_dir = sroot / f"run-{rid}"
            if scope_dir.is_dir():
                leaves = [p for p in scope_dir.iterdir() if p.is_dir() and (p.name.startswith("worker-") or p.name.startswith("task-"))]
                assert not leaves, f"leaves for {rid} must be cleaned: {leaves}"

            recs = harness.ledger_records(ctx.common, rid)
            assert not any(r["type"] == "run.paused" for r in recs), f"ledger {rid} must not contain run.paused"

        b_hold = harness.run_af_env(
            ["status", "--board"],
            cwd=ctx.path,
            binary=af_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env=_merged_test_env(HUMAN_ENV),
            timeout=10.0,
        )
        assert b_hold.returncode == 0
        for r in json.loads(b_hold.stdout).get("runs", []):
            assert r.get("desired") == "held"

        cl_res = harness.run_af_env(
            ["hold", "--clear"],
            cwd=ctx.path,
            binary=af_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env=_merged_test_env(HUMAN_ENV),
            timeout=15.0,
        )
        assert cl_res.returncode == 0, f"clear rc={cl_res.returncode} {cl_res.stderr}"

        b_restored = harness.run_af_env(
            ["status", "--board"],
            cwd=ctx.path,
            binary=af_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env=_merged_test_env(HUMAN_ENV),
            timeout=10.0,
        )
        assert b_restored.returncode == 0
        for r in json.loads(b_restored.stdout).get("runs", []):
            assert r.get("desired") == "live"

        rep3 = tmp_path / "w3.json"
        st3 = tmp_path / "w3.status"
        sup3 = _spawn_worker(
            ctx,
            r1,
            binary=af_bin,
            worker_args=["--ignore-term", "--report", str(rep3)],
            status_file=st3,
            attempt=1,
        )
        _wait_worker_report(rep3, sup3)
    finally:
        _kill_proc(sup1)
        _kill_proc(sup2)
        _kill_proc(sup3)
        _teardown_run(ctx, r1, binary=af_bin)
        _teardown_run(ctx, r2, binary=af_bin)
        _cleanup_sroot(sroot)


def test_hold_cancel_aborts_all(tmp_path: Path) -> None:
    af_bin = harness.seam_af_bin()
    base = tmp_path / "case"
    base.mkdir(parents=True, exist_ok=True)
    ctx = harness.new_repo(
        base / "repo",
        binary=af_bin,
        state_root=base / "state",
        home=base / "home",
    )
    sroot = harness.scope_root(home=ctx.home, state_root=ctx.state_root, binary=af_bin)
    try:
        st1 = harness.start_run(
            ctx,
            request_id=_uuid(),
            origin="card:can-1",
            binary=af_bin,
            composition=harness.DEFAULT_COMPOSITION,
            env=_merged_test_env(HUMAN_ENV),
        )
        st2 = harness.start_run(
            ctx,
            request_id=_uuid(),
            origin="card:can-2",
            binary=af_bin,
            composition=harness.DEFAULT_COMPOSITION,
            env=_merged_test_env(HUMAN_ENV),
        )
        r1 = st1.run_id
        r2 = st2.run_id
        assert r1 and r2

        h_res = harness.run_af_env(
            ["hold", "--cancel"],
            cwd=ctx.path,
            binary=af_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env=_merged_test_env(HUMAN_ENV),
            timeout=20.0,
        )
        assert h_res.returncode == 0, f"hold cancel rc={h_res.returncode} {h_res.stderr}"

        recs1 = harness.ledger_records(ctx.common, r1)
        recs2 = harness.ledger_records(ctx.common, r2)
        assert recs1[-1]["type"] == "run.aborted", f"r1 last record: {recs1[-1]}"
        assert recs1[-1].get("payload", {}).get("cause") == "hold"
        assert recs2[-1]["type"] == "run.aborted", f"r2 last record: {recs2[-1]}"
        assert recs2[-1].get("payload", {}).get("cause") == "hold"
    finally:
        _cleanup_sroot(sroot)


def test_hold_cancel_survives_crash_and_clear(tmp_path: Path) -> None:
    af_bin = harness.seam_af_bin()
    base = tmp_path / "case"
    base.mkdir(parents=True, exist_ok=True)
    ctx = harness.new_repo(
        base / "repo",
        binary=af_bin,
        state_root=base / "state",
        home=base / "home",
    )
    sroot = harness.scope_root(home=ctx.home, state_root=ctx.state_root, binary=af_bin)
    try:
        st1 = harness.start_run(
            ctx,
            request_id=_uuid(),
            origin="card:surv-1",
            binary=af_bin,
            composition=harness.DEFAULT_COMPOSITION,
            env=_merged_test_env(HUMAN_ENV),
        )
        st2 = harness.start_run(
            ctx,
            request_id=_uuid(),
            origin="card:surv-2",
            binary=af_bin,
            composition=harness.DEFAULT_COMPOSITION,
            env=_merged_test_env(HUMAN_ENV),
        )
        r1 = st1.run_id
        r2 = st2.run_id
        assert r1 and r2

        hold_crash = harness.run_af_env(
            ["hold", "--cancel"],
            cwd=ctx.path,
            binary=af_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env=_merged_test_env(
                {
                    **HUMAN_ENV,
                    "AF_TEST_DISABLE": "sweep,guard,timer",
                    "AF_TEST_FAULT": "hold.recorded:kill",
                }
            ),
            timeout=10.0,
        )
        assert hold_crash.returncode in (137, -9), f"hold must be killed by seam, got rc={hold_crash.returncode}"

        cl_early = harness.run_af_env(
            ["hold", "--clear"],
            cwd=ctx.path,
            binary=af_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env=_merged_test_env({**HUMAN_ENV, "AF_TEST_DISABLE": "sweep"}),
            timeout=10.0,
        )
        assert cl_early.returncode == 2, f"clear before fulfillment must be 2, got {cl_early.returncode}"
        assert "hold_unfulfilled" in cl_early.stderr or "hold_unfulfilled" in cl_early.stdout

        cl_dis = harness.run_af_env(
            ["hold", "--clear"],
            cwd=ctx.path,
            binary=af_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env=_merged_test_env({**HUMAN_ENV, "AF_TEST_DISABLE": "hold_obligation"}),
            timeout=10.0,
        )
        assert cl_dis.returncode == 0, f"disabled hold_obligation must allow clear, got {cl_dis.returncode}"

        recs1_live = harness.ledger_records(ctx.common, r1)
        recs2_live = harness.ledger_records(ctx.common, r2)
        assert not any(r["type"] == "run.aborted" for r in recs1_live)
        assert not any(r["type"] == "run.aborted" for r in recs2_live)

        b_live = harness.run_af_env(
            ["status", "--board"],
            cwd=ctx.path,
            binary=af_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env=_merged_test_env(HUMAN_ENV),
            timeout=10.0,
        )
        assert b_live.returncode == 0
        for r in json.loads(b_live.stdout).get("runs", []):
            assert r.get("desired") == "live"

        h_restore = harness.run_af_env(
            ["hold", "--cancel"],
            cwd=ctx.path,
            binary=af_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env=_merged_test_env(
                {
                    **HUMAN_ENV,
                    "AF_TEST_DISABLE": "sweep,guard,timer",
                    "AF_TEST_FAULT": "hold.recorded:kill",
                }
            ),
            timeout=10.0,
        )
        assert h_restore.returncode in (137, -9)

        cont_res = harness.run_af_env(
            ["continue", "--run", r1],
            cwd=ctx.path,
            binary=af_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env=_merged_test_env(
                {
                    **HUMAN_ENV,
                    "AF_TEST_DISABLE": "guard,timer",
                }
            ),
            timeout=15.0,
        )
        assert cont_res.returncode == 2

        recs1 = harness.ledger_records(ctx.common, r1)
        recs2 = harness.ledger_records(ctx.common, r2)
        assert recs1[-1]["type"] == "run.aborted"
        assert recs2[-1]["type"] == "run.aborted"
        assert recs1[-1].get("payload", {}).get("cause") == "hold"
        assert recs2[-1].get("payload", {}).get("cause") == "hold"

        cl_after = harness.run_af_env(
            ["hold", "--clear"],
            cwd=ctx.path,
            binary=af_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env=_merged_test_env(HUMAN_ENV),
            timeout=10.0,
        )
        assert cl_after.returncode == 0, f"clear after fulfillment must be 0, got {cl_after.returncode} {cl_after.stderr}"
    finally:
        _cleanup_sroot(sroot)


def test_hold_upgrade_pause_to_cancel(tmp_path: Path) -> None:
    af_bin = harness.seam_af_bin()
    base = tmp_path / "case"
    base.mkdir(parents=True, exist_ok=True)
    ctx = harness.new_repo(
        base / "repo",
        binary=af_bin,
        state_root=base / "state",
        home=base / "home",
    )
    sroot = harness.scope_root(home=ctx.home, state_root=ctx.state_root, binary=af_bin)
    try:
        p_res = harness.run_af_env(
            ["hold", "--pause"],
            cwd=ctx.path,
            binary=af_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env=_merged_test_env(HUMAN_ENV),
            timeout=10.0,
        )
        assert p_res.returncode == 0
        p_out = json.loads(p_res.stdout)
        assert p_out.get("gen") == 1
        assert p_out.get("hold") == "pause"

        c_res = harness.run_af_env(
            ["hold", "--cancel"],
            cwd=ctx.path,
            binary=af_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env=_merged_test_env(HUMAN_ENV),
            timeout=10.0,
        )
        assert c_res.returncode == 0
        c_out = json.loads(c_res.stdout)
        assert c_out.get("gen") == 2
        assert c_out.get("hold") == "cancel"

        down_res = harness.run_af_env(
            ["hold", "--pause"],
            cwd=ctx.path,
            binary=af_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env=_merged_test_env(HUMAN_ENV),
            timeout=10.0,
        )
        assert down_res.returncode == 2, f"downgrade must be 2, got {down_res.returncode}"
        assert "conflict_state" in down_res.stderr or "conflict_state" in down_res.stdout
    finally:
        _cleanup_sroot(sroot)


def test_hold_requires_human(tmp_path: Path) -> None:
    af_bin = harness.seam_af_bin()
    ctx, sroot, started, _ = _setup_scoped_run(tmp_path, binary=af_bin)
    run_id = started.run_id
    assert run_id
    try:
        res = harness.run_af_env(
            ["scope", "exec", "--run", run_id, "--role", "worker", "--attempt", "1", "--", str(af_bin), "hold", "--pause"],
            cwd=ctx.path,
            binary=af_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env=_merged_test_env(HUMAN_ENV),
            timeout=10.0,
        )
        assert res.returncode == 2, f"hold inside leaf must be 2, got {res.returncode} {res.stdout} {res.stderr}"
        assert "forbidden_in_leaf" in res.stderr or "forbidden_in_leaf" in res.stdout
    finally:
        _teardown_run(ctx, run_id, binary=af_bin)
        _cleanup_sroot(sroot)


def test_legacy_kit_refuses_hold_and_keeps_working(tmp_path: Path) -> None:
    binary = harness.seam_af_bin()
    exact_legacy = os.environ.get("AF_K11_LEGACY_BIN")
    assert exact_legacy, "AF_K11_LEGACY_BIN must point to a test-seams build of 1383c435"
    legacy = Path(exact_legacy)
    ctx = harness.new_repo(tmp_path / "repo", binary=legacy)
    runtime = ctx.common / "agent-flow"
    installed = runtime / "kit" / "bin" / "af"
    manifest = runtime / "kit" / "kit.json"
    control = runtime / "control.jsonl"
    manifest_before = manifest.read_bytes()
    record = json.loads(manifest_before)
    legacy_digest = hashlib.sha256(legacy.read_bytes()).hexdigest()
    current_digest = hashlib.sha256(binary.read_bytes()).hexdigest()
    assert legacy_digest != current_digest
    assert record["kit"]["capabilities"] == ["afdesk/1"]
    assert "start_checks_hold" not in record["kit"]
    spec = tmp_path / "spec.md"
    spec.write_text(harness.DEFAULT_SPEC, encoding="utf-8")
    args = ["start", "--composition", harness.DEFAULT_COMPOSITION, "--spec", str(spec)]
    env = {**HUMAN_ENV, "AF_TEST_DISABLE": "sweep,guard,timer"}
    fault_log = tmp_path / "legacy.log"
    start = None
    legacy_pid = None
    runs = []

    def run(argv: list[str]) -> subprocess.CompletedProcess[str]:
        return harness.run_af_env(
            argv, cwd=ctx.path, binary=binary, home=ctx.home, state_root=ctx.state_root,
            env=_merged_test_env(env), timeout=15,
        )

    def check_board() -> dict:
        status = run(["status", "--board"])
        assert status.returncode == 0, (status.stdout, status.stderr)
        board = json.loads(status.stdout)
        assert board["self"]["sha256"] == legacy_digest
        return board

    def check_installed_legacy() -> None:
        assert manifest.read_bytes() == manifest_before
        assert hashlib.sha256(installed.read_bytes()).hexdigest() == legacy_digest

    try:
        check_installed_legacy()
        check_board()
        invalid = run([*args, "--request-id", "invalid"])
        assert invalid.returncode == 2 and json.loads(invalid.stdout)["refused"] == "invalid_request_id"
        invalid_model = run([*args, "--request-id", _uuid(), "--model", "invalid"])
        assert invalid_model.returncode == 2 and json.loads(invalid_model.stdout)["refused"] == "unknown_model"
        assert not control.exists()

        start = harness.popen_af_env(
            args, cwd=ctx.path, binary=binary, home=ctx.home, state_root=ctx.state_root,
            env=_merged_test_env({**env, "AF_TEST_FAULT": "start.worktree:hang",
                                  "AF_TEST_FAULT_LOG": str(fault_log)}),
        )
        hit = harness.wait_fault(fault_log, "start.worktree")
        legacy_pid = hit.pid
        assert os.path.samefile(f"/proc/{legacy_pid}/exe", installed)
        _wait_stopped(legacy_pid)
        for mode in ("--pause", "--cancel", "--clear"):
            refused = run(["hold", mode])
            assert refused.returncode == 78 and "kit_too_old" in refused.stderr, (
                refused.stdout, refused.stderr,
            )
            assert not control.exists()
            check_installed_legacy()
        _wait_stopped(legacy_pid)
        migration = run(["install", "--ci"])
        assert migration.returncode == 3 and "installed kit is executing" in migration.stderr, (
            migration.stdout, migration.stderr,
        )
        check_installed_legacy()
        assert not control.exists()

        os.kill(legacy_pid, signal.SIGCONT)
        out, err = start.communicate(timeout=15)
        assert start.returncode == 0, (out, err)
        runs.append(json.loads(out.splitlines()[0])["run"])

        requested = [*args, "--request-id", _uuid()]
        kicked = run(requested)
        assert kicked.returncode == 0, (kicked.stdout, kicked.stderr)
        runs.append(harness.parse_report(kicked)["run"])
        control_before = control.read_bytes()
        before = [harness.ledger_records(ctx.common, rid) for rid in runs]
        refused = run(["hold", "--cancel"])
        assert refused.returncode == 78 and "kit_too_old" in refused.stderr
        assert control.read_bytes() == control_before
        assert [harness.ledger_records(ctx.common, rid) for rid in runs] == before
        migration = run(["install", "--ci"])
        assert migration.returncode == 78 and "kit_upgrade_blocked" in migration.stderr, (
            migration.stdout, migration.stderr,
        )
        assert {row["run"] for row in check_board()["runs"]} == set(runs)
        replayed = run(requested)
        assert replayed.returncode == 0 and harness.parse_report(replayed)["run"] == runs[-1]
        continued = run(["continue", "--run", runs[-1]])
        assert continued.returncode == 0 and harness.parse_report(continued)["run"] == runs[-1], (
            continued.stdout, continued.stderr,
        )
        assert control.read_bytes() == control_before
        check_installed_legacy()

        for rid in runs:
            ended = run(["abort", "--run", rid])
            assert ended.returncode == 0, (ended.stdout, ended.stderr)
        check_installed_legacy()
        upgraded = run(["install", "--ci", "--force-managed"])
        assert upgraded.returncode == 0, (upgraded.stdout, upgraded.stderr)
        assert hashlib.sha256(installed.read_bytes()).hexdigest() == current_digest
        paused = run(["hold", "--pause"])
        assert paused.returncode == 0, (paused.stdout, paused.stderr)
        cleared = run(["hold", "--clear"])
        assert cleared.returncode == 0, (cleared.stdout, cleared.stderr)
    finally:
        if legacy_pid is not None:
            for sig in (signal.SIGCONT, signal.SIGKILL):
                try:
                    os.kill(legacy_pid, sig)
                except ProcessLookupError:
                    break
        _kill_proc(start)
        for rid in runs:
            _teardown_run(ctx, rid, binary=binary)


def test_cancel_hold_recovers_stopped_control_holder_before_owner_publication(tmp_path: Path) -> None:
    binary = harness.seam_af_bin()
    ctx = harness.new_repo(tmp_path / "repo", binary=binary)
    spec = tmp_path / "spec.md"
    spec.write_text(harness.DEFAULT_SPEC, encoding="utf-8")
    runtime = ctx.common / "agent-flow"
    owner = runtime / "control.lock.owner"
    control = runtime / "control.jsonl"
    env = _merged_test_env({**HUMAN_ENV, "AF_TEST_DISABLE": "sweep,guard,timer",
                            "AF_TEST_LOCK_DEADLINE_S": "1,60"})

    def cancel() -> subprocess.CompletedProcess[str]:
        return harness.run_af_env(
            ["hold", "--cancel"], cwd=ctx.path, binary=binary, home=ctx.home,
            state_root=ctx.state_root, env=env, timeout=12,
        )

    start = [str(binary), "start", "--composition", harness.DEFAULT_COMPOSITION, "--spec", str(spec),
             "--request-id", _uuid()]
    process_env = harness._build_env(env, state_root=ctx.state_root, home=ctx.home)
    with watch_fsync(start, cwd=ctx.path, env=process_env) as (holder, syncs):
        deadline = time.monotonic() + 5
        while (remaining := deadline - time.monotonic()) > 0:
            request = syncs.receive(remaining)
            if request is not None:
                if (request.path.parent == runtime.resolve()
                        and request.path.name.startswith(".control.lock.owner.tmp-")):
                    break
                syncs.reply(request.id)
        else:
            pytest.fail("starter never reached control lock owner publication")

        assert not owner.exists() and not control.exists()
        assert request.tid == holder.pid
        busy = cancel()
        assert busy.returncode == 3 and "busy" in busy.stderr, (busy.stdout, busy.stderr)
        assert holder.poll() is None and not owner.exists() and not control.exists()

        holder.send_signal(signal.SIGSTOP)
        _wait_stopped(holder.pid)
        recovered = cancel()
        assert recovered.returncode == 0, (recovered.stdout, recovered.stderr)
        assert holder.wait(timeout=2) == -signal.SIGKILL
        events = [json.loads(line) for line in control.read_text().splitlines()]
        assert [event["type"] for event in events] == ["control.created", "hold.set"]
        assert events[1]["payload"]["mode"] == "cancel"


def test_compatible_hold_blocks_verify_with_unidentified_stopped_install_owner(tmp_path: Path) -> None:
    binary = harness.seam_af_bin()
    gate = vh.gate_script("junit([('test_ok', 'passed')])")
    reviewers = rh.write_fixture(tmp_path)
    rp, body = vh.setup(binary, tmp_path, [vh.gate("test", ["python3", "gate.py"])],
                        files={"gate.py": gate}, install_args=rh.install_args(reviewers),
                        judge_inputs=["gate.py"])
    rid = body["run"]
    installed = rp.common / "agent-flow" / "kit" / "bin" / "af"
    manifest = installed.parents[1] / "kit.json"
    pinned = manifest.read_bytes()
    installed_digest = hashlib.sha256(installed.read_bytes()).hexdigest()
    machine = harness.default_af_bin()
    assert hashlib.sha256(machine.read_bytes()).hexdigest() != installed_digest
    vh.work(rp, body, {"work.txt": "work\n"})
    env = {**HUMAN_ENV, "AF_TEST_DISABLE": "guard,timer"}
    install_lock = rp.common / "agent-flow" / "install.lock"
    control = rp.common / "agent-flow" / "control.jsonl"
    ledger = vh.run_dir(rp, body) / "ledger.jsonl"
    holder = None

    def desired() -> str:
        status = sh.af(rp, "status", "--board", binary=machine, extra_env=env)
        assert status.returncode == 0, (status.stdout, status.stderr)
        board = json.loads(status.stdout)
        assert board["self"]["sha256"] == installed_digest
        return next(row["desired"] for row in board["runs"] if row["run"] == rid)

    try:
        assert hashlib.sha256(rp.binary.read_bytes()).digest() == hashlib.sha256(binary.read_bytes()).digest()
        assert install_lock.is_file()
        holder = subprocess.Popen([
            sys.executable, "-c",
            "import fcntl, os, signal, sys; "
            "fd = open(sys.argv[1], 'r+'); fcntl.flock(fd, fcntl.LOCK_EX); "
            "os.kill(os.getpid(), signal.SIGSTOP)",
            str(install_lock),
        ])
        _wait_stopped(holder.pid)

        paused = sh.af(rp, "hold", "--pause", extra_env=env)
        assert paused.returncode == 0, (paused.stdout, paused.stderr)
        assert desired() == "held"
        _wait_stopped(holder.pid)
        history = control.read_bytes()
        before = ledger.read_bytes()
        blocked = vh.cont(rp, body, binary=machine, extra_env=env)
        assert blocked.returncode == 2 and "on_hold" in blocked.stderr, (blocked.stdout, blocked.stderr)
        assert ledger.read_bytes() == before
        assert vh.of_type(rp, body, "evidence.verify") == []
        assert control.read_bytes() == history

        cleared = sh.af(rp, "hold", "--clear", binary=machine, extra_env=env)
        assert cleared.returncode == 0, (cleared.stdout, cleared.stderr)
        assert json.loads(cleared.stdout) == {"cleared": True, "gen": json.loads(paused.stdout)["gen"]}
        assert desired() == "live"
        _wait_stopped(holder.pid)
        resumed = vh.cont(rp, body, binary=machine, extra_env=env)
        assert resumed.returncode == 0, (resumed.stdout, resumed.stderr)
        assert vh.results(rp, body)[-1]["payload"]["result"] == "green"

        paused_again = sh.af(rp, "hold", "--pause", binary=machine, extra_env=env)
        assert paused_again.returncode == 0, (paused_again.stdout, paused_again.stderr)
        assert json.loads(paused_again.stdout)["gen"] > json.loads(paused.stdout)["gen"]
        cleared_again = sh.af(rp, "hold", "--clear", binary=machine, extra_env=env)
        assert cleared_again.returncode == 0, (cleared_again.stdout, cleared_again.stderr)
        assert manifest.read_bytes() == pinned
        assert hashlib.sha256(installed.read_bytes()).hexdigest() == installed_digest

        aborted = sh.af(rp, "abort", "--run", rid, extra_env=env)
        assert aborted.returncode == 0, (aborted.stdout, aborted.stderr)
        reconciled = sh.af(rp, "reconcile", "--all", extra_env=env)
        assert reconciled.returncode == 0, (reconciled.stdout, reconciled.stderr)
        _wait_stopped(holder.pid)
    finally:
        _kill_proc(holder)
        sh.af(rp, "hold", "--clear", extra_env=env)
        sh.af(rp, "abort", "--run", rid, extra_env=env)



def test_plain_start_respects_hold(tmp_path: Path) -> None:
    af_bin = harness.seam_af_bin()
    base = tmp_path / "case"
    base.mkdir(parents=True, exist_ok=True)
    ctx = harness.new_repo(
        base / "repo",
        binary=af_bin,
        state_root=base / "state",
        home=base / "home",
    )
    sroot = harness.scope_root(home=ctx.home, state_root=ctx.state_root, binary=af_bin)
    spec_path = base / "spec.md"
    spec_path.write_text(harness.DEFAULT_SPEC, encoding="utf-8")
    try:
        h_res = harness.run_af_env(
            ["hold", "--pause"],
            cwd=ctx.path,
            binary=af_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env=_merged_test_env(HUMAN_ENV),
            timeout=10.0,
        )
        assert h_res.returncode == 0

        control = ctx.common / "agent-flow" / "control.jsonl"
        control_before = control.read_bytes()
        malformed = base / "malformed-route.json"
        malformed.write_text("{", encoding="utf-8")
        unsupported = base / "unsupported-route.json"
        unsupported.write_text(json.dumps({
            "schema": 1, "choice": "not-a-flow@1", "considered": [],
            "reason": "invalid route", "supersedes": None,
        }), encoding="utf-8")
        fifo = base / "route.fifo"
        os.mkfifo(fifo)
        synthetic_secret = "ghp_" + uuid.uuid4().hex + uuid.uuid4().hex[:4]
        for opts in ([], ["--request-id", _uuid()]):
            for invalid_args, refusal in (
                (["--composition", harness.DEFAULT_COMPOSITION, "--model", "invalid"], "unknown_model"),
                (["--flow", "not-a-flow@1", "--reason", "invalid route"], "route_not_in_table"),
                (["--composition", harness.DEFAULT_COMPOSITION, "--route", str(malformed)], "route_invalid"),
                (["--composition", harness.DEFAULT_COMPOSITION, "--route", str(unsupported)], "route_not_in_table"),
                (["--composition", harness.DEFAULT_COMPOSITION, "--route", str(fifo)], "route_invalid"),
                (["--flow", f"{harness.DEFAULT_COMPOSITION}@1", "--reason", synthetic_secret], "secret_shaped"),
                (["--composition", harness.DEFAULT_COMPOSITION, "--route", synthetic_secret], "secret_shaped"),
                (["--composition", harness.DEFAULT_COMPOSITION, "--model", f"worker={synthetic_secret}"], "secret_shaped"),
            ):
                invalid = harness.run_af_env(
                    ["start", "--spec", str(spec_path), *invalid_args, *opts],
                    cwd=ctx.path, binary=af_bin, home=ctx.home, state_root=ctx.state_root,
                    env=_merged_test_env(HUMAN_ENV), timeout=10.0,
                )
                assert synthetic_secret not in invalid.stdout + invalid.stderr
                report = json.loads(invalid.stdout)
                assert invalid.returncode == 2 and report["refused"] == refusal, report
                stderr_code = refusal if opts else "start"
                assert invalid.stderr.endswith(f"af: {stderr_code}: {report['message']}\n")
        assert control.read_bytes() == control_before

        plain_res = harness.run_af_env(
            ["start", "--composition", harness.DEFAULT_COMPOSITION, "--spec", str(spec_path)],
            cwd=ctx.path,
            binary=af_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env=_merged_test_env(HUMAN_ENV),
            timeout=10.0,
        )
        assert plain_res.returncode == 2, f"plain start under hold must be 2, got {plain_res.returncode} {plain_res.stdout} {plain_res.stderr}"
        assert "on_hold" in plain_res.stderr or "on_hold" in plain_res.stdout

        runs_dir = ctx.common / "agent-flow" / "runs"
        created_runs = [p for p in runs_dir.iterdir() if p.is_dir() and _is_uuid(p.name)] if runs_dir.is_dir() else []
        assert not created_runs, f"no run directory must be created under hold: {created_runs}"

        dis_res = harness.run_af_env(
            ["start", "--composition", harness.DEFAULT_COMPOSITION, "--spec", str(spec_path)],
            cwd=ctx.path,
            binary=af_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env=_merged_test_env({**HUMAN_ENV, "AF_TEST_DISABLE": "start_common_checks"}),
            timeout=15.0,
        )
        assert dis_res.returncode == 0, f"disabled start_common_checks must bypass hold, got {dis_res.returncode}"
        created_runs_after = [p for p in runs_dir.iterdir() if p.is_dir() and _is_uuid(p.name)]
        assert len(created_runs_after) == 1, f"expected 1 created run, got {created_runs_after}"
        bypassed_run = created_runs_after[0].name
        recs = harness.ledger_records(ctx.common, bypassed_run)
        assert len(recs) >= 1
        assert recs[0]["type"] == "run.created"
        b_res = harness.run_af_env(
            ["status", "--board"],
            cwd=ctx.path,
            binary=af_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env=_merged_test_env(HUMAN_ENV),
            timeout=10.0,
        )
        assert b_res.returncode == 0
        b_runs = json.loads(b_res.stdout).get("runs", [])
        assert any(r.get("run") == bypassed_run for r in b_runs)
    finally:
        _cleanup_sroot(sroot)


@pytest.mark.parametrize("requested", [False, True], ids=["plain", "request"])
def test_start_validates_step0_before_hold(af_bin: Path, tmp_path: Path, requested: bool) -> None:
    rp = sh.setup(af_bin, tmp_path, install_args=("--ci",))
    spec = sh.spec_file(rp)
    existing, _ = sh.ok_start(rp, "--spec", str(spec))
    run = existing["run"]
    route = sh.write(tmp_path / "route.json", json.dumps({
        "schema": 1, "choice": f"{sh.COMPOSITION}@1", "considered": [],
        "reason": "replace the existing run", "supersedes": run,
    }))
    malformed_spec = sh.write(tmp_path / "malformed.md", "- S1: missing verifier\n")
    fifo_spec = tmp_path / "spec.fifo"
    os.mkfifo(fifo_spec)
    synthetic_secret = "ghp_" + uuid.uuid4().hex + uuid.uuid4().hex[:4]
    secret_spec = sh.write(tmp_path / "secret.md", f"- S1: works (verify: test {synthetic_secret})\n")
    paused = sh.af(rp, "hold", "--pause", extra_env=HUMAN_ENV)
    assert paused.returncode == 0, (paused.stdout, paused.stderr)

    runtime = rp.common / "agent-flow"
    control = runtime / "control.jsonl"
    control_before = control.read_bytes()
    ledger = sh.ledger_path(rp, run)
    ledger_before = ledger.read_bytes()
    residue_before = sh.residue(rp)
    journals_before = sorted((runtime / "starts").glob("*.json"))
    mode = ["--request-id", _uuid(), "--origin", "card:held-start"] if requested else []
    failures = []
    for expected, spec_path, options in (
        ("route_supersedes_not_aborted", spec, ["--route", str(route)]),
        ("route_supersedes_not_aborted", spec, ["--route", str(route), "--budget", "1.0"]),
        ("spec_invalid", malformed_spec, []),
        ("spec_invalid", malformed_spec, ["--route", str(route), "--budget", "1.0"]),
        ("spec_invalid", malformed_spec, ["--budget", "1.0"]),
        ("spec_invalid", fifo_spec, []),
        ("secret_shaped", secret_spec, []),
        ("budget_configuration", spec, ["--budget", "1.0"]),
        ("on_hold", spec, []),
    ):
        result = sh.start(rp, "--spec", str(spec_path), *options, *mode, extra_env=HUMAN_ENV)
        assert result.returncode == 2, (result.stdout, result.stderr)
        assert synthetic_secret not in result.stdout + result.stderr
        report = json.loads(result.stdout)
        if report["refused"] != expected:
            failures.append((expected, report))
        stderr_code = expected if requested or expected == "on_hold" else "start"
        assert result.stderr.endswith(f"af: {stderr_code}: {report['message']}\n")
        assert control.read_bytes() == control_before
        assert ledger.read_bytes() == ledger_before
        assert sh.residue(rp) == residue_before
        assert sorted((runtime / "starts").glob("*.json")) == journals_before
    assert not failures, failures


@pytest.mark.parametrize("obligation_disabled", [False, True])
def test_hold_cancel_covers_paused_run(tmp_path: Path, obligation_disabled: bool) -> None:
    af_bin = harness.seam_af_bin()
    ctx, sroot, started, _ = _setup_scoped_run(tmp_path, binary=af_bin)
    run_id = started.run_id
    assert run_id
    report = tmp_path / "worker.json"
    wstatus = tmp_path / "worker.status"
    sup = None
    isolated_env = {**HUMAN_ENV, "AF_TEST_DISABLE": "sweep,guard,timer"}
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
            env=_merged_test_env(isolated_env),
            timeout=20.0,
        )
        assert p_res.returncode == 0, f"pause rc={p_res.returncode} {p_res.stderr}"
        sup.wait(timeout=10.0)

        pre_recs = harness.ledger_records(ctx.common, run_id)
        assert pre_recs[-1]["type"] == "run.paused"

        h_res = harness.run_af_env(
            ["hold", "--cancel"],
            cwd=ctx.path,
            binary=af_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env=_merged_test_env({**isolated_env, "AF_TEST_FAULT": "hold.recorded:kill"}),
            timeout=10.0,
        )
        assert h_res.returncode in (137, -9)

        cl_early = harness.run_af_env(
            ["hold", "--clear"],
            cwd=ctx.path,
            binary=af_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env=_merged_test_env(isolated_env),
            timeout=10.0,
        )
        assert cl_early.returncode == 2, f"clear before fulfillment must be 2, got {cl_early.returncode}"
        assert "hold_unfulfilled" in cl_early.stderr or "hold_unfulfilled" in cl_early.stdout

        if obligation_disabled:
            cl_dis = harness.run_af_env(
                ["hold", "--clear"],
                cwd=ctx.path,
                binary=af_bin,
                home=ctx.home,
                state_root=ctx.state_root,
                env=_merged_test_env({**isolated_env, "AF_TEST_DISABLE": "sweep,guard,timer,obligation_paused"}),
                timeout=10.0,
            )
            assert cl_dis.returncode == 0, f"disabled obligation_paused must allow clear, got {cl_dis.returncode}"

            res_dis = harness.run_af_env(
                ["resume", "--run", run_id],
                cwd=ctx.path,
                binary=af_bin,
                home=ctx.home,
                state_root=ctx.state_root,
                env=_merged_test_env(HUMAN_ENV),
                timeout=10.0,
            )
            assert res_dis.returncode == 0, f"resume after clear must be 0, got {res_dis.returncode} {res_dis.stderr}"
            res_recs = harness.ledger_records(ctx.common, run_id)
            assert any(r["type"] == "run.resumed" for r in res_recs), f"run.resumed missing: {res_recs}"
            return

        intent = ctx.common / "agent-flow" / "runs" / run_id / "abort.intent"
        assert not intent.exists()

        swept = harness.run_af_env(
            ["continue", "--run", run_id],
            cwd=ctx.path,
            binary=af_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env=_merged_test_env({**HUMAN_ENV, "AF_TEST_DISABLE": "guard,timer"}),
            timeout=15.0,
        )
        assert swept.returncode == 2, f"sweep rc={swept.returncode} {swept.stderr}"
        assert json.loads(intent.read_text(encoding="utf-8"))["cause"] == "hold"

        post_recs = harness.ledger_records(ctx.common, run_id)
        assert post_recs[-1]["type"] == "run.aborted", f"last record: {post_recs[-1]}"
        assert post_recs[-1].get("payload", {}).get("cause") == "hold"

        cl_res = harness.run_af_env(
            ["hold", "--clear"],
            cwd=ctx.path,
            binary=af_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env=_merged_test_env(HUMAN_ENV),
            timeout=10.0,
        )
        assert cl_res.returncode == 0, f"clear rc={cl_res.returncode} {cl_res.stderr}"
    finally:
        _kill_proc(sup)
        _teardown_run(ctx, run_id, binary=af_bin)
        _cleanup_sroot(sroot)


@pytest.mark.parametrize("scoped", [False, True], ids=["unscoped", "scoped"])
def test_hold_clear_allows_queued_request_without_residue(tmp_path: Path, scoped: bool) -> None:
    af_bin = harness.seam_af_bin()
    ctx = harness.new_repo(tmp_path / "repo", binary=af_bin)
    spec_path = tmp_path / "spec.md"
    spec_path.write_text(harness.DEFAULT_SPEC, encoding="utf-8")
    request_id = _uuid()
    env = {**HUMAN_ENV, "AF_TEST_DISABLE": "sweep,guard,timer"}

    def run(args: list[str]) -> subprocess.CompletedProcess[str]:
        return harness.run_af_env(
            args,
            cwd=ctx.path,
            binary=af_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env=_merged_test_env(env),
            timeout=15.0,
        )

    args = ["start", "--composition", harness.DEFAULT_COMPOSITION, "--spec", str(spec_path), "--request-id", request_id]
    log = tmp_path / "start.log"
    sroot = harness.scope_root(binary=af_bin, home=ctx.home, state_root=ctx.state_root) if scoped else None
    leaf = sroot / f"start-{request_id}" if sroot is not None else None
    fault = "start.scope_joined" if scoped else "start.requested"
    starter = None
    queued_run = None
    try:
        starter = harness.popen_af_env(
            args, cwd=ctx.path, binary=af_bin, home=ctx.home, state_root=ctx.state_root,
            env=_merged_test_env({**env, "AF_TEST_FAULT": f"{fault}:hang", "AF_TEST_FAULT_LOG": str(log)}),
        )
        harness.wait_fault(log, fault)
        _wait_stopped(starter.pid)
        assert run(["hold", "--cancel"]).returncode == 0
        if leaf is not None:
            sweep = harness.run_af_env(
                ["reconcile", "--all"], cwd=ctx.path, binary=af_bin, home=ctx.home,
                state_root=ctx.state_root, env=_merged_test_env({**HUMAN_ENV, "AF_TEST_DISABLE": "guard,timer"}),
            )
            assert sweep.returncode == 4, (sweep.stdout, sweep.stderr)
            assert any(
                row["what"] == "start_scope" and row["why"] == f"request:{request_id}"
                for row in json.loads(sweep.stdout)["pending"]
            )
            assert str(starter.pid) in (leaf / "cgroup.procs").read_text().split()
            blocked = run(["hold", "--clear"])
            assert blocked.returncode == 2 and "hold_unfulfilled" in blocked.stderr

        starter.send_signal(signal.SIGCONT)
        out, err = starter.communicate(timeout=15.0)
        assert starter.returncode == 2 and "on_hold" in err, (out, err)
        requested = json.loads(out.splitlines()[0])
        assert requested["requested"] == request_id
        queued_run = requested["run"]
        assert not (ctx.common / "agent-flow" / "runs" / queued_run / "ledger.jsonl").exists()
        if leaf is not None:
            assert "populated 0" in (leaf / "cgroup.events").read_text().splitlines()

        clear = run(["hold", "--clear"])
        assert clear.returncode == 0, (clear.stdout, clear.stderr)
        restarted = run(args)
        assert restarted.returncode == 0, (restarted.stdout, restarted.stderr)
        assert harness.parse_report(restarted)["run"] == queued_run
        for line in restarted.stdout.splitlines():
            if line.startswith("continue_receipt: "):
                receipt = json.loads(line.removeprefix("continue_receipt: "))
                assert receipt["verb"] == "start" and receipt["run"] == queued_run
    finally:
        _kill_proc(starter)
        if sroot is not None:
            if queued_run is not None and (ctx.common / "agent-flow/runs" / queued_run / "ledger.jsonl").exists():
                _teardown_run(ctx, queued_run, binary=af_bin)
            else:
                run(["abort", "--request", request_id])
            harness.cleanup_scope_root(sroot)


def test_hold_clear_refuses_unfsynced_intent_while_commit_gate_held(tmp_path: Path) -> None:
    af_bin = harness.seam_af_bin()
    ctx, sroot, started, _ = _setup_scoped_run(tmp_path, binary=af_bin)
    run_id = started.run_id
    assert run_id
    fault_log = tmp_path / "intent_linked.log"
    abort_proc = None
    try:
        h_res = harness.run_af_env(
            ["hold", "--cancel"],
            cwd=ctx.path,
            binary=af_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env=_merged_test_env(
                {
                    **HUMAN_ENV,
                    "AF_TEST_DISABLE": "sweep,guard,timer",
                    "AF_TEST_FAULT": "hold.recorded:kill",
                }
            ),
            timeout=10.0,
        )
        assert h_res.returncode in (137, -9)

        abort_proc = harness.popen_af_env(
            ["abort", "--run", run_id],
            cwd=ctx.path,
            binary=af_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env=_merged_test_env(
                {
                    **HUMAN_ENV,
                    "AF_TEST_DISABLE": "sweep,guard,timer",
                    "AF_TEST_FAULT": "abort.intent_linked:hang",
                    "AF_TEST_FAULT_LOG": str(fault_log),
                }
            ),
        )
        hit = harness.wait_fault(fault_log, "abort.intent_linked", timeout=10.0)
        _wait_stopped(hit.pid)

        cl_held = harness.run_af_env(
            ["hold", "--clear"],
            cwd=ctx.path,
            binary=af_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env=_merged_test_env({**HUMAN_ENV, "AF_TEST_DISABLE": "sweep"}),
            timeout=10.0,
        )
        assert cl_held.returncode == 2, f"clear while commit.gate held must be 2, got {cl_held.returncode} {cl_held.stdout} {cl_held.stderr}"
        assert "hold_unfulfilled" in cl_held.stderr or "hold_unfulfilled" in cl_held.stdout

        _safe_kill_pid(hit.pid, _proc_start_time(hit.pid), signal.SIGCONT)
        out, err = abort_proc.communicate(timeout=15.0)
        assert abort_proc.returncode == 0, f"abort rc={abort_proc.returncode} {out} {err}"

        cl_ok = harness.run_af_env(
            ["hold", "--clear"],
            cwd=ctx.path,
            binary=af_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env=_merged_test_env(HUMAN_ENV),
            timeout=10.0,
        )
        assert cl_ok.returncode == 0, f"clear after fsync must be 0, got {cl_ok.returncode} {cl_ok.stderr}"
    finally:
        _kill_proc(abort_proc)
        _teardown_run(ctx, run_id, binary=af_bin)
        _cleanup_sroot(sroot)


@pytest.mark.parametrize("reboot", [False, True], ids=["empty-scope", "missing-root"])
def test_hold_clear_rolls_back_dead_starter_and_keeps_request(tmp_path: Path, reboot: bool) -> None:
    af_bin = harness.seam_af_bin()
    ctx = harness.new_repo(tmp_path / "repo", binary=af_bin)
    sroot = harness.scope_root(binary=af_bin, home=ctx.home, state_root=ctx.state_root)
    spec = tmp_path / "spec.md"
    spec.write_text(harness.DEFAULT_SPEC, encoding="utf-8")
    request_id = _uuid()
    args = ["start", "--composition", harness.DEFAULT_COMPOSITION, "--spec", str(spec), "--request-id", request_id]
    rid = None

    def run(argv: list[str], fault: str | None = None) -> subprocess.CompletedProcess[str]:
        return harness.run_af_env(
            argv, cwd=ctx.path, binary=af_bin, home=ctx.home, state_root=ctx.state_root,
            env=_merged_test_env({**HUMAN_ENV, "AF_TEST_DISABLE": "sweep,guard,timer", "AF_TEST_FAULT": fault}),
            timeout=15.0,
        )

    try:
        killed = run(args, "start.worktree:kill")
        assert killed.returncode in (-9, 137), (killed.stdout, killed.stderr)
        rid = json.loads(killed.stdout.splitlines()[0])["run"]
        journal = ctx.common / "agent-flow" / "starts" / f"{rid}.json"
        run_dir = ctx.common / "agent-flow" / "runs" / rid
        leaf = sroot / f"start-{request_id}"
        assert journal.is_file() and not (run_dir / "ledger.jsonl").exists()
        assert list((ctx.state_root / "worktrees").rglob(f"int-{rid}"))
        assert "populated 0" in (leaf / "cgroup.events").read_text().splitlines()
        assert run(["hold", "--cancel"]).returncode == 0

        if reboot:
            harness.cleanup_scope_root(leaf)
            harness.cleanup_scope_root(sroot)
            assert not sroot.exists()
        clear = run(["hold", "--clear"])
        assert clear.returncode == 0, (clear.stdout, clear.stderr)
        assert not journal.exists() and not (run_dir / "ledger.jsonl").exists()
        assert not list((ctx.state_root / "worktrees").rglob(f"int-{rid}"))
        ctrl = ctx.common / "agent-flow" / "control.jsonl"
        events = [json.loads(line) for line in ctrl.read_text(encoding="utf-8").splitlines()]
        assert [r["type"] for r in events if r["payload"].get("request_id") == request_id] == ["start.requested"]

        if reboot:
            sroot.mkdir()
        retried = run(args)
        assert retried.returncode == 0, (retried.stdout, retried.stderr)
        assert harness.parse_report(retried)["run"] == rid
    finally:
        if rid is not None and (ctx.common / "agent-flow/runs" / rid / "ledger.jsonl").exists():
            _teardown_run(ctx, rid, binary=af_bin)
        _cleanup_sroot(sroot)


def test_reconcile_reports_queued_journal_and_same_request_can_retry(tmp_path: Path) -> None:
    binary = harness.seam_af_bin()
    ctx = harness.new_repo(tmp_path / "repo", binary=binary)
    spec = tmp_path / "spec.md"
    spec.write_text(harness.DEFAULT_SPEC, encoding="utf-8")
    req = _uuid()
    args = ["start", "--composition", harness.DEFAULT_COMPOSITION, "--spec", str(spec), "--request-id", req]
    runtime = ctx.common / "agent-flow"
    rid = None

    def run(argv: list[str], fault: str | None = None) -> subprocess.CompletedProcess[str]:
        return harness.run_af_env(
            argv, cwd=ctx.path, binary=binary, home=ctx.home, state_root=ctx.state_root,
            env=_merged_test_env({**HUMAN_ENV, "AF_TEST_DISABLE": "guard,timer", "AF_TEST_FAULT": fault}),
            timeout=15,
        )

    try:
        killed = run(args, "start.worktree:kill")
        assert killed.returncode in (-9, 137), (killed.stdout, killed.stderr)
        rid = json.loads(killed.stdout.splitlines()[0])["run"]
        journal = runtime / "starts" / f"{rid}.json"
        ledger = runtime / "runs" / rid / "ledger.jsonl"
        assert journal.is_file() and not ledger.exists()
        assert list(ctx.state_root.rglob(f"int-{rid}"))
        control_before = (runtime / "control.jsonl").read_bytes()

        reconcile = run(["reconcile", "--all"])
        assert reconcile.returncode == 4, (reconcile.stdout, reconcile.stderr)
        report = json.loads(reconcile.stdout)
        assert report["converged"] is False
        assert {"run": rid, "what": "start_journal", "why": f"request:{req}"} in report["pending"]
        doctor = run(["doctor"])
        pending = json.loads(doctor.stdout)["doctor"]["pending_cleanup"]
        assert any(
            row.get("request_id") == req and row.get("run") == rid and "start_journal" in row["pending"]
            for row in pending
        ), pending
        status = run(["status", "--board"])
        assert status.returncode == 0, (status.stdout, status.stderr)
        queued = next(row for row in json.loads(status.stdout)["requests"] if row["request_id"] == req)
        assert queued["state"] == "queued" and queued["run"] == rid
        cleanup = next(row for row in pending if row.get("request_id") == req)
        assert queued["cleanup"] == {"pending": cleanup["pending"], "recovery": cleanup["recovery"]}
        assert journal.is_file() and not ledger.exists()
        assert (runtime / "control.jsonl").read_bytes() == control_before

        retried = run(args)
        assert retried.returncode == 0 and harness.parse_report(retried)["run"] == rid, (
            retried.stdout, retried.stderr,
        )
        assert not journal.exists() and ledger.is_file()
        clean = run(["reconcile", "--all"])
        assert clean.returncode == 0 and json.loads(clean.stdout)["converged"] is True
    finally:
        if rid is not None and (runtime / "runs" / rid / "ledger.jsonl").is_file():
            _teardown_run(ctx, rid, binary=binary)


def test_hold_cancel_publishes_for_another_run_while_first_gate_is_stalled(tmp_path: Path) -> None:
    af_bin = harness.seam_af_bin()
    ctx, sroot, started1, env = _setup_scoped_run(tmp_path, binary=af_bin, subdir="case1")
    r1 = started1.run_id
    assert r1
    started2 = harness.start_run(
        ctx,
        binary=af_bin,
        composition=harness.DEFAULT_COMPOSITION,
        env=env,
        request_id=_uuid(),
    )
    r2 = started2.run_id
    assert r2
    rec_log = tmp_path / "rec_stalled.log"
    rec_proc = None
    try:
        h_res = harness.run_af_env(
            ["hold", "--cancel"],
            cwd=ctx.path,
            binary=af_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env=_merged_test_env(
                {
                    **HUMAN_ENV,
                    "AF_TEST_DISABLE": "sweep,guard,timer",
                    "AF_TEST_FAULT": "hold.recorded:kill",
                }
            ),
            timeout=10.0,
        )
        assert h_res.returncode in (137, -9)

        rec_proc = harness.popen_af_env(
            ["reconcile", "--run", r1],
            cwd=ctx.path,
            binary=af_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env=_merged_test_env(
                {
                    **HUMAN_ENV,
                    "AF_TEST_DISABLE": "sweep,guard,timer",
                    "AF_TEST_FAULT": "abort.intent_linked:hang",
                    "AF_TEST_FAULT_LOG": str(rec_log),
                }
            ),
        )
        hit = harness.wait_fault(rec_log, "abort.intent_linked", timeout=10.0)
        _wait_stopped(hit.pid)
        owner_file = ctx.common / "agent-flow" / "control.lock.owner"
        assert not owner_file.exists()
        independent = harness.run_af_env(
            ["reconcile", "--run", r2],
            cwd=ctx.path,
            binary=af_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env=_merged_test_env({**HUMAN_ENV, "AF_TEST_DISABLE": "sweep,guard,timer"}),
            timeout=10.0,
        )
        assert independent.returncode == 0, (independent.stdout, independent.stderr)
        assert harness._proc_state(hit.pid) in ("T", "t")
        recs = harness.ledger_records(ctx.common, r2)
        assert recs[-1]["type"] == "run.aborted" and recs[-1]["payload"]["cause"] == "hold"

        cont_res = harness.run_af_env(
            ["continue", "--run", r2],
            cwd=ctx.path,
            binary=af_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env=_merged_test_env(
                {
                    **HUMAN_ENV,
                    "AF_TEST_LOCK_DEADLINE_S": "2",
                    "AF_TEST_DISABLE": "timer",
                }
            ),
            timeout=15.0,
        )
        assert cont_res.returncode == 2, f"continue rc={cont_res.returncode} {cont_res.stdout} {cont_res.stderr}"

        def _both_aborted() -> tuple[bool, str]:
            recs1 = harness.ledger_records(ctx.common, r1)
            recs2 = harness.ledger_records(ctx.common, r2)
            ok1 = bool(recs1 and recs1[-1]["type"] == "run.aborted" and recs1[-1].get("payload", {}).get("cause") == "hold")
            ok2 = bool(recs2 and recs2[-1]["type"] == "run.aborted" and recs2[-1].get("payload", {}).get("cause") == "hold")
            if ok1 and ok2:
                return True, "ok"
            return False, f"r1={recs1[-1:] if recs1 else []} r2={recs2[-1:] if recs2 else []}"

        harness.wait_until(_both_aborted, timeout_s=20.0, interval_s=0.1)

        cl_res = harness.run_af_env(
            ["hold", "--clear"],
            cwd=ctx.path,
            binary=af_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env=_merged_test_env(HUMAN_ENV),
            timeout=10.0,
        )
        assert cl_res.returncode == 0, f"clear rc={cl_res.returncode} {cl_res.stderr}"
    finally:
        _kill_proc(rec_proc)
        _teardown_run(ctx, r1, binary=af_bin)
        _teardown_run(ctx, r2, binary=af_bin)
        _cleanup_sroot(sroot)


def test_replacing_cancel_hold_does_not_abort_new_genesis(tmp_path: Path) -> None:
    binary = harness.seam_af_bin()
    ctx = harness.new_repo(tmp_path / "repo", binary=binary)
    env = _merged_test_env({**HUMAN_ENV, "AF_TEST_DISABLE": "sweep,guard,timer"})
    old = harness.start_run(ctx, binary=binary, request_id=_uuid(), env=env).run_id
    assert old
    log = tmp_path / "old-hold.log"
    hold = None
    new = None

    def run(args: list[str]) -> subprocess.CompletedProcess[str]:
        result = harness.run_af_env(args, cwd=ctx.path, binary=binary, env=env,
                                    home=ctx.home, state_root=ctx.state_root, timeout=15)
        assert result.returncode == 0, (result.stdout, result.stderr)
        return result

    try:
        hold = harness.popen_af_env(
            ["hold", "--cancel"], cwd=ctx.path, binary=binary, home=ctx.home,
            state_root=ctx.state_root,
            env={**env, "AF_TEST_FAULT": "hold.recorded:hang", "AF_TEST_FAULT_LOG": str(log)},
        )
        harness.wait_fault(log, "hold.recorded")
        _wait_stopped(hold.pid)
        run(["reconcile", "--run", old])
        assert harness.ledger_records(ctx.common, old)[-1]["payload"]["cause"] == "hold"
        run(["hold", "--clear"])
        new = harness.start_run(ctx, binary=binary, request_id=_uuid(), env=env).run_id
        assert new and new != old
        assert json.loads(run(["hold", "--pause"]).stdout)["gen"] == 2
        hold.send_signal(signal.SIGCONT)
        out, err = hold.communicate(timeout=10)
        assert hold.returncode == 0 and json.loads(out)["gen"] == 1, (out, err)
        new_dir = ctx.common / "agent-flow" / "runs" / new
        assert not (new_dir / "abort.intent").exists()
        assert json.loads(run(["reconcile", "--run", new]).stdout)["desired"] == "held"
        assert all(r["type"] != "run.aborted" for r in harness.ledger_records(ctx.common, new))
        run(["hold", "--clear"])
        assert json.loads(run(["reconcile", "--run", new]).stdout)["desired"] == "live"
    finally:
        _kill_proc(hold)
        if new:
            _teardown_run(ctx, new, binary=binary)


@pytest.mark.parametrize("cleaner", ["reconcile", "hold-clear"])
def test_held_orphan_start_descendant_is_reaped_without_cancelling(tmp_path: Path, cleaner: str) -> None:
    binary = harness.seam_af_bin()
    real_git = shutil.which("git")
    assert real_git is not None
    wrapper = _write_hook_git_wrapper(tmp_path / "git-wrapper.sh", real_git)
    ctx = harness.new_repo(tmp_path / "repo", binary=binary,
                           install_args=("--ci", "--toolchain", f"git={wrapper}"))
    root = harness.scope_root(binary=binary, home=ctx.home, state_root=ctx.state_root)
    spec = tmp_path / "spec.md"
    spec.write_text(harness.DEFAULT_SPEC, encoding="utf-8")
    pid_file = tmp_path / "descendant.pid"
    (tmp_path / "start").write_text(
        "import os, signal\n"
        f"with open({str(pid_file)!r}, 'w') as report:\n"
        "    print(os.getpid(), file=report)\n"
        "signal.pause()\n",
        encoding="utf-8",
    )
    hook = ctx.common / "hooks" / "post-checkout"
    hook.parent.mkdir(exist_ok=True)
    hook.write_text(
        f"""#!/usr/bin/env python3
import os
import sys

if os.fork() == 0:
    os.setsid()
    fd = os.open(os.devnull, os.O_RDWR)
    for stream in (0, 1, 2):
        os.dup2(fd, stream)
    os.chdir({str(tmp_path)!r})
    os.execv(sys.executable, ["af", "start"])
""", encoding="utf-8",
    )
    hook.chmod(0o755)
    req = _uuid()
    leaf = root / f"start-{req}"
    runtime = ctx.common / "agent-flow"
    args = ["start", "--composition", harness.DEFAULT_COMPOSITION, "--spec", str(spec), "--request-id", req]
    env = {**HUMAN_ENV, "AF_TEST_DISABLE": "guard,timer"}
    isolated = {**env, "AF_TEST_DISABLE": "sweep,guard,timer"}
    log = tmp_path / "starter.log"
    starter = None
    descendant = stamp = rid = None

    def run(argv: list[str], opts=env) -> subprocess.CompletedProcess[str]:
        return harness.run_af_env(argv, cwd=ctx.path, binary=binary, env=_merged_test_env(opts),
                                  home=ctx.home, state_root=ctx.state_root, timeout=15)

    try:
        starter = harness.popen_af_env(
            args, cwd=ctx.path, binary=binary, home=ctx.home, state_root=ctx.state_root,
            env=_merged_test_env({**isolated, "AF_TEST_FAULT": "start.worktree:hang",
                                  "AF_TEST_FAULT_LOG": str(log)}),
        )
        harness.wait_fault(log, "start.worktree")
        _wait_stopped(starter.pid)
        harness.wait_until(lambda: (pid_file.exists() and bool(pid_file.read_text().strip()), "descendant PID"))
        descendant = int(pid_file.read_text())
        stamp = _proc_start_time(descendant)
        assert stamp is not None
        assert Path(f"/proc/{descendant}/cmdline").read_bytes().split(b"\0")[:2] == [b"af", b"start"]
        members = (leaf / "cgroup.procs").read_text().split()
        assert str(descendant) in members and str(starter.pid) in members
        mode = "--pause" if cleaner == "reconcile" else "--cancel"
        assert run(["hold", mode], isolated).returncode == 0
        active = run(["reconcile", "--all"])
        assert active.returncode == 4, (active.stdout, active.stderr)
        assert any(
            row["what"] == "start_scope" and row["why"] == f"request:{req}"
            for row in json.loads(active.stdout)["pending"]
        )
        assert _proc_start_time(descendant) == stamp
        assert str(starter.pid) in (leaf / "cgroup.procs").read_text().split()

        starter.kill()
        out, err = starter.communicate(timeout=10)
        assert starter.returncode == -signal.SIGKILL, (out, err)
        rid = json.loads(out.splitlines()[0])["run"]
        assert "populated 1" in (leaf / "cgroup.events").read_text().splitlines()
        assert "on_hold" in run(args, isolated).stderr

        with (runtime / "worktree-create.lock").open("rb") as create:
            fcntl.flock(create, fcntl.LOCK_EX)
            blocked = run(["reconcile", "--all"])
            assert blocked.returncode == 4, (blocked.stdout, blocked.stderr)
            assert {"run": rid, "what": "start_scope", "why": f"request:{req}"} in json.loads(blocked.stdout)["pending"]
            assert str(descendant) in (leaf / "cgroup.procs").read_text().split()

        cleanup = run(["reconcile", "--all"] if cleaner == "reconcile" else ["hold", "--clear"])
        if cleaner == "reconcile":
            assert cleanup.returncode == 4, (cleanup.stdout, cleanup.stderr)
            assert json.loads(cleanup.stdout)["pending"] == [
                {"run": rid, "what": "start_journal", "why": f"request:{req}"},
            ]
        else:
            assert cleanup.returncode == 0, (cleanup.stdout, cleanup.stderr)
        assert harness.p1a_members_dead([descendant], leaf)[0]
        assert not leaf.exists()
        if cleaner == "reconcile":
            assert run(["hold", "--clear"]).returncode == 0
        events = [json.loads(line) for line in (runtime / "control.jsonl").read_text().splitlines()]
        assert [r["type"] for r in events if r["payload"].get("request_id") == req] == ["start.requested"]
        hook.unlink()
        retried = run(args)
        assert retried.returncode == 0, (retried.stdout, retried.stderr)
        assert harness.parse_report(retried)["run"] == rid
    finally:
        _kill_proc(starter)
        if descendant is not None:
            _safe_kill_pid(descendant, stamp)
        if rid is not None and (runtime / "runs" / rid / "ledger.jsonl").exists():
            _teardown_run(ctx, rid, binary=binary)
        _cleanup_sroot(root)


def test_hold_clear_after_tombstoned_root_disappears(tmp_path: Path) -> None:
    binary = harness.seam_af_bin()
    ctx = harness.new_repo(tmp_path / "repo", binary=binary)
    root = harness.scope_root(binary=binary, home=ctx.home, state_root=ctx.state_root)
    spec = tmp_path / "spec.md"
    spec.write_text(harness.DEFAULT_SPEC, encoding="utf-8")
    req = _uuid()
    env = {**HUMAN_ENV, "AF_TEST_DISABLE": "guard,timer"}
    isolated = {**env, "AF_TEST_DISABLE": "sweep,guard,timer"}

    def run(args: list[str], opts=isolated) -> subprocess.CompletedProcess[str]:
        return harness.run_af_env(args, cwd=ctx.path, binary=binary, env=_merged_test_env(opts),
                                  home=ctx.home, state_root=ctx.state_root, timeout=15)

    try:
        start = run(["start", "--composition", harness.DEFAULT_COMPOSITION, "--spec", str(spec),
                     "--request-id", req], {**isolated, "AF_TEST_FAULT": "start.worktree:kill"})
        assert start.returncode in (-9, 137), (start.stdout, start.stderr)
        rid = json.loads(start.stdout.splitlines()[0])["run"]
        journal = ctx.common / "agent-flow" / "starts" / f"{rid}.json"
        assert journal.is_file()
        abort = run(["abort", "--request", req], {**isolated, "AF_TEST_FAULT": "abort.tombstoned:kill"})
        assert abort.returncode in (-9, 137), (abort.stdout, abort.stderr)
        assert journal.is_file()
        assert run(["hold", "--cancel"]).returncode == 0
        harness.cleanup_scope_root(root / f"start-{req}")
        harness.cleanup_scope_root(root)
        assert not root.exists()
        reconciled = run(["reconcile", "--all"], env)
        assert reconciled.returncode == 0, (reconciled.stdout, reconciled.stderr)
        assert not journal.exists()
        assert not list((ctx.state_root / "worktrees").rglob(f"int-{rid}"))
        clear = run(["hold", "--clear"])
        assert clear.returncode == 0, (clear.stdout, clear.stderr)
    finally:
        _cleanup_sroot(root)


@pytest.mark.parametrize(("stage", "error", "pending"), [
    ("reconcile", None, "reconcile"),
    ("publication", None, "control_durability"),
    ("publication", errno.EIO, "control_durability"),
])
def test_hold_fsync_interruption_hands_run_to_guard(
    tmp_path: Path, stage: str, error: int | None, pending: str,
) -> None:
    binary = harness.seam_af_bin()
    ctx, sroot, started, _ = _setup_scoped_run(tmp_path, binary=binary)
    rid = started.run_id
    assert rid
    runtime = ctx.common / "agent-flow"
    run_dir = runtime / "runs" / rid
    ledger = run_dir / "ledger.jsonl"
    intent = run_dir / "abort.intent"
    guard_lock = run_dir / "guard.lock"
    guard_pid = run_dir / "guard.pid"
    env = harness._build_env(
        _merged_test_env({**HUMAN_ENV, "AF_TEST_DISABLE": "sweep,timer,sup_watch"}),
        state_root=ctx.state_root, home=ctx.home,
    )
    try:
        assert not guard_lock.exists() and not intent.exists()
        before_ledger = ledger.read_bytes()
        before = time.monotonic()
        with watch_fsync([str(binary), "hold", "--cancel"], cwd=ctx.path, env=env) as (hold, syncs):
            control_ledger = runtime / "control.jsonl"
            while True:
                control_sync = syncs.wait_for(runtime)
                if control_ledger.is_file():
                    records = [json.loads(line) for line in control_ledger.read_text().splitlines()]
                    if any(r["type"] == "hold.set" for r in records):
                        break
                syncs.sync_directory(control_sync)
            assert [(r["payload"]["gen"], r["payload"]["mode"]) for r in records
                    if r["type"] == "hold.set"] == [(1, "cancel")]
            assert not intent.exists()
            interrupted = control_sync
            if stage == "reconcile":
                syncs.sync_directory(control_sync)
                interrupted = syncs.wait_for(run_dir)
                assert json.loads(intent.read_text())["cause"] == "hold"

            assert interrupted.tid != hold.pid and syncs.is_pending(interrupted)
            assert ledger.read_bytes() == before_ledger
            if error is not None:
                syncs.reply(interrupted.id, error)
            out, err = hold.communicate(timeout=max(0.0, before + 11.0 - time.monotonic()))
            elapsed = time.monotonic() - before
            assert elapsed < 11.0 and hold.returncode == 4, (elapsed, out, err)
            assert not syncs.is_pending(interrupted)
            body = json.loads(out)
            assert body["accepted"] is True and body["hold"] == "cancel" and body["gen"] == 1
            fault = next(item for item in body["pending"] if item["what"] == pending)
            if error is None:
                assert elapsed >= 9.5 and "deadline elapsed" in fault["why"], (elapsed, body)
            else:
                assert f"os error {error}" in fault["why"], body

            handoff_sync = syncs.wait_for(runtime)
            assert handoff_sync.tid != hold.pid
            assert not guard_lock.exists() and ledger.read_bytes() == before_ledger
            if stage == "publication":
                assert not intent.exists()
            syncs.sync_directory(handoff_sync)

            guard_registration = syncs.wait_for(run_dir)
            guard = json.loads(guard_pid.read_text())
            assert guard_registration.tid == guard["pid"] != hold.pid
            with guard_lock.open("rb") as lock, pytest.raises(BlockingIOError):
                fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
            assert ledger.read_bytes() == before_ledger
            syncs.reply(guard_registration.id)

            guard_intent = syncs.wait_for(run_dir)
            assert guard_intent.tid == guard["pid"]
            assert json.loads(intent.read_text())["cause"] == "hold"
            assert ledger.read_bytes() == before_ledger
            syncs.sync_directory(guard_intent)

            def aborted() -> tuple[bool, str]:
                request = syncs.receive(0.05)
                if request is not None:
                    syncs.reply(request.id)
                tail = harness.ledger_records(ctx.common, rid)[-1]
                return (tail["type"] == "run.aborted" and tail["payload"].get("cause") == "hold"
                        and not guard_pid.exists()), str(tail)

            harness.wait_until(aborted, timeout_s=20.0, interval_s=0.02)
    finally:
        _teardown_run(ctx, rid, binary=binary)
        _cleanup_sroot(sroot)


def test_same_mode_hold_retry_requires_control_durability(tmp_path: Path) -> None:
    binary = harness.seam_af_bin()
    ctx = harness.new_repo(tmp_path / "repo", binary=binary)
    runtime = ctx.common / "agent-flow"
    env = harness._build_env(
        _merged_test_env({**HUMAN_ENV, "AF_TEST_DISABLE": "sweep,guard,timer"}),
        state_root=ctx.state_root, home=ctx.home,
    )
    cmd = [str(binary), "hold", "--pause"]
    for error in (errno.EIO, errno.EIO, None):
        with watch_fsync(cmd, cwd=ctx.path, env=env) as (hold, syncs):
            control_sync = syncs.wait_for(runtime)
            ledger = runtime / "control.jsonl"
            while not ledger.is_file():
                syncs.sync_directory(control_sync)
                control_sync = syncs.wait_for(runtime)
            records = ledger.read_bytes()
            if error is None:
                syncs.sync_directory(control_sync)
            else:
                syncs.reply(control_sync.id, error)
            out, err = hold.communicate(timeout=5.0)
            body = json.loads(out)
            if error is None:
                assert hold.returncode == 0 and body == {"hold": "pause", "gen": 1, "already": True}, (out, err)
            else:
                assert hold.returncode == 4 and body["gen"] == 1 and body["accepted"] is True, (out, err)
                assert any(row["what"] == "control_durability" for row in body["pending"]), body
            assert ledger.read_bytes() == records
            assert [json.loads(line)["type"] for line in records.splitlines()] == ["control.created", "hold.set"]


def test_hold_clear_retry_requires_control_durability(tmp_path: Path) -> None:
    binary = harness.seam_af_bin()
    ctx = harness.new_repo(tmp_path / "repo", binary=binary)
    runtime = ctx.common / "agent-flow"
    ledger = runtime / "control.jsonl"
    opts = _merged_test_env({**HUMAN_ENV, "AF_TEST_DISABLE": "sweep,guard,timer"})
    paused = harness.run_af_env(
        ["hold", "--pause"], cwd=ctx.path, binary=binary, env=opts,
        home=ctx.home, state_root=ctx.state_root,
    )
    assert paused.returncode == 0, (paused.stdout, paused.stderr)
    env = harness._build_env(opts, state_root=ctx.state_root, home=ctx.home)
    cmd = [str(binary), "hold", "--clear"]
    for error in (errno.EIO, errno.EIO, None):
        with watch_fsync(cmd, cwd=ctx.path, env=env) as (clear, syncs):
            control_sync = syncs.wait_for(runtime)
            records = ledger.read_bytes()
            assert [json.loads(line)["type"] for line in records.splitlines()] == [
                "control.created", "hold.set", "hold.cleared",
            ]
            if error is None:
                syncs.sync_directory(control_sync)
            else:
                syncs.reply(control_sync.id, error)
            out, err = clear.communicate(timeout=5.0)
            if error is None:
                assert clear.returncode == 0 and json.loads(out) == {"cleared": True, "already": True}
            else:
                assert clear.returncode == 1 and "os error 5" in err, (out, err)
            assert ledger.read_bytes() == records


def test_durable_intent_ends_workers_before_aborted_marker_io(tmp_path: Path) -> None:
    af_bin = harness.seam_af_bin()
    ctx, sroot, started, _ = _setup_scoped_run(tmp_path, binary=af_bin)
    rid = started.run_id
    assert rid
    run_dir = ctx.common / "agent-flow" / "runs" / rid
    report = tmp_path / "worker.json"
    supervisor = tracer = None
    env = {**HUMAN_ENV, "AF_TEST_DISABLE": "sweep,guard,timer,sup_watch"}

    def run(args: list[str], fault: str | None = None) -> subprocess.CompletedProcess[str]:
        return harness.run_af_env(
            args, cwd=ctx.path, binary=af_bin, home=ctx.home, state_root=ctx.state_root,
            env=_merged_test_env({**env, "AF_TEST_FAULT": fault}),
            timeout=15.0,
        )

    try:
        supervisor = _spawn_worker(
            ctx, rid, binary=af_bin, worker_args=["--ignore-term", "--report", str(report)],
            status_file=tmp_path / "worker.status", extra_env=env,
        )
        _wait_worker_report(report, supervisor)
        scope_events = sroot / f"run-{rid}" / "cgroup.events"
        aborted = run(["abort", "--run", rid], "abort.intent_synced:kill")
        assert aborted.returncode in (-9, 137), (aborted.stdout, aborted.stderr)
        assert (run_dir / "abort.intent").is_file()
        assert "populated 1" in scope_events.read_text().splitlines()
        ledger = run_dir / "ledger.jsonl"
        before = ledger.read_bytes()
        trace = tmp_path / "marker.trace"
        strace = shutil.which("strace")
        assert strace is not None
        events_path = scope_events.resolve()
        marker_call = f'<{run_dir.resolve()}>, "aborted.json"'
        tracer = subprocess.Popen(
            [strace, "-f", "-b", "execve", "-y", "-o", str(trace), "-P", "aborted.json",
             "-P", str(events_path), "-e", "trace=openat,read", "-e", "inject=openat:error=EIO",
             str(af_bin), "reconcile", "--run", rid],
            cwd=ctx.path, env=harness._build_env(_merged_test_env(env), state_root=ctx.state_root, home=ctx.home),
            stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True,
        )
        out, err = tracer.communicate(timeout=15.0)
        calls = trace.read_text()
        lines = calls.splitlines()
        marker_indices = [i for i, line in enumerate(lines) if "openat(" in line and marker_call in line]
        assert marker_indices, calls
        first_marker = marker_indices[0]
        assert "EIO" in lines[first_marker] and "(INJECTED)" in lines[first_marker], calls
        assert any("read(" in line and f'<{events_path}>, "populated 0\\n' in line
                   for line in lines[:first_marker]), calls
        assert tracer.returncode == 4, (out, err, calls)
        body = json.loads(out)
        assert any(item["what"] == "ledger_unreadable" and item["why"].startswith("stat_aborted:")
                   for item in body["pending"]), body
        assert "populated 0" in scope_events.read_text().splitlines()
        assert ledger.read_bytes() == before
        recovered = run(["reconcile", "--run", rid])
        assert recovered.returncode == 0, (recovered.stdout, recovered.stderr)
        assert harness.ledger_records(ctx.common, rid)[-1]["type"] == "run.aborted"
    finally:
        _kill_proc(tracer)
        _kill_proc(supervisor)
        _teardown_run(ctx, rid, binary=af_bin)
        _cleanup_sroot(sroot)


def test_unscoped_hold_and_pause_keep_young_index_lock(tmp_path: Path) -> None:
    af_bin = harness.seam_af_bin()
    base = tmp_path / "unscoped"
    base.mkdir(parents=True, exist_ok=True)
    ctx = harness.new_repo(
        base / "repo",
        binary=af_bin,
        state_root=base / "state",
        home=base / "home",
    )
    started = harness.start_run(
        ctx,
        binary=af_bin,
        composition=harness.DEFAULT_COMPOSITION,
        env=_merged_test_env(HUMAN_ENV),
    )
    rid = started.run_id
    ws = started.ws_path
    assert rid and ws
    git_dir = Path(harness.run_git(ws, "rev-parse", "--git-dir").stdout.strip())
    if not git_dir.is_absolute():
        git_dir = (ws / git_dir).resolve()
    idx_lock = git_dir / "index.lock"
    try:
        idx_lock.write_text("young-unscoped-lock\n", encoding="utf-8")
        assert idx_lock.is_file()

        hold_res = harness.run_af_env(
            ["hold", "--pause"],
            cwd=ctx.path,
            binary=af_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env=_merged_test_env({**HUMAN_ENV, "AF_TEST_DISABLE": "sweep,guard,timer"}),
            timeout=15.0,
        )
        assert hold_res.returncode == 4, f"hold pause with young unscoped index.lock must be 4, got {hold_res.returncode} {hold_res.stdout} {hold_res.stderr}"
        assert idx_lock.is_file(), "unscoped hold must not delete young index.lock"
        hold_body = json.loads(hold_res.stdout.splitlines()[-1])
        assert any(
            isinstance(item, dict)
            and item.get("what") == "index_lock"
            and item.get("why") == "lock_too_young_unscoped"
            for item in hold_body.get("pending", [])
        ), f"hold pending={hold_body}"

        cl_res = harness.run_af_env(
            ["hold", "--clear"],
            cwd=ctx.path,
            binary=af_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env=_merged_test_env({**HUMAN_ENV, "AF_TEST_DISABLE": "sweep,guard,timer"}),
            timeout=10.0,
        )
        assert cl_res.returncode == 0

        pause_res = harness.run_af_env(
            ["pause", "--run", rid],
            cwd=ctx.path,
            binary=af_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env=_merged_test_env({**HUMAN_ENV, "AF_TEST_DISABLE": "sweep,guard,timer"}),
            timeout=15.0,
        )
        assert pause_res.returncode == 4, f"pause rc={pause_res.returncode} {pause_res.stdout} {pause_res.stderr}"
        assert idx_lock.is_file(), "unscoped pause must not delete young index.lock"
        pause_body = json.loads(pause_res.stdout.splitlines()[-1])
        assert any(
            isinstance(item, dict)
            and item.get("what") == "index_lock"
            and item.get("why") == "lock_too_young_unscoped"
            for item in pause_body.get("pending", [])
        ), f"pause pending={pause_body}"

        rec_res = harness.run_af_env(
            ["reconcile", "--run", rid],
            cwd=ctx.path,
            binary=af_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env=_merged_test_env({**HUMAN_ENV, "AF_TEST_DISABLE": "sweep,guard,timer"}),
            timeout=15.0,
        )
        assert rec_res.returncode == 4, f"reconcile rc={rec_res.returncode} {rec_res.stdout} {rec_res.stderr}"
        assert idx_lock.is_file(), "unscoped paused reconcile must not delete young index.lock"
        rec_body = json.loads(rec_res.stdout.splitlines()[-1])
        assert any(
            isinstance(item, dict)
            and item.get("what") == "index_lock"
            and item.get("why") == "lock_too_young_unscoped"
            for item in rec_body.get("pending", [])
        ), f"reconcile pending={rec_body}"
    finally:
        idx_lock.unlink(missing_ok=True)
        _teardown_run(ctx, rid, binary=af_bin)


@pytest.mark.parametrize("verb", ["pause", "resume", "hold"])
def test_repo_sweep_hands_over_with_unusable_tmpdir(tmp_path: Path, verb: str) -> None:
    binary = harness.seam_af_bin()
    ctx = harness.new_repo(tmp_path / "repo", binary=binary)
    runs = [
        harness.start_run(ctx, request_id=_uuid(), origin=f"card:sweep-{n}", binary=binary).run_id
        for n in range(2)
    ]
    assert all(runs)
    runs.sort()

    def run(args: list[str], env: dict[str, str]) -> subprocess.CompletedProcess[str]:
        return harness.run_af_env(
            args, cwd=ctx.path, binary=binary, home=ctx.home, state_root=ctx.state_root,
            env=_merged_test_env({**HUMAN_ENV, **env}),
        )

    crashed = run(["hold", "--cancel"], {
        "AF_TEST_DISABLE": "sweep,guard,timer",
        "AF_TEST_FAULT": "hold.recorded:kill",
    })
    assert crashed.returncode in (-9, 137), crashed.stderr
    args = ["hold", "--cancel"] if verb == "hold" else [verb, "--run", runs[1]]
    followup = run(args, {
        "AF_TEST_DISABLE": "timer",
        "AF_TEST_FAULT": "sweep.scan_budget_elapsed:fail",
        "TMPDIR": str(tmp_path / "missing-tmpdir"),
    })
    assert followup.returncode == (0 if verb == "hold" else 2), (followup.stdout, followup.stderr)

    def aborted() -> tuple[bool, str]:
        tails = [harness.ledger_records(ctx.common, rid)[-1] for rid in runs]
        return all(r["type"] == "run.aborted" and r["payload"]["cause"] == "hold" for r in tails), str(tails)

    harness.wait_until(aborted, timeout_s=20.0)


@pytest.mark.parametrize(("fault", "state", "code", "reason"), [
    ("review.before_launch", "hold", 2, "on_hold"),
    ("review.before_launch", "pause", 2, "is paused"),
    ("review.before_launch", "abort", 2, "pending abort intent"),
    ("review.collected", "hold", 2, "on_hold"),
    ("review.collected", "pause", 2, "is paused"),
])
def test_unscoped_review_rechecks_before_spawn_and_keeps_collected_costs(
    tmp_path: Path, fault: str, state: str, code: int, reason: str,
) -> None:
    binary = harness.seam_af_bin()
    rp, body = real_run(binary, tmp_path, total=None)
    rid = body["run"]
    assert not (rp.common / "agent-flow" / "runs" / rid / "scope.json").exists()
    rh.config(tmp_path, {"claude": {"usd": 0.9}, "codex": {"tokens": "1234"}})
    log = tmp_path / "fault.log"
    cont = harness.popen_af_env(
        ["continue", "--run", rid], cwd=rp.leader, binary=binary, home=rp.home,
        env={"AF_TEST_FAULT": f"{fault}:hang", "AF_TEST_FAULT_LOG": str(log)},
    )
    try:
        harness.wait_fault(log, fault, timeout=20.0)
        _wait_stopped(cont.pid)
        args = {
            "hold": ["hold", "--pause"],
            "pause": ["pause", "--run", rid],
            "abort": ["abort", "--run", rid],
        }[state]
        interrupt = "abort.intent_written" if state == "abort" else f"{state}.recorded"
        changed = sh.af(rp, *args, extra_env={
            **HUMAN_ENV,
            "AF_TEST_DISABLE": "sweep,guard,timer",
            "AF_TEST_FAULT": f"{interrupt}:kill",
        })
        assert changed.returncode in (-9, 137), (changed.stdout, changed.stderr)

        cont.send_signal(signal.SIGCONT)
        out, err = cont.communicate(timeout=20.0)
        assert cont.returncode == code and reason in err, (out, err)
        assert rh.reviews(rp, body) == []
        costs = [c for c in reviewer_costs(rp, body) if c["status"] == "observed"]
        if fault == "review.before_launch":
            assert rh.launches(rp) == []
            assert costs == []
        else:
            assert any(c.get("usd") == 0.9 for c in costs), costs
            assert any(c.get("total_tokens") == 1234 for c in costs), costs
    finally:
        _kill_proc(cont)


@pytest.mark.parametrize("state", ["hold", "pause"])
@pytest.mark.parametrize("budget", [None, 3.0])
def test_unscoped_review_retains_cost_after_reconcile_removes_owner(
    tmp_path: Path, state: str, budget: float | None,
) -> None:
    binary = harness.seam_af_bin()
    rp, body = real_run(binary, tmp_path, total=budget)
    rid = body["run"]
    assert not (rp.common / "agent-flow" / "runs" / rid / "scope.json").exists()
    rh.config(tmp_path, {"claude": {"usd": 0.9}, "codex": {"tokens": "1234"}})
    log = tmp_path / "fault.log"
    fault = "review.between_slots"
    cont = harness.popen_af_env(
        ["continue", "--run", rid], cwd=rp.leader, binary=binary, home=rp.home,
        env={"AF_TEST_FAULT": f"{fault}:hang", "AF_TEST_FAULT_LOG": str(log)},
    )
    try:
        harness.wait_fault(log, fault, timeout=20.0)
        _wait_stopped(cont.pid)
        owners = list((sh.state_root(rp) / "verify").glob(f"*/{rid}/review-job/ctl/owner"))
        assert len(owners) == 1
        assert len(rh.launches(rp)) == 1
        assert not any(c["status"] == "observed" for c in reviewer_costs(rp, body))

        args = ["hold", "--pause"] if state == "hold" else ["pause", "--run", rid]
        changed = sh.af(rp, *args, extra_env=HUMAN_ENV)
        assert changed.returncode == 0, (changed.stdout, changed.stderr)
        assert not owners[0].exists()
        assert rh.launches(rp) == []

        cont.send_signal(signal.SIGCONT)
        out, err = cont.communicate(timeout=20.0)
        reason = "on_hold" if state == "hold" else "is paused"
        assert cont.returncode == 2 and reason in err, (out, err)
        assert rh.launches(rp) == []
        assert rh.reviews(rp, body) == []
        costs = [c for c in reviewer_costs(rp, body) if c["status"] == "observed"]
        assert [c["usd"] for c in costs] == [0.9], costs
    finally:
        _kill_proc(cont)


def _child_alive_checked(pid: int | None, start: int | None) -> bool:
    if pid is None or start is None:
        return False
    if sys.platform == "linux":
        return _proc_start_time(pid) == start
    try:
        os.kill(pid, 0)
        return True
    except OSError:
        return False


@pytest.mark.parametrize("state", ["hold", "pause"])
@pytest.mark.parametrize("disable_kill", [False, True])
def test_unscoped_running_verify_stopped_and_pending_on_hold_pause(
    tmp_path: Path, state: str, disable_kill: bool,
) -> None:
    binary = harness.seam_af_bin()
    rp, body = vh.setup(
        binary,
        tmp_path,
        [vh.gate("slow", ["python3", "gate.py"], timeout_s=60)],
        files={"gate.py": "import os, pathlib, time\npathlib.Path(os.environ['TMPDIR'], 'gate.ready').write_text('ok')\ntime.sleep(30)\n"},
        judge_inputs=["gate.py"],
    )
    rid = body["run"]
    assert not (rp.common / "agent-flow" / "runs" / rid / "scope.json").exists()
    vh.work(rp, body, {"work.txt": "done\n"})
    cont = harness.popen_af_env(
        ["continue", "--run", rid],
        cwd=rp.leader,
        binary=binary,
        home=rp.home,
        state_root=sh.state_root(rp),
        env=_merged_test_env({}),
    )
    child_pid: int | None = None
    child_start: int | None = None
    try:
        def _verify_started() -> tuple[bool, str]:
            if cont.poll() is not None:
                return True, f"cont exited early rc={cont.returncode}"
            ready = list((sh.state_root(rp) / "verify").glob(f"*/{rid}/**/gate.ready"))
            files = list((sh.state_root(rp) / "verify").glob(f"*/{rid}/*/ctl/verify-*"))
            if not ready or not files:
                return False, f"waiting for gate.ready & ctl/verify-* ({ready=}, {files=})"
            return True, str(files)

        harness.wait_until(_verify_started, timeout_s=20.0)
        assert cont.poll() is None, cont.communicate(timeout=5.0)
        vfiles = list((sh.state_root(rp) / "verify").glob(f"*/{rid}/*/ctl/verify-*"))
        assert len(vfiles) == 1, vfiles
        pid_s, start_s = vfiles[0].read_text(encoding="utf-8").strip().split(":", 1)
        child_pid, child_start = int(pid_s), int(start_s)
        assert _child_alive_checked(child_pid, child_start)

        args = ["hold", "--pause"] if state == "hold" else ["pause", "--run", rid]
        env = dict(HUMAN_ENV)
        if disable_kill:
            env["AF_TEST_DISABLE"] = "cgroup_kill"
        res = sh.af(rp, *args, extra_env=_merged_test_env(env))
        if disable_kill:
            assert res.returncode == 4, (res.stdout, res.stderr)
            pending = json.loads(res.stdout.splitlines()[-1]).get("pending", [])
            assert any(
                isinstance(item, dict) and item.get("what") == "verify_dir"
                for item in pending
            ), pending
            assert vfiles[0].is_file()
            assert _child_alive_checked(child_pid, child_start)
            follow = sh.af(rp, "reconcile", "--run", rid, extra_env=_merged_test_env(HUMAN_ENV))
            assert follow.returncode == 0, (follow.stdout, follow.stderr)
        else:
            assert res.returncode == 0, (res.stdout, res.stderr)

        assert not list((sh.state_root(rp) / "verify").glob(f"*/{rid}"))
        out, err = cont.communicate(timeout=20.0)
        reason = "on_hold" if state == "hold" else "is paused"
        assert cont.returncode == 2 and reason in err, (out, err)
        assert not _child_alive_checked(child_pid, child_start)
        assert vh.results(rp, body) == []
    finally:
        _safe_kill_pid(child_pid, child_start)
        _kill_proc(cont)


def test_hold_first_pass_fault_after_step2(tmp_path: Path) -> None:
    af_bin = harness.seam_af_bin()
    ctx = harness.new_repo(tmp_path / "repo-kill", binary=af_bin)
    rid = harness.start_run(ctx, binary=af_bin).run_id
    log = tmp_path / "fault-kill.log"
    crashed = harness.run_af_env(
        ["hold", "--cancel"],
        cwd=ctx.path,
        binary=af_bin,
        home=ctx.home,
        state_root=ctx.state_root,
        env=_merged_test_env(
            {
                **HUMAN_ENV,
                "AF_TEST_DISABLE": "guard,timer",
                "AF_TEST_FAULT": "hold.first_pass:kill",
                "AF_TEST_FAULT_LOG": str(log),
            }
        ),
        timeout=15.0,
    )
    assert crashed.returncode in (-9, 137), (crashed.stdout, crashed.stderr)
    points = [line.split()[0] for line in log.read_text(encoding="utf-8").splitlines() if line.strip()]
    assert "hold.recorded" in points and "hold.first_pass" in points, points
    assert (ctx.common / "agent-flow" / "runs" / rid / "abort.intent").exists()

    ctx2 = harness.new_repo(tmp_path / "repo-fail", binary=af_bin)
    _ = harness.start_run(ctx2, binary=af_bin).run_id
    log2 = tmp_path / "fault-fail.log"
    failed = harness.run_af_env(
        ["hold", "--pause"],
        cwd=ctx2.path,
        binary=af_bin,
        home=ctx2.home,
        state_root=ctx2.state_root,
        env=_merged_test_env(
            {
                **HUMAN_ENV,
                "AF_TEST_FAULT": "hold.first_pass:fail",
                "AF_TEST_FAULT_LOG": str(log2),
            }
        ),
        timeout=15.0,
    )
    assert failed.returncode == 1 and "hold.first_pass" in failed.stderr, (failed.stdout, failed.stderr)
    cleared = harness.run_af_env(
        ["hold", "--clear"],
        cwd=ctx2.path,
        binary=af_bin,
        home=ctx2.home,
        state_root=ctx2.state_root,
        env=_merged_test_env(HUMAN_ENV),
        timeout=10.0,
    )
    assert cleared.returncode == 0, (cleared.stdout, cleared.stderr)
