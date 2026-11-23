from __future__ import annotations

import fcntl
import json
import os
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
from test_budget_admission import real_run, reviewer_costs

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


def test_hold_reconciliation_deadline_hands_run_to_guard(tmp_path: Path) -> None:
    af_bin = harness.seam_af_bin()
    ctx, sroot, started, _ = _setup_scoped_run(tmp_path, binary=af_bin)
    rid = started.run_id
    assert rid
    log = tmp_path / "hold-deadline.log"
    hold = None
    try:
        with (ctx.common / "agent-flow" / "control.lock").open("rb") as admission:
            fcntl.flock(admission, fcntl.LOCK_EX)
            before = time.monotonic()
            hold = harness.popen_af_env(
                ["hold", "--cancel"], cwd=ctx.path, binary=af_bin, home=ctx.home, state_root=ctx.state_root,
                env=_merged_test_env({
                    **HUMAN_ENV, "AF_TEST_DISABLE": "sweep,timer,lock_evidence",
                    "AF_TEST_FAULT": "hold.reconcile_delay:fail", "AF_TEST_FAULT_LOG": str(log),
                }),
            )
            time.sleep(2.0)
            assert hold.poll() is None
        out, err = hold.communicate(timeout=10.0)
        elapsed = time.monotonic() - before
        assert elapsed < 11.0, (elapsed, out, err)
        assert hold.returncode == 4, (out, err)
        assert json.loads(out)["accepted"] is True
        harness.wait_fault(log, "hold.reconcile_delay")

        def aborted() -> tuple[bool, str]:
            records = harness.ledger_records(ctx.common, rid)
            payload = records[-1]["payload"]
            return records[-1]["type"] == "run.aborted" and payload.get("cause") == "hold", str(records[-1])

        harness.wait_until(aborted, timeout_s=20.0, interval_s=0.1)
    finally:
        _kill_proc(hold)
        _teardown_run(ctx, rid, binary=af_bin)
        _cleanup_sroot(sroot)


def test_durable_intent_ends_workers_before_aborted_marker_io(tmp_path: Path) -> None:
    af_bin = harness.seam_af_bin()
    ctx, sroot, started, _ = _setup_scoped_run(tmp_path, binary=af_bin)
    rid = started.run_id
    assert rid
    run_dir = ctx.common / "agent-flow" / "runs" / rid
    report = tmp_path / "worker.json"
    supervisor = None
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
        rec = run(["reconcile", "--run", rid], "reconcile.aborted_marker_io:fail")
        assert rec.returncode == 4 and "ledger_unreadable" in rec.stdout, (rec.stdout, rec.stderr)
        assert "populated 0" in scope_events.read_text().splitlines()
        assert ledger.read_bytes() == before
        recovered = run(["reconcile", "--run", rid])
        assert recovered.returncode == 0, (recovered.stdout, recovered.stderr)
        assert harness.ledger_records(ctx.common, rid)[-1]["type"] == "run.aborted"
    finally:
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
        assert pause_res.returncode == 0, f"pause rc={pause_res.returncode} {pause_res.stderr}"
        assert idx_lock.is_file(), "unscoped pause must not delete young index.lock"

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
