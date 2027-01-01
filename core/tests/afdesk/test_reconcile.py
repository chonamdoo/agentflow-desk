"""K5 acceptance tests: `af reconcile`, recovery actors, 3-condition `index.lock`,
stale files, OS timer (full 36-char UUID), and verb-entry sweep.

Covers all 24 tests in SPEC/M0.md §4 K5 (L298–321) and CONTRACTS.md §3.6, §3.10,
§6.1–§6.3, §6.5–§6.6. Strictly P6 pure (zero direct writes to ledger/intent/cgroup)
and zero skip/xfail.
"""

from __future__ import annotations

import fcntl
import json
import os
import shutil
import signal
import subprocess
import sys
import time
from pathlib import Path

import pytest

sys.path.insert(0, str(Path(__file__).resolve().parent))
import harness
import session_driver

FAKE_WORKER = Path(__file__).resolve().parent / "fake_worker.py"
DEFAULT_TASK = "t1"


def _pid_alive(pid: int) -> bool:
    try:
        os.kill(pid, 0)
    except OSError:
        return False
    st = harness._proc_state(pid)
    return st is not None and st not in ("Z", "X", "x")


def _wait_stopped(pid: int, timeout_s: float = 15.0) -> None:
    def _pred() -> tuple[bool, str]:
        st = harness._proc_state(pid)
        if st in ("T", "t"):
            return True, "ok"
        return False, f"pid {pid} state={st!r}"

    harness.wait_until(_pred, timeout_s=timeout_s, interval_s=0.02)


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


def _kill_proc(proc: subprocess.Popen | None) -> None:
    if proc is None or proc.poll() is not None:
        return
    try:
        os.kill(proc.pid, signal.SIGCONT)
    except OSError:
        pass
    if proc.poll() is None:
        try:
            proc.kill()
        except OSError:
            pass
    try:
        proc.wait(timeout=5)
    except Exception:
        pass


def _read_cgroup_populated(path: Path) -> int:
    events = (path / "cgroup.events").read_text(encoding="utf-8")
    for line in events.splitlines():
        parts = line.split()
        if len(parts) == 2 and parts[0] == "populated":
            return int(parts[1])
    raise AssertionError(f"populated line missing in {path / 'cgroup.events'}: {events!r}")


def _read_cgroup_freeze(path: Path) -> int | None:
    try:
        return int((path / "cgroup.freeze").read_text().strip())
    except OSError:
        return None


def _systemctl_is_running() -> bool:
    env = dict(os.environ)
    if not env.get("XDG_RUNTIME_DIR"):
        env["XDG_RUNTIME_DIR"] = f"/run/user/{os.getuid()}"
    unit = f"afdesk-probe-{os.getpid()}"
    for cand in ("/usr/bin/systemd-run", "/bin/systemd-run"):
        if os.access(cand, os.X_OK):
            r = subprocess.run(
                [cand, "--user", "--quiet", "--collect", "--on-active=60", "--unit", unit, "--", "/bin/true"],
                capture_output=True,
                text=True,
                env=env,
                timeout=10,
            )
            for sc in ("/usr/bin/systemctl", "/bin/systemctl"):
                if os.access(sc, os.X_OK):
                    subprocess.run([sc, "--user", "stop", f"{unit}.timer"], capture_output=True, env=env, timeout=5)
                    break
            return r.returncode == 0
    return False


def _stop_timer_unit(run_id: str) -> None:
    unit = f"afdesk-reconcile-{run_id}"
    for cand in ("/usr/bin/systemctl", "/bin/systemctl"):
        if os.access(cand, os.X_OK):
            subprocess.run(
                [cand, "--user", "stop", f"{unit}.timer", f"{unit}.service"],
                capture_output=True,
                timeout=5,
            )
            subprocess.run(
                [cand, "--user", "reset-failed", f"{unit}.timer", f"{unit}.service"],
                capture_output=True,
                timeout=5,
            )
            break


def _is_timer_active(unit_name: str) -> bool:
    timer_name = unit_name if unit_name.endswith(".timer") else f"{unit_name}.timer"
    for cand in ("/usr/bin/systemctl", "/bin/systemctl"):
        if os.access(cand, os.X_OK):
            r = subprocess.run(
                [cand, "--user", "is-active", "--quiet", timer_name],
                capture_output=True,
                timeout=5,
            )
            return r.returncode == 0
    return False


def _merged_test_env(
    overrides: dict[str, str | None] | None = None,
) -> dict[str, str | None]:
    """Like harness.inherited_test_env, but merges comma-separated AF_TEST_DISABLE flags
    so outer D2F AF_TEST_DISABLE env vars are never clobbered by per-step test disables."""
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


def _setup_scoped_run(
    tmp_path: Path,
    *,
    binary: Path,
    subdir: str = "case",
    install_args: tuple[str, ...] = ("--ci",),
    extra_start_args: tuple[str, ...] = (),
) -> tuple[harness.RepoContext, Path, harness.RunResult]:
    base = tmp_path / subdir
    base.mkdir(parents=True, exist_ok=True)
    ctx = harness.new_repo(
        base / "repo",
        binary=binary,
        state_root=base / "state",
        home=base / "home",
        install_args=install_args,
    )
    sroot = harness.scope_root(home=ctx.home, state_root=ctx.state_root, binary=binary)
    started = harness.start_run(ctx, binary=binary, extra_args=extra_start_args)
    return ctx, sroot, started


def _advance_to_attempt(
    ctx: harness.RepoContext, run_id: str, binary: Path
) -> tuple[str, int]:
    """Drive run from start through spec + plan until `attempt.reserved` exists."""
    recs = harness.ledger_records(ctx.common, run_id)
    for rec in reversed(recs):
        if rec["type"] == "attempt.reserved":
            return rec["payload"]["task"], int(rec["payload"]["attempt"])

    ws_path = None
    for rec in recs:
        if rec["type"] == "worktree.created":
            ws_path = Path(rec["payload"]["path"])
    assert ws_path is not None
    spec_rel = ".agent-flow/spec.md"
    if (ws_path / spec_rel).is_file():
        harness.run_git(ws_path, "add", "-f", "--", spec_rel)
        harness.run_git(
            ws_path, "-c", "user.name=w", "-c", "user.email=w@e", "commit", "-q", "-m", "spec"
        )
    r1 = harness.run_af_env(
        ["continue", "--run", run_id],
        cwd=ctx.path,
        binary=binary,
        home=ctx.home,
        state_root=ctx.state_root,
    )
    assert r1.returncode == 0, r1.stdout + r1.stderr

    plan_file = ctx.path.parent / f"plan-{run_id[:8]}.json"
    plan_file.write_text(
        json.dumps(
            {
                "schema": 1,
                "spec_rev": 1,
                "tasks": [
                    {
                        "task_id": DEFAULT_TASK,
                        "title": "work",
                        "criteria": ["S1"],
                        "write_scope": ["**"],
                    }
                ],
            }
        ),
        encoding="utf-8",
    )
    r2 = harness.run_af_env(
        ["plan", "submit", str(plan_file), "--run", run_id],
        cwd=ctx.path,
        binary=binary,
        home=ctx.home,
        state_root=ctx.state_root,
    )
    assert r2.returncode == 0, r2.stdout + r2.stderr
    r3 = harness.run_af_env(
        ["continue", "--run", run_id],
        cwd=ctx.path,
        binary=binary,
        home=ctx.home,
        state_root=ctx.state_root,
    )
    assert r3.returncode == 0, r3.stdout + r3.stderr
    recs = harness.ledger_records(ctx.common, run_id)
    for rec in reversed(recs):
        if rec["type"] == "attempt.reserved":
            return rec["payload"]["task"], int(rec["payload"]["attempt"])
    raise AssertionError(f"no attempt.reserved found for {run_id}")


def _spawn_worker(
    ctx: harness.RepoContext,
    run_id: str,
    task: str,
    attempt: int,
    *,
    binary: Path,
    worker_args: list[str],
    status_file: Path,
    extra_env: dict[str, str] | None = None,
    cwd: Path | None = None,
) -> subprocess.Popen[str]:
    argv = [
        "scope",
        "exec",
        "--run",
        run_id,
        "--role",
        "worker",
        "--task",
        task,
        "--attempt",
        str(attempt),
        "--status-file",
        str(status_file),
        "--",
        sys.executable,
        str(FAKE_WORKER),
        *worker_args,
    ]
    return harness.popen_af_env(
        argv,
        cwd=cwd if cwd is not None else ctx.path,
        binary=binary,
        home=ctx.home,
        state_root=ctx.state_root,
        env=_merged_test_env(extra_env or {}),
    )


def _wait_worker_report(report_path: Path, proc: subprocess.Popen[str], timeout_s: float = 15.0) -> dict:
    data: dict = {}

    def _pred() -> tuple[bool, str]:
        if report_path.is_file():
            raw = report_path.read_text(encoding="utf-8").strip()
            if raw:
                try:
                    data.update(json.loads(raw))
                    return True, "ok"
                except json.JSONDecodeError:
                    pass
        if proc.poll() is not None:
            out, err = proc.communicate()
            return False, f"worker supervisor exited early rc={proc.returncode} out={out} err={err}"
        return False, f"waiting for {report_path}"

    harness.wait_until(_pred, timeout_s=timeout_s)
    return data


def _assert_p1_to_p3(
    binary: Path,
    ctx: harness.RepoContext,
    sroot: Path,
    run_id: str,
    ws_path: Path,
    pids: list[int],
    *,
    index_lock: Path | None = None,
    index_lock_existed: bool = False,
) -> None:
    scope_dir = sroot / f"run-{run_id}"
    ok1a, why1a = harness.p1a_members_dead(pids, scope_dir)
    assert ok1a, why1a
    ok1b, why1b = harness.p1b_scope_and_cwd_clear(sroot, run_id, ws_path)
    assert ok1b, why1b
    ok2, why2 = harness.p2_no_residue(
        ctx.common,
        ctx.state_root,
        run_id,
        leader=ctx.path,
        index_lock=index_lock,
        index_lock_existed=index_lock_existed,
    )
    assert ok2, why2
    ok3, why3 = harness.p3_ledger_aborted(
        binary,
        ctx.path,
        ctx.common,
        run_id,
        state_root=ctx.state_root,
        home=ctx.home,
    )
    assert ok3, why3


def _wait_p1_to_p3(
    binary: Path,
    ctx: harness.RepoContext,
    sroot: Path,
    run_id: str,
    ws_path: Path,
    pids: list[int],
    *,
    timeout_s: float = 30.0,
) -> None:
    scope_dir = sroot / f"run-{run_id}"

    def _pred() -> tuple[bool, str]:
        ok1a, why1a = harness.p1a_members_dead(pids, scope_dir)
        if not ok1a:
            return False, f"P1a: {why1a}"
        ok1b, why1b = harness.p1b_scope_and_cwd_clear(sroot, run_id, ws_path)
        if not ok1b:
            return False, f"P1b: {why1b}"
        ok2, why2 = harness.p2_no_residue(ctx.common, ctx.state_root, run_id, leader=ctx.path)
        if not ok2:
            return False, f"P2: {why2}"
        ok3, why3 = harness.p3_ledger_aborted(
            binary, ctx.path, ctx.common, run_id, state_root=ctx.state_root, home=ctx.home
        )
        if not ok3:
            return False, f"P3: {why3}"
        return True, "ok"

    harness.wait_until(_pred, timeout_s=timeout_s, interval_s=0.1)


def _board_run_row(
    binary: Path, ctx: harness.RepoContext, run_id: str, extra_env: dict[str, str] | None = None
) -> dict:
    res = harness.run_af_env(
        ["status", "--board"],
        cwd=ctx.path,
        binary=binary,
        home=ctx.home,
        state_root=ctx.state_root,
        env=_merged_test_env(extra_env or {}),
    )
    assert res.returncode == 0, res.stdout + res.stderr
    board = json.loads(res.stdout)
    for row in board.get("runs", []):
        if row.get("run") == run_id:
            return row
    raise AssertionError(f"run {run_id} not in board: {board}")


def _make_git_named_holder(tmp_path: Path, name: str = "git-hold") -> Path:
    """Create a symlink named `git-*` pointing to Python so `/proc/<pid>/comm` starts with `git`."""
    link = tmp_path / name
    if not link.exists():
        link.symlink_to(sys.executable)
    return link


def _setup_fixture_scoped_run(
    tmp_path: Path, *, binary: Path, subdir: str
) -> tuple[harness.RepoContext, Path, harness.RunResult]:
    base = tmp_path / subdir
    base.mkdir(parents=True, exist_ok=True)
    fixtures = harness.write_fixture_reviewers(base / "fixture-bin", {})
    ctx = harness.new_repo(
        base / "repo",
        files={
            "gate.py": harness.PASS_GATE_SCRIPT,
            ".agent-flow/profiles/fixture.yaml": harness.FIXTURE_PROFILE_YAML,
        },
        binary=binary,
        state_root=base / "state",
        home=base / "home",
        install_args=(
            "--ci",
            "--toolchain",
            f"claude={fixtures['claude']}",
            "--toolchain",
            f"codex={fixtures['codex']}",
        ),
    )
    sroot = harness.scope_root(home=ctx.home, state_root=ctx.state_root, binary=binary)
    started = harness.start_run(
        ctx,
        composition="core-stage1",
        profile="fixture",
        spec_text=harness.DEFAULT_SPEC,
        binary=binary,
    )
    return ctx, sroot, started


def _drive_run_to_done(ctx: harness.RepoContext, run_id: str, binary: Path) -> None:
    """Drive a run cleanly to `run.done` via `session_driver.drive_session`."""
    session_driver.drive_session(
        ctx.path,
        run_id=run_id,
        af_bin=binary,
        home=ctx.home,
        state_root=ctx.state_root,
    )


# ---------------------------------------------------------------------------
# 1. test_reconcile_aborted_converges
# ---------------------------------------------------------------------------
def test_reconcile_aborted_converges(tmp_path: Path) -> None:
    seam_bin = harness.seam_af_bin()
    ctx, sroot, started = _setup_scoped_run(tmp_path, binary=seam_bin, subdir="aborted_conv")
    task, att = _advance_to_attempt(ctx, started.run_id, seam_bin)
    report = tmp_path / "aborted_conv" / "worker.json"
    status_file = tmp_path / "aborted_conv" / "status.jsonl"
    wproc = _spawn_worker(
        ctx,
        started.run_id,
        task,
        att,
        binary=seam_bin,
        worker_args=["--report", str(report)],
        status_file=status_file,
        extra_env={"AF_TEST_DISABLE": "sup_watch"},
    )
    try:
        winfo = _wait_worker_report(report, wproc)
        wpid = int(winfo["pid"])

        ab = harness.run_af_env(
            ["abort", "--run", started.run_id],
            cwd=ctx.path,
            binary=seam_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env=_merged_test_env(
                {
                    "AF_TEST_FAULT": "abort.recorded:kill",
                    "AF_TEST_DISABLE": "guard,sup_watch,timer,sweep",
                }
            ),
        )
        assert ab.returncode != 0, ab.stdout + ab.stderr

        rec = harness.run_af_env(
            ["reconcile", "--run", started.run_id],
            cwd=ctx.path,
            binary=seam_bin,
            home=ctx.home,
            state_root=ctx.state_root,
        )
        assert rec.returncode == 0, rec.stdout + rec.stderr
        body = json.loads(rec.stdout)
        assert body["run"] == started.run_id
        assert body["desired"] == "aborted"
        assert body["converged"] is True
        assert body["pending"] == []

        wproc.wait(timeout=10)
        _assert_p1_to_p3(seam_bin, ctx, sroot, started.run_id, Path(started.ws_path), [wpid])
    finally:
        _kill_proc(wproc)
        _stop_timer_unit(started.run_id)
        harness.cleanup_scope_root(sroot)


# ---------------------------------------------------------------------------
# 2. test_reconcile_is_idempotent
# ---------------------------------------------------------------------------
def test_reconcile_is_idempotent(tmp_path: Path) -> None:
    seam_bin = harness.seam_af_bin()
    ctx, sroot, started = _setup_scoped_run(tmp_path, binary=seam_bin, subdir="idempotent")
    try:
        ab = harness.run_af_env(
            ["abort", "--run", started.run_id],
            cwd=ctx.path,
            binary=seam_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env=_merged_test_env(
                {
                    "AF_TEST_FAULT": "abort.intent_written:kill",
                    "AF_TEST_DISABLE": "guard,sup_watch,timer,sweep",
                }
            ),
        )
        assert ab.returncode != 0

        r1 = harness.run_af_env(
            ["reconcile", "--run", started.run_id],
            cwd=ctx.path,
            binary=seam_bin,
            home=ctx.home,
            state_root=ctx.state_root,
        )
        assert r1.returncode == 0, r1.stdout + r1.stderr
        b1 = json.loads(r1.stdout)
        assert b1["converged"] is True and b1["pending"] == []
        assert len(b1["done"]) > 0, f"expected work on first reconcile, got {b1}"

        for i in (2, 3):
            ri = harness.run_af_env(
                ["reconcile", "--run", started.run_id],
                cwd=ctx.path,
                binary=seam_bin,
                home=ctx.home,
                state_root=ctx.state_root,
            )
            assert ri.returncode == 0, ri.stdout + ri.stderr
            bi = json.loads(ri.stdout)
            assert bi["converged"] is True and bi["pending"] == [], bi
            assert bi["done"] == [], f"reconcile call #{i} must be a no-op, got {bi}"
    finally:
        _stop_timer_unit(started.run_id)
        harness.cleanup_scope_root(sroot)


# ---------------------------------------------------------------------------
# 3. test_promotion_freezes_first
# ---------------------------------------------------------------------------
def test_promotion_freezes_first(tmp_path: Path) -> None:
    seam_bin = harness.seam_af_bin()
    ctx, sroot, started = _setup_scoped_run(tmp_path, binary=seam_bin, subdir="freeze_first")
    task, att = _advance_to_attempt(ctx, started.run_id, seam_bin)
    report = tmp_path / "freeze_first" / "worker.json"
    fork_log = tmp_path / "freeze_first" / "forks.log"
    fault_log = tmp_path / "freeze_first" / "fault.log"
    status_file = tmp_path / "freeze_first" / "status.jsonl"

    wproc = _spawn_worker(
        ctx,
        started.run_id,
        task,
        att,
        binary=seam_bin,
        worker_args=["--fork-loop", "--fork-log", str(fork_log), "--report", str(report)],
        status_file=status_file,
        extra_env={"AF_TEST_DISABLE": "sup_watch"},
    )
    try:
        _wait_worker_report(report, wproc)
        harness.wait_until(
            lambda: (fork_log.is_file() and len(fork_log.read_text().splitlines()) >= 3, "waiting for fork log"),
            timeout_s=15.0,
        )

        # Publish intent only and die before killing members.
        ab = harness.run_af_env(
            ["abort", "--run", started.run_id],
            cwd=ctx.path,
            binary=seam_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env=_merged_test_env(
                {
                    "AF_TEST_FAULT": "abort.intent_written:kill",
                    "AF_TEST_DISABLE": "guard,sup_watch,timer,pre_record_kill",
                }
            ),
        )
        assert ab.returncode != 0

        # Reconcile with pre_record_kill disabled so promotion encounters live members and freezes first.
        rec = harness.run_af_env(
            ["reconcile", "--run", started.run_id],
            cwd=ctx.path,
            binary=seam_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env=_merged_test_env(
                {
                    "AF_TEST_DISABLE": "guard,sup_watch,timer,pre_record_kill",
                    "AF_TEST_FAULT_LOG": str(fault_log),
                }
            ),
        )
        assert rec.returncode == 0, rec.stdout + rec.stderr
        wproc.wait(timeout=10)

        freeze_hit = harness.wait_fault(fault_log, "freeze.confirmed", timeout=5.0)
        promoted_hit = harness.wait_fault(fault_log, "reconcile.promoted", timeout=5.0)
        assert freeze_hit.monotonic_ns < promoted_hit.monotonic_ns, (
            f"freeze.confirmed ({freeze_hit.monotonic_ns}) must precede reconcile.promoted ({promoted_hit.monotonic_ns})"
        )
        ok7, why7 = harness.p7_no_fork_after_recorded(
            fork_log, fault_log, target_points=("reconcile.promoted",)
        )
        assert ok7, why7
    finally:
        _kill_proc(wproc)
        _stop_timer_unit(started.run_id)
        harness.cleanup_scope_root(sroot)


# ---------------------------------------------------------------------------
# 4. test_no_rmdir_before_promotion
# ---------------------------------------------------------------------------
def test_no_rmdir_before_promotion(tmp_path: Path) -> None:
    seam_bin = harness.seam_af_bin()
    ctx, sroot, started = _setup_scoped_run(tmp_path, binary=seam_bin, subdir="no_rmdir")
    task, att = _advance_to_attempt(ctx, started.run_id, seam_bin)
    fault_log = tmp_path / "no_rmdir" / "fault.log"
    report = tmp_path / "no_rmdir" / "worker.json"
    status_file = tmp_path / "no_rmdir" / "status.jsonl"
    wproc = _spawn_worker(
        ctx,
        started.run_id,
        task,
        att,
        binary=seam_bin,
        worker_args=["--ignore-term", "--report", str(report)],
        status_file=status_file,
        extra_env={"AF_TEST_DISABLE": "sup_watch"},
    )
    holder: subprocess.Popen[str] | None = None
    try:
        _wait_worker_report(report, wproc)
        # Hold run.lock outside scope and pause via continue.locked:hang.
        holder = harness.popen_af_env(
            ["continue", "--run", started.run_id],
            cwd=ctx.path,
            binary=seam_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env=_merged_test_env(
                {
                    "AF_TEST_FAULT": "continue.locked:hang",
                    "AF_TEST_FAULT_LOG": str(fault_log),
                }
            ),
        )
        harness.wait_fault(fault_log, "continue.locked", timeout=15.0)
        _wait_stopped(holder.pid)

        # Publish intent only while holder holds run.lock.
        ab = harness.run_af_env(
            ["abort", "--run", started.run_id],
            cwd=ctx.path,
            binary=seam_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env=_merged_test_env(
                {
                    "AF_TEST_FAULT": "abort.intent_written:kill",
                    "AF_TEST_DISABLE": "guard,sup_watch,timer,sweep",
                }
            ),
        )
        assert ab.returncode != 0

        # Reconcile with lock_evidence disabled (cannot kill holder) -> exit 4, lock_holder pending,
        # bounded by `--timeout 2`, scope dir remains, cgroup.freeze == 1, members == 0!
        t0 = time.monotonic()
        rec = harness.run_af_env(
            ["reconcile", "--run", started.run_id, "--timeout", "2"],
            cwd=ctx.path,
            binary=seam_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env=_merged_test_env({"AF_TEST_DISABLE": "lock_evidence,guard,timer,sweep"}),
        )
        elapsed = time.monotonic() - t0
        assert rec.returncode == 4, rec.stdout + rec.stderr
        assert elapsed < 4.5, f"--timeout 2 took too long: {elapsed:.2f}s"
        body = json.loads(rec.stdout)
        assert body["converged"] is False
        assert any(p.get("what") == "lock_holder" for p in body["pending"]), body

        scope_dir = sroot / f"run-{started.run_id}"
        assert scope_dir.is_dir(), f"scope dir must remain before promotion: {scope_dir}"
        assert _read_cgroup_freeze(scope_dir) == 1, (
            f"expected cgroup.freeze == 1, got {_read_cgroup_freeze(scope_dir)}"
        )
        assert _read_cgroup_populated(scope_dir) == 0, f"expected populated=0 in {scope_dir}"
    finally:
        _kill_proc(holder)
        _kill_proc(wproc)
        harness.run_af_env(
            ["reconcile", "--run", started.run_id],
            cwd=ctx.path,
            binary=seam_bin,
            home=ctx.home,
            state_root=ctx.state_root,
        )
        _stop_timer_unit(started.run_id)
        harness.cleanup_scope_root(sroot)


# ---------------------------------------------------------------------------
# 5. test_index_lock_removed_when_scope_empty
# ---------------------------------------------------------------------------
def test_index_lock_removed_when_scope_empty(tmp_path: Path) -> None:
    af_bin = harness.default_af_bin()
    ctx, sroot, started = _setup_scoped_run(tmp_path, binary=af_bin, subdir="idx_empty")
    task, att = _advance_to_attempt(ctx, started.run_id, af_bin)
    ws = Path(started.ws_path)
    git_dir = Path(harness.run_git(ws, "rev-parse", "--git-dir").stdout.strip())
    if not git_dir.is_absolute():
        git_dir = (ws / git_dir).resolve()
    idx_lock = git_dir / "index.lock"

    report = tmp_path / "idx_empty" / "worker.json"
    status_file = tmp_path / "idx_empty" / "status.jsonl"
    wproc = _spawn_worker(
        ctx,
        started.run_id,
        task,
        att,
        binary=af_bin,
        worker_args=["--hold-index-lock", "--exit-after", "0.5", "--report", str(report)],
        status_file=status_file,
        cwd=ws,
    )
    try:
        winfo = _wait_worker_report(report, wproc)
        wpid = int(winfo["pid"])
        wproc.wait(timeout=15)
        assert idx_lock.is_file(), f"expected worker to leave {idx_lock}"

        # Abort immediately (well under default 600s stale_lock_min_age_s): Grade A empty scope removes it!
        t0 = time.monotonic()
        ab = harness.run_af_env(
            ["abort", "--run", started.run_id],
            cwd=ctx.path,
            binary=af_bin,
            home=ctx.home,
            state_root=ctx.state_root,
        )
        assert ab.returncode == 0, ab.stdout + ab.stderr
        assert time.monotonic() - t0 <= 30.0
        _assert_p1_to_p3(
            af_bin,
            ctx,
            sroot,
            started.run_id,
            ws,
            [wpid],
            index_lock=idx_lock,
            index_lock_existed=True,
        )
    finally:
        _kill_proc(wproc)
        _stop_timer_unit(started.run_id)
        harness.cleanup_scope_root(sroot)


# ---------------------------------------------------------------------------
# 6. test_index_lock_kept_for_outside_git
# ---------------------------------------------------------------------------
def test_index_lock_kept_for_outside_git(tmp_path: Path) -> None:
    af_bin = harness.default_af_bin()
    git_holder_bin = _make_git_named_holder(tmp_path)

    variants = ("cwd_in_wt", "git_dir_flag", "old_mtime")
    for variant in variants:
        ctx, sroot, started = _setup_scoped_run(tmp_path, binary=af_bin, subdir=f"idx_git_{variant}")
        ws = Path(started.ws_path)
        git_dir = Path(harness.run_git(ws, "rev-parse", "--git-dir").stdout.strip())
        if not git_dir.is_absolute():
            git_dir = (ws / git_dir).resolve()
        idx_lock = git_dir / "index.lock"
        git_proc: subprocess.Popen[str] | None = None
        try:
            idx_lock.write_text("locked-by-outside-git\n", encoding="utf-8")
            if variant == "old_mtime":
                old_ts = time.time() - 7200
                os.utime(idx_lock, (old_ts, old_ts))

            if variant == "cwd_in_wt":
                git_proc = subprocess.Popen(
                    [str(git_holder_bin), "-c", "import time; time.sleep(60)"],
                    cwd=ws,
                    stdout=subprocess.DEVNULL,
                    stderr=subprocess.DEVNULL,
                    text=True,
                )
            elif variant == "git_dir_flag":
                git_proc = subprocess.Popen(
                    [
                        str(git_holder_bin),
                        "-c",
                        "import time; time.sleep(60)",
                        "--git-dir",
                        str(git_dir),
                    ],
                    cwd=tmp_path,
                    stdout=subprocess.DEVNULL,
                    stderr=subprocess.DEVNULL,
                    text=True,
                )
            else:
                git_proc = subprocess.Popen(
                    [
                        str(git_holder_bin),
                        "-c",
                        "import time; time.sleep(60)",
                    ],
                    cwd=tmp_path,
                    env={**os.environ, "GIT_DIR": str(git_dir)},
                    stdout=subprocess.DEVNULL,
                    stderr=subprocess.DEVNULL,
                    text=True,
                )
            harness.wait_until(
                lambda: (_pid_alive(git_proc.pid), "waiting for outside git proc"),
                timeout_s=5.0,
            )
            os.kill(git_proc.pid, signal.SIGSTOP)
            _wait_stopped(git_proc.pid)

            ab = harness.run_af_env(
                ["abort", "--run", started.run_id],
                cwd=ctx.path,
                binary=af_bin,
                home=ctx.home,
                state_root=ctx.state_root,
            )
            assert ab.returncode == 4, f"[{variant}] expected rc=4, got {ab.returncode}: {ab.stdout}{ab.stderr}"
            body = json.loads(ab.stdout)
            assert idx_lock.is_file(), f"[{variant}] index.lock MUST be kept while outside git runs!"
            assert any(
                isinstance(p, dict)
                and p.get("what") == "index_lock"
                and p.get("why") == "git_running_outside_scope"
                for p in body.get("pending", [])
            ), f"[{variant}] expected git_running_outside_scope in pending: {body}"
        finally:
            _kill_proc(git_proc)
            harness.run_af_env(
                ["reconcile", "--run", started.run_id],
                cwd=ctx.path,
                binary=af_bin,
                home=ctx.home,
                state_root=ctx.state_root,
            )
            _stop_timer_unit(started.run_id)
            harness.cleanup_scope_root(sroot)


# ---------------------------------------------------------------------------
# 7. test_reused_worktree_path
# ---------------------------------------------------------------------------
def test_reused_worktree_path(tmp_path: Path) -> None:
    af_bin = harness.default_af_bin()
    base = tmp_path / "reused_wt"
    base.mkdir(parents=True, exist_ok=True)
    ctx = harness.new_repo(
        base / "repo",
        binary=af_bin,
        state_root=base / "state",
        home=base / "home",
        install_args=("--ci",),
    )
    sroot = harness.scope_root(home=ctx.home, state_root=ctx.state_root, binary=af_bin)
    existing_wt = base / "existing-wt"
    harness.run_git(ctx.path, "worktree", "add", "-b", "reuse-branch", str(existing_wt))

    spec_file = base / "spec.md"
    spec_file.write_text(harness.DEFAULT_SPEC, encoding="utf-8")
    st_res = harness.run_af_env(
        [
            "start",
            "--composition",
            harness.DEFAULT_COMPOSITION,
            "--spec",
            str(spec_file),
            "--reuse-existing-worktree",
        ],
        cwd=existing_wt,
        binary=af_bin,
        home=ctx.home,
        state_root=ctx.state_root,
    )
    assert st_res.returncode == 0, st_res.stdout + st_res.stderr
    st_body = harness.parse_report(st_res)
    run_id = st_body["run"]
    try:
        git_dir = Path(harness.run_git(existing_wt, "rev-parse", "--git-dir").stdout.strip())
        if not git_dir.is_absolute():
            git_dir = (existing_wt / git_dir).resolve()
        idx_lock = git_dir / "index.lock"
        idx_lock.write_text("stale-reused-wt\n", encoding="utf-8")
        assert idx_lock.is_file()

        ab = harness.run_af_env(
            ["abort", "--run", run_id],
            cwd=ctx.path,
            binary=af_bin,
            home=ctx.home,
            state_root=ctx.state_root,
        )
        assert ab.returncode == 0, ab.stdout + ab.stderr
        assert not idx_lock.exists(), f"index.lock in reused worktree git dir not removed: {idx_lock}"
    finally:
        _stop_timer_unit(run_id)
        harness.cleanup_scope_root(sroot)


# ---------------------------------------------------------------------------
# 8. test_live_run_thaw
# ---------------------------------------------------------------------------
def test_live_run_thaw(tmp_path: Path) -> None:
    seam_bin = harness.seam_af_bin()
    ctx, sroot, started = _setup_scoped_run(tmp_path, binary=seam_bin, subdir="live_thaw")
    task, att = _advance_to_attempt(ctx, started.run_id, seam_bin)
    report = tmp_path / "live_thaw" / "worker.json"
    fork_log = tmp_path / "live_thaw" / "forks.log"
    status_file = tmp_path / "live_thaw" / "status.jsonl"
    wproc = _spawn_worker(
        ctx,
        started.run_id,
        task,
        att,
        binary=seam_bin,
        worker_args=["--fork-loop", "--fork-log", str(fork_log), "--report", str(report)],
        status_file=status_file,
        extra_env={"AF_TEST_DISABLE": "sup_watch"},
    )
    try:
        _wait_worker_report(report, wproc)
        harness.wait_until(
            lambda: (fork_log.is_file() and len(fork_log.read_text().splitlines()) >= 2, "waiting fork_log"),
            timeout_s=15.0,
        )

        # Simulate dead abort that froze scope without publishing intent.
        ab = harness.run_af_env(
            ["abort", "--run", started.run_id],
            cwd=ctx.path,
            binary=seam_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env=_merged_test_env(
                {
                    "AF_TEST_DISABLE": "intent,guard,timer,sweep",
                    "AF_TEST_FAULT": "abort.frozen:kill",
                }
            ),
        )
        assert ab.returncode != 0
        scope_dir = sroot / f"run-{started.run_id}"
        assert _read_cgroup_freeze(scope_dir) == 1

        before_lines = len(fork_log.read_text().splitlines())
        rec = harness.run_af_env(
            ["reconcile", "--run", started.run_id],
            cwd=ctx.path,
            binary=seam_bin,
            home=ctx.home,
            state_root=ctx.state_root,
        )
        assert rec.returncode == 0, rec.stdout + rec.stderr
        body = json.loads(rec.stdout)
        assert body["desired"] == "live" and "thaw" in body["done"], body
        assert _read_cgroup_freeze(scope_dir) == 0

        # Worker resumes moving and logs more forks!
        harness.wait_until(
            lambda: (len(fork_log.read_text().splitlines()) > before_lines + 2, "waiting for thawed worker"),
            timeout_s=10.0,
        )
    finally:
        _kill_proc(wproc)
        harness.run_af_env(
            ["abort", "--run", started.run_id],
            cwd=ctx.path,
            binary=seam_bin,
            home=ctx.home,
            state_root=ctx.state_root,
        )
        _stop_timer_unit(started.run_id)
        harness.cleanup_scope_root(sroot)


# ---------------------------------------------------------------------------
# 9. test_stale_reconcile_does_not_kill_new_worker
# ---------------------------------------------------------------------------
def test_stale_reconcile_does_not_kill_new_worker(tmp_path: Path) -> None:
    seam_bin = harness.seam_af_bin()
    ctx, sroot, started = _setup_scoped_run(tmp_path, binary=seam_bin, subdir="stale_reconcile")
    task, att = _advance_to_attempt(ctx, started.run_id, seam_bin)
    rep1 = tmp_path / "stale_reconcile" / "w1.json"
    rep2 = tmp_path / "stale_reconcile" / "w2.json"
    st1 = tmp_path / "stale_reconcile" / "s1.jsonl"
    st2 = tmp_path / "stale_reconcile" / "s2.jsonl"
    fault_log = tmp_path / "stale_reconcile" / "fault.log"

    w1 = _spawn_worker(
        ctx,
        started.run_id,
        task,
        att,
        binary=seam_bin,
        worker_args=["--ignore-term", "--report", str(rep1)],
        status_file=st1,
    )
    w2: subprocess.Popen[str] | None = None
    rec_proc: subprocess.Popen[str] | None = None
    try:
        info1 = _wait_worker_report(rep1, w1)
        # SIGKILL both supervisor and worker to leave an orphan leaf.
        os.kill(w1.pid, signal.SIGKILL)
        try:
            os.kill(int(info1["pid"]), signal.SIGKILL)
        except OSError:
            pass
        w1.wait(timeout=10)

        # Start `af reconcile` and pause at `reconcile.read:hang` (after initial read, before lock).
        rec_proc = harness.popen_af_env(
            ["reconcile", "--run", started.run_id],
            cwd=ctx.path,
            binary=seam_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env=_merged_test_env(
                {
                    "AF_TEST_FAULT": "reconcile.read:hang",
                    "AF_TEST_FAULT_LOG": str(fault_log),
                }
            ),
        )
        harness.wait_fault(fault_log, "reconcile.read", timeout=15.0)
        _wait_stopped(rec_proc.pid)

        # Attach a brand-new worker (gate cleans the orphan leaf and creates a fresh leaf with same name).
        w2 = _spawn_worker(
            ctx,
            started.run_id,
            task,
            att,
            binary=seam_bin,
            worker_args=["--ignore-term", "--report", str(rep2)],
            status_file=st2,
        )
        info2 = _wait_worker_report(rep2, w2)
        w2_pid = int(info2["pid"])
        assert _pid_alive(w2_pid)

        # Release the stale reconcile; under lock it must re-read supervisor_alive and NOT kill w2!
        os.kill(rec_proc.pid, signal.SIGCONT)
        out, err = rec_proc.communicate(timeout=20)
        assert rec_proc.returncode == 0, out + err
        assert _pid_alive(w2_pid), f"stale reconcile killed newly attached worker pid {w2_pid}!"
        assert w2.poll() is None, "stale reconcile ended new supervisor!"
    finally:
        _kill_proc(rec_proc)
        _kill_proc(w2)
        harness.run_af_env(
            ["abort", "--run", started.run_id],
            cwd=ctx.path,
            binary=seam_bin,
            home=ctx.home,
            state_root=ctx.state_root,
        )
        _stop_timer_unit(started.run_id)
        harness.cleanup_scope_root(sroot)


# ---------------------------------------------------------------------------
# 10. test_guard_finishes_after_command_dies
# ---------------------------------------------------------------------------
def test_guard_finishes_after_command_dies(tmp_path: Path) -> None:
    seam_bin = harness.seam_af_bin()
    ctx, sroot, started = _setup_scoped_run(tmp_path, binary=seam_bin, subdir="guard_finishes")
    task, att = _advance_to_attempt(ctx, started.run_id, seam_bin)
    report = tmp_path / "guard_finishes" / "worker.json"
    status_file = tmp_path / "guard_finishes" / "status.jsonl"
    wproc = _spawn_worker(
        ctx,
        started.run_id,
        task,
        att,
        binary=seam_bin,
        worker_args=["--report", str(report)],
        status_file=status_file,
        extra_env={"AF_TEST_DISABLE": "sup_watch"},
    )
    try:
        winfo = _wait_worker_report(report, wproc)
        wpid = int(winfo["pid"])

        # Kill abort right after killing scope; ONLY guard is active!
        ab = harness.run_af_env(
            ["abort", "--run", started.run_id],
            cwd=ctx.path,
            binary=seam_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env=_merged_test_env(
                {
                    "AF_TEST_FAULT": "abort.killed:kill",
                    "AF_TEST_DISABLE": "sup_watch,timer,sweep",
                }
            ),
        )
        assert ab.returncode != 0

        # Call NOTHING else — guard must converge P1a–P3 within 30s!
        _wait_p1_to_p3(seam_bin, ctx, sroot, started.run_id, Path(started.ws_path), [wpid], timeout_s=30.0)
        wproc.wait(timeout=10)
    finally:
        _kill_proc(wproc)
        _stop_timer_unit(started.run_id)
        harness.cleanup_scope_root(sroot)


# ---------------------------------------------------------------------------
# 11. test_guard_outlives_command
# ---------------------------------------------------------------------------
def test_guard_outlives_command(tmp_path: Path) -> None:
    seam_bin = harness.seam_af_bin()
    ctx, sroot, started = _setup_scoped_run(tmp_path, binary=seam_bin, subdir="guard_outlives")
    fault_log = tmp_path / "guard_outlives" / "fault.log"
    ab_proc: subprocess.Popen[str] | None = None
    try:
        # Pause abort at abort.guard:hang (guard spawned, intent NOT yet written) AND kill at intent_written.
        ab_proc = harness.popen_af_env(
            ["abort", "--run", started.run_id],
            cwd=ctx.path,
            binary=seam_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env=_merged_test_env(
                {
                    "AF_TEST_FAULT": "abort.guard:hang,abort.intent_written:kill",
                    "AF_TEST_FAULT_LOG": str(fault_log),
                    "AF_TEST_DISABLE": "sup_watch,timer,sweep",
                }
            ),
        )
        harness.wait_fault(fault_log, "abort.guard", timeout=15.0)
        _wait_stopped(ab_proc.pid)

        guard_pid_file = ctx.common / "agent-flow" / "runs" / started.run_id / "guard.pid"
        harness.wait_until(lambda: (guard_pid_file.is_file(), "waiting for guard.pid"), timeout_s=5.0)
        gpid = int(json.loads(guard_pid_file.read_text())["pid"])
        assert _pid_alive(gpid)

        # Guard must remain alive for >2s while its spawner (af abort) is still alive (no intent yet)!
        t_start = time.monotonic()
        harness.wait_until(
            lambda: (time.monotonic() - t_start >= 2.2, "waiting 2.2s"),
            timeout_s=5.0,
            interval_s=0.1,
        )
        assert _pid_alive(gpid), f"guard {gpid} exited prematurely while spawner was still alive!"

        # Release abort -> writes intent -> gets killed at abort.intent_written:kill!
        os.kill(ab_proc.pid, signal.SIGCONT)
        ab_proc.wait(timeout=15)
        assert ab_proc.returncode != 0

        # Guard now sees spawner dead + intent -> converges P1a–P3 within 30s!
        _wait_p1_to_p3(seam_bin, ctx, sroot, started.run_id, Path(started.ws_path), [], timeout_s=30.0)
    finally:
        _kill_proc(ab_proc)
        _stop_timer_unit(started.run_id)
        harness.cleanup_scope_root(sroot)


# ---------------------------------------------------------------------------
# 12. test_sweep_by_next_verb
# ---------------------------------------------------------------------------
def test_sweep_by_next_verb(tmp_path: Path) -> None:
    seam_bin = harness.seam_af_bin()
    ctx, sroot, run_a = _setup_scoped_run(tmp_path, binary=seam_bin, subdir="sweep_next")
    run_b = harness.start_run(ctx, binary=seam_bin)
    try:
        # Kill abort on run_a after writing intent; disable guard/sup_watch/timer so ONLY sweep remains.
        ab = harness.run_af_env(
            ["abort", "--run", run_a.run_id],
            cwd=ctx.path,
            binary=seam_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env=_merged_test_env(
                {
                    "AF_TEST_FAULT": "abort.intent_written:kill",
                    "AF_TEST_DISABLE": "guard,sup_watch,timer",
                }
            ),
        )
        assert ab.returncode != 0

        # ONE `af continue` on run_b sweeps run_a to P1a–P3!
        cont = harness.run_af_env(
            ["continue", "--run", run_b.run_id],
            cwd=ctx.path,
            binary=seam_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env=_merged_test_env({"AF_TEST_DISABLE": "sup_watch,timer"}),
        )
        assert cont.returncode in (0, 2), cont.stdout + cont.stderr
        _wait_p1_to_p3(seam_bin, ctx, sroot, run_a.run_id, Path(run_a.ws_path), [], timeout_s=30.0)
    finally:
        harness.run_af_env(
            ["abort", "--run", run_b.run_id],
            cwd=ctx.path,
            binary=seam_bin,
            home=ctx.home,
            state_root=ctx.state_root,
        )
        _stop_timer_unit(run_a.run_id)
        _stop_timer_unit(run_b.run_id)
        harness.cleanup_scope_root(sroot)


# ---------------------------------------------------------------------------
# 13. test_sweep_hands_over_with_stuck_lock
# ---------------------------------------------------------------------------
def test_sweep_hands_over_with_stuck_lock(tmp_path: Path) -> None:
    seam_bin = harness.seam_af_bin()
    ctx, sroot, run_a = _setup_scoped_run(tmp_path, binary=seam_bin, subdir="sweep_handover")
    run_b = harness.start_run(ctx, binary=seam_bin)
    fault_log = tmp_path / "sweep_handover" / "fault.log"
    holder: subprocess.Popen[str] | None = None
    try:
        # Hold run_a's run.lock stopped outside scope.
        holder = harness.popen_af_env(
            ["continue", "--run", run_a.run_id],
            cwd=ctx.path,
            binary=seam_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env=_merged_test_env(
                {
                    "AF_TEST_FAULT": "continue.locked:hang",
                    "AF_TEST_FAULT_LOG": str(fault_log),
                }
            ),
        )
        harness.wait_fault(fault_log, "continue.locked", timeout=15.0)
        _wait_stopped(holder.pid)

        ab = harness.run_af_env(
            ["abort", "--run", run_a.run_id],
            cwd=ctx.path,
            binary=seam_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env=_merged_test_env(
                {
                    "AF_TEST_FAULT": "abort.intent_written:kill",
                    "AF_TEST_DISABLE": "guard,sup_watch,timer",
                }
            ),
        )
        assert ab.returncode != 0

        # ONE `af continue` on run_b: returns promptly (~2s sweep cap + handover to guard)!
        t0 = time.monotonic()
        cont = harness.run_af_env(
            ["continue", "--run", run_b.run_id],
            cwd=ctx.path,
            binary=seam_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env=_merged_test_env({"AF_TEST_DISABLE": "sup_watch,timer"}),
        )
        elapsed = time.monotonic() - t0
        assert cont.returncode in (0, 2), cont.stdout + cont.stderr
        assert elapsed < 4.5, f"sweep should hand over promptly (~2s), took {elapsed:.2f}s"
        # Verify a valid detached guard was handed over for run_a (or already converged).
        gpid_file = ctx.common / "agent-flow" / "runs" / run_a.run_id / "guard.pid"
        if _pid_alive(holder.pid):
            harness.wait_until(
                lambda: (
                    gpid_file.is_file() or not _pid_alive(holder.pid),
                    "waiting for handover guard.pid",
                ),
                timeout_s=5.0,
            )

        # Guard kills the stuck lock holder and converges run_a to P1a–P3 within 30s!
        _wait_p1_to_p3(
            seam_bin, ctx, sroot, run_a.run_id, Path(run_a.ws_path), [holder.pid], timeout_s=30.0
        )
        holder.wait(timeout=5)
    finally:
        _kill_proc(holder)
        harness.run_af_env(
            ["abort", "--run", run_b.run_id],
            cwd=ctx.path,
            binary=seam_bin,
            home=ctx.home,
            state_root=ctx.state_root,
        )
        _stop_timer_unit(run_a.run_id)
        _stop_timer_unit(run_b.run_id)
        harness.cleanup_scope_root(sroot)


# ---------------------------------------------------------------------------
# 14. test_status_is_read_only
# ---------------------------------------------------------------------------
def test_status_is_read_only(tmp_path: Path) -> None:
    seam_bin = harness.seam_af_bin()
    ctx, sroot, started = _setup_scoped_run(tmp_path, binary=seam_bin, subdir="status_ro")
    try:
        ab = harness.run_af_env(
            ["abort", "--run", started.run_id],
            cwd=ctx.path,
            binary=seam_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env=_merged_test_env(
                {
                    "AF_TEST_FAULT": "abort.intent_written:kill",
                    "AF_TEST_DISABLE": "guard,sup_watch,timer,sweep",
                }
            ),
        )
        assert ab.returncode != 0

        run_dir = ctx.common / "agent-flow" / "runs" / started.run_id

        def _snap() -> dict[str, tuple[int, int]]:
            out = {}
            for p in sorted(run_dir.rglob("*")):
                st = p.lstat()
                out[str(p.relative_to(run_dir))] = (st.st_size, st.st_mtime_ns)
            return out

        snap_before = _snap()
        row0 = _board_run_row(seam_bin, ctx, started.run_id)
        pending0 = list(row0["cleanup"]["pending"])
        assert len(pending0) > 0, row0

        for i in range(10):
            row = _board_run_row(seam_bin, ctx, started.run_id)
            assert row["cleanup"]["pending"] == pending0, f"call #{i} changed pending: {row}"
            assert _snap() == snap_before, f"call #{i} mutated files under {run_dir}"
    finally:
        harness.run_af_env(
            ["reconcile", "--run", started.run_id],
            cwd=ctx.path,
            binary=seam_bin,
            home=ctx.home,
            state_root=ctx.state_root,
        )
        _stop_timer_unit(started.run_id)
        harness.cleanup_scope_root(sroot)


# ---------------------------------------------------------------------------
# 15. test_end_workers_on_done
# ---------------------------------------------------------------------------
def test_end_workers_on_done(tmp_path: Path) -> None:
    af_bin = harness.default_af_bin()
    ctx, sroot, started = _setup_fixture_scoped_run(
        tmp_path,
        binary=af_bin,
        subdir="end_workers_done",
    )
    task, att = _advance_to_attempt(ctx, started.run_id, af_bin)
    report = tmp_path / "end_workers_done" / "worker.json"
    status_file = tmp_path / "end_workers_done" / "status.jsonl"
    wproc = _spawn_worker(
        ctx,
        started.run_id,
        task,
        att,
        binary=af_bin,
        worker_args=["--ignore-term", "--report", str(report)],
        status_file=status_file,
    )
    try:
        winfo = _wait_worker_report(report, wproc)
        wpid = int(winfo["pid"])

        # Drive the run cleanly to `run.done` while worker remains alive!
        _drive_run_to_done(ctx, started.run_id, af_bin)
        assert _pid_alive(wpid)

        # Plain `af reconcile --run` keeps the live worker!
        r1 = harness.run_af_env(
            ["reconcile", "--run", started.run_id],
            cwd=ctx.path,
            binary=af_bin,
            home=ctx.home,
            state_root=ctx.state_root,
        )
        assert r1.returncode == 0, r1.stdout + r1.stderr
        b1 = json.loads(r1.stdout)
        assert b1["desired"] == "done" and b1["converged"] is True
        assert _pid_alive(wpid), "reconcile without --end-workers must keep live worker on done!"

        # `af reconcile --run --end-workers` ends the worker!
        r2 = harness.run_af_env(
            ["reconcile", "--run", started.run_id, "--end-workers"],
            cwd=ctx.path,
            binary=af_bin,
            home=ctx.home,
            state_root=ctx.state_root,
        )
        assert r2.returncode == 0, r2.stdout + r2.stderr
        b2 = json.loads(r2.stdout)
        assert b2["desired"] == "done" and b2["converged"] is True
        assert any(d.startswith("leaf:") for d in b2["done"]), b2
        wproc.wait(timeout=10)
        assert not _pid_alive(wpid), f"worker {wpid} survived --end-workers!"
    finally:
        _kill_proc(wproc)
        _stop_timer_unit(started.run_id)
        harness.cleanup_scope_root(sroot)


def _expire_after_receipt_unlink(
    binary: Path, ctx: harness.RepoContext, run: str, receipt: Path, *, end_workers: bool,
) -> dict:
    fault = "cleanup.receipt_unlinked"
    fault_log = ctx.path.parent / "unlink.fault"
    argv = ["reconcile", "--run", run, "--timeout", "2"]
    if end_workers:
        argv.append("--end-workers")
    with harness.popen_af_env(
        argv, cwd=ctx.path, binary=binary, home=ctx.home, state_root=ctx.state_root,
        env=_merged_test_env({"AF_TEST_FAULT": f"{fault}:hang", "AF_TEST_FAULT_LOG": str(fault_log)}),
    ) as proc:
        try:
            assert harness.wait_fault(fault_log, fault).pid == proc.pid
            _wait_stopped(proc.pid)
            assert not receipt.exists()
            time.sleep(2)
            proc.send_signal(signal.SIGCONT)
            stdout, stderr = proc.communicate(timeout=10)
        finally:
            if proc.poll() is None:
                proc.kill()
    assert proc.returncode == 4, stdout + stderr
    return json.loads(stdout)


def test_external_board_and_sweep_retry_final_worker_receipt_unlink(tmp_path: Path) -> None:
    binary = harness.seam_af_bin()
    ctx, sroot, started = _setup_scoped_run(tmp_path, binary=binary, subdir="receipt_sync")
    other = harness.start_run(ctx, binary=binary)
    run = started.run_id
    ledger = ctx.common / "agent-flow" / "runs" / run / "ledger.jsonl"
    task, attempt = _advance_to_attempt(ctx, run, binary)
    supervisor = _spawn_worker(
        ctx, run, task, attempt, binary=binary, worker_args=["--exit-after", "0.1"],
        status_file=ctx.path.parent / "status.jsonl",
        extra_env={"AF_TEST_FAULT": "sup.child_exited:kill"},
    )
    try:
        assert supervisor.wait(timeout=15) == -signal.SIGKILL
        leaf = f"worker-{attempt}"
        receipt = ledger.parent / "scope" / f"{leaf}.json"
        assert receipt.is_file()
        assert f"leaf:{leaf}" in _board_run_row(binary, ctx, run)["cleanup"]["pending"]
        before = ledger.read_bytes()
        expired = _expire_after_receipt_unlink(binary, ctx, run, receipt, end_workers=False)
        assert {"what": "receipt", "why": "budget_expired"} in expired["pending"]
        assert "receipt" in _board_run_row(binary, ctx, run)["cleanup"]["pending"]
        retry_log = tmp_path / "retry.fault"
        swept = harness.run_af_env(
            ["continue", "--run", other.run_id], cwd=ctx.path, binary=binary,
            home=ctx.home, state_root=ctx.state_root,
            env=_merged_test_env({"AF_TEST_FAULT_LOG": str(retry_log)}),
        )
        assert swept.returncode == 0, swept.stdout + swept.stderr
        assert "cleanup.before_sync " in retry_log.read_text(encoding="utf-8")
        assert "receipt" not in _board_run_row(binary, ctx, run)["cleanup"]["pending"]
        assert ledger.read_bytes() == before
        assert not receipt.exists()
    finally:
        _kill_proc(supervisor)
        harness.run_af_env(
            ["abort", "--run", run], cwd=ctx.path, binary=binary,
            home=ctx.home, state_root=ctx.state_root,
        )
        _stop_timer_unit(run)
        harness.cleanup_scope_root(sroot)


def test_end_workers_deadline_preserves_index_lock_and_scope(tmp_path: Path) -> None:
    binary = harness.seam_af_bin()
    ctx, sroot, started = _setup_fixture_scoped_run(tmp_path, binary=binary, subdir="done_deadline")
    run = started.run_id
    task, attempt = _advance_to_attempt(ctx, run, binary)
    report = ctx.path.parent / "worker.json"
    worker = _spawn_worker(
        ctx, run, task, attempt, binary=binary,
        worker_args=["--ignore-term", "--report", str(report)],
        status_file=ctx.path.parent / "status.jsonl",
    )
    try:
        _wait_worker_report(report, worker)
        _drive_run_to_done(ctx, run, binary)
        assert worker.poll() is None
        scope_dir = sroot / f"run-{run}"
        assert scope_dir.is_dir()
        ws = Path(started.ws_path)
        git_dir = Path(harness.run_git(ws, "rev-parse", "--absolute-git-dir").stdout.strip())
        index_lock = git_dir / "index.lock"
        index_lock.write_bytes(b"abandoned index lock\n")
        ledger = ctx.common / "agent-flow" / "runs" / run / "ledger.jsonl"
        before = ledger.read_bytes()
        receipt = ledger.parent / "scope" / f"worker-{attempt}.json"
        assert receipt.is_file()

        expired = _expire_after_receipt_unlink(binary, ctx, run, receipt, end_workers=True)
        assert expired["desired"] == "done"
        for item in ("receipt", "index_lock", "rmdir"):
            assert {"what": item, "why": "budget_expired"} in expired["pending"]
        assert index_lock.read_bytes() == b"abandoned index lock\n"
        assert scope_dir.is_dir()
        assert "receipt" in _board_run_row(binary, ctx, run)["cleanup"]["pending"]

        retry = harness.run_af_env(
            ["reconcile", "--run", run], cwd=ctx.path, binary=binary,
            home=ctx.home, state_root=ctx.state_root,
        )
        assert retry.returncode == 0, retry.stdout + retry.stderr
        assert not index_lock.exists()
        assert not scope_dir.exists()
        assert "receipt" not in _board_run_row(binary, ctx, run)["cleanup"]["pending"]
        assert ledger.read_bytes() == before
    finally:
        _kill_proc(worker)
        _stop_timer_unit(run)
        harness.cleanup_scope_root(sroot)


# ---------------------------------------------------------------------------
# 16. test_recovery_is_reported
# ---------------------------------------------------------------------------
def test_recovery_is_reported(tmp_path: Path) -> None:
    seam_bin = harness.seam_af_bin()
    ctx, sroot, started = _setup_scoped_run(tmp_path, binary=seam_bin, subdir="recovery_reported")
    task, att = _advance_to_attempt(ctx, started.run_id, seam_bin)
    report = tmp_path / "recovery_reported" / "worker.json"
    status_file = tmp_path / "recovery_reported" / "status.jsonl"
    fault_log = tmp_path / "recovery_reported" / "fault.log"
    wproc = _spawn_worker(
        ctx,
        started.run_id,
        task,
        att,
        binary=seam_bin,
        worker_args=["--ignore-term", "--report", str(report)],
        status_file=status_file,
    )
    ab_proc: subprocess.Popen[str] | None = None
    try:
        _wait_worker_report(report, wproc)
        ab_proc = harness.popen_af_env(
            ["abort", "--run", started.run_id],
            cwd=ctx.path,
            binary=seam_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env=_merged_test_env(
                {
                    "AF_TEST_FAULT": "abort.locked:hang",
                    "AF_TEST_FAULT_LOG": str(fault_log),
                    "AF_TEST_DISABLE": "pre_record_kill,lock_evidence",
                }
            ),
        )
        harness.wait_fault(fault_log, "abort.locked", timeout=15.0)
        _wait_stopped(ab_proc.pid)

        row = _board_run_row(seam_bin, ctx, started.run_id)
        rec = row["cleanup"]["recovery"]
        assert "guard" in rec, f"expected guard in cleanup.recovery, got {row}"
        assert "supervisor" in rec, f"expected supervisor in cleanup.recovery, got {row}"

        # Kill guard and supervisor (while abort remains stopped holding run.lock).
        os.kill(wproc.pid, signal.SIGKILL)
        guard_pid_file = ctx.common / "agent-flow" / "runs" / started.run_id / "guard.pid"
        if guard_pid_file.is_file():
            gmeta = json.loads(guard_pid_file.read_text(encoding="utf-8"))
            assert isinstance(gmeta.get("start_time"), int) and gmeta["start_time"] > 0, gmeta
            _safe_kill_pid(int(gmeta["pid"]), gmeta["start_time"], signal.SIGKILL)
        wproc.wait(timeout=10)
        harness.wait_until(
            lambda: (
                "guard" not in _board_run_row(seam_bin, ctx, started.run_id)["cleanup"]["recovery"]
                and "supervisor" not in _board_run_row(seam_bin, ctx, started.run_id)["cleanup"]["recovery"],
                "waiting for guard & supervisor to drop from recovery",
            ),
            timeout_s=10.0,
        )
        row2 = _board_run_row(seam_bin, ctx, started.run_id)
        assert "guard" not in row2["cleanup"]["recovery"]
        assert "supervisor" not in row2["cleanup"]["recovery"]
        expected = ["timer"] if _systemctl_is_running() else []
        assert row2["cleanup"]["recovery"] == expected, f"expected {expected}, got {row2}"
    finally:
        _kill_proc(ab_proc)
        _kill_proc(wproc)
        harness.run_af_env(
            ["reconcile", "--run", started.run_id],
            cwd=ctx.path,
            binary=seam_bin,
            home=ctx.home,
            state_root=ctx.state_root,
        )
        _stop_timer_unit(started.run_id)
        harness.cleanup_scope_root(sroot)


# ---------------------------------------------------------------------------
# 17. test_reconcile_done_with_intent
# ---------------------------------------------------------------------------
def test_reconcile_done_with_intent(tmp_path: Path) -> None:
    seam_bin = harness.seam_af_bin()
    ctx, sroot, started = _setup_fixture_scoped_run(
        tmp_path,
        binary=seam_bin,
        subdir="done_with_intent",
    )
    task, att = _advance_to_attempt(ctx, started.run_id, seam_bin)
    report = tmp_path / "done_with_intent" / "worker.json"
    status_file = tmp_path / "done_with_intent" / "status.jsonl"
    wproc = _spawn_worker(
        ctx,
        started.run_id,
        task,
        att,
        binary=seam_bin,
        worker_args=["--ignore-term", "--report", str(report)],
        status_file=status_file,
        extra_env={"AF_TEST_DISABLE": "sup_watch"},
    )
    try:
        winfo = _wait_worker_report(report, wproc)
        wpid = int(winfo["pid"])
        _drive_run_to_done(ctx, started.run_id, seam_bin)
        recs_before = harness.ledger_records(ctx.common, started.run_id)
        assert recs_before[-1]["type"] == "run.done"

        # Publish abort.intent on the already-done run and kill abort immediately.
        ab = harness.run_af_env(
            ["abort", "--run", started.run_id],
            cwd=ctx.path,
            binary=seam_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env=_merged_test_env(
                {
                    "AF_TEST_FAULT": "abort.intent_written:kill",
                    "AF_TEST_DISABLE": "guard,sup_watch,timer,sweep",
                }
            ),
        )
        assert ab.returncode != 0
        assert _pid_alive(wpid)

        rec = harness.run_af_env(
            ["reconcile", "--run", started.run_id],
            cwd=ctx.path,
            binary=seam_bin,
            home=ctx.home,
            state_root=ctx.state_root,
        )
        assert rec.returncode == 0, rec.stdout + rec.stderr
        body = json.loads(rec.stdout)
        assert body["desired"] == "done" and body["converged"] is True
        wproc.wait(timeout=10)
        assert not _pid_alive(wpid)
        assert not (sroot / f"run-{started.run_id}").exists()

        recs_after = harness.ledger_records(ctx.common, started.run_id)
        assert recs_after[-1]["type"] == "run.done"
        assert len(recs_after) == len(recs_before), "reconcile done-with-intent must NOT append to ledger"
    finally:
        _kill_proc(wproc)
        _stop_timer_unit(started.run_id)
        harness.cleanup_scope_root(sroot)


# ---------------------------------------------------------------------------
# 18. test_reconcile_corrupt_ledger_with_intent
# ---------------------------------------------------------------------------
def test_reconcile_corrupt_ledger_with_intent(tmp_path: Path) -> None:
    seam_bin = harness.seam_af_bin()
    ctx, sroot, started = _setup_scoped_run(tmp_path, binary=seam_bin, subdir="corrupt_intent")
    try:
        ab = harness.run_af_env(
            ["abort", "--run", started.run_id],
            cwd=ctx.path,
            binary=seam_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env=_merged_test_env(
                {
                    "AF_TEST_FAULT": "abort.intent_written:kill",
                    "AF_TEST_DISABLE": "guard,sup_watch,timer,sweep",
                }
            ),
        )
        assert ab.returncode != 0

        r1 = harness.run_af_env(
            ["reconcile", "--run", started.run_id],
            cwd=ctx.path,
            binary=seam_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env=_merged_test_env({"AF_TEST_FAULT": "ledger.corrupt_on_read:fail"}),
        )
        assert r1.returncode == 0, r1.stdout + r1.stderr
        b1 = json.loads(r1.stdout)
        assert b1["converged"] is True and b1["pending"] == []
        marker = ctx.common / "agent-flow" / "runs" / started.run_id / "aborted.json"
        assert marker.is_file(), f"expected aborted.json marker at {marker}"

        # Second reconcile under same fault does NOT repeat promotion!
        r2 = harness.run_af_env(
            ["reconcile", "--run", started.run_id],
            cwd=ctx.path,
            binary=seam_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env=_merged_test_env({"AF_TEST_FAULT": "ledger.corrupt_on_read:fail"}),
        )
        assert r2.returncode == 0, r2.stdout + r2.stderr
        b2 = json.loads(r2.stdout)
        assert b2["converged"] is True and "promote" not in b2["done"], b2
    finally:
        _stop_timer_unit(started.run_id)
        harness.cleanup_scope_root(sroot)


# ---------------------------------------------------------------------------
# 19. test_stale_files_removed
# ---------------------------------------------------------------------------
def test_stale_files_removed(tmp_path: Path) -> None:
    seam_bin = harness.seam_af_bin()
    ctx, sroot, started = _setup_scoped_run(tmp_path, binary=seam_bin, subdir="stale_files")
    run_dir = ctx.common / "agent-flow" / "runs" / started.run_id
    fault_log_lock = tmp_path / "stale_files" / "fault_lock.log"
    fault_log_live = tmp_path / "stale_files" / "fault_live.log"
    holder: subprocess.Popen[str] | None = None
    live_ab: subprocess.Popen[str] | None = None
    try:
        # 1. Leave dead `ledger.lock.owner` by SIGKILLing a continue holding run.lock.
        holder = harness.popen_af_env(
            ["continue", "--run", started.run_id],
            cwd=ctx.path,
            binary=seam_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env=_merged_test_env(
                {
                    "AF_TEST_FAULT": "continue.locked:hang",
                    "AF_TEST_FAULT_LOG": str(fault_log_lock),
                }
            ),
        )
        harness.wait_fault(fault_log_lock, "continue.locked", timeout=15.0)
        _wait_stopped(holder.pid)
        assert (run_dir / "ledger.lock.owner").is_file()
        os.kill(holder.pid, signal.SIGKILL)
        holder.wait(timeout=5)
        assert (run_dir / "ledger.lock.owner").is_file(), "SIGKILL should leave dead ledger.lock.owner"
        # Also leave a non-`ledger.lock.owner` stale `.owner` (`test.lock.owner`) so cleanup cannot
        # succeed merely via normal `RunLock` re-acquire/drop (#189 #20).
        (run_dir / "test.lock.owner").write_text(
            json.dumps({"pid": 999999, "start_time": 1, "boot_id": "dead-boot"}),
            encoding="utf-8",
        )

        # 2. Leave dead `abort.intent.<pid>.<start>.tmp` via abort.intent_linked:kill.
        ab_dead = harness.run_af_env(
            ["abort", "--run", started.run_id],
            cwd=ctx.path,
            binary=seam_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env=_merged_test_env(
                {
                    "AF_TEST_FAULT": "abort.intent_linked:kill",
                    "AF_TEST_DISABLE": "guard,sup_watch,timer,sweep",
                }
            ),
        )
        assert ab_dead.returncode != 0
        dead_tmps = sorted(run_dir.glob("abort.intent.*.tmp"))
        assert len(dead_tmps) == 1, f"expected 1 dead tmp file, got {dead_tmps}"

        # 3. Spawn a LIVE process paused at `abort.intent_linked:hang` on run_b so its tmp MUST stay!
        run_b = harness.start_run(
            ctx, binary=seam_bin, env=_merged_test_env({"AF_TEST_DISABLE": "sweep"})
        )
        run_b_dir = ctx.common / "agent-flow" / "runs" / run_b.run_id
        live_ab = harness.popen_af_env(
            ["abort", "--run", run_b.run_id],
            cwd=ctx.path,
            binary=seam_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env=_merged_test_env(
                {
                    "AF_TEST_FAULT": "abort.intent_linked:hang",
                    "AF_TEST_FAULT_LOG": str(fault_log_live),
                    "AF_TEST_DISABLE": "guard,sup_watch,timer,sweep",
                }
            ),
        )
        harness.wait_fault(fault_log_live, "abort.intent_linked", timeout=15.0)
        _wait_stopped(live_ab.pid)
        live_tmps = sorted(run_b_dir.glob("abort.intent.*.tmp"))
        assert len(live_tmps) == 1, f"expected 1 live tmp file, got {live_tmps}"

        rec = harness.run_af_env(
            ["reconcile", "--run", started.run_id],
            cwd=ctx.path,
            binary=seam_bin,
            home=ctx.home,
            state_root=ctx.state_root,
        )
        assert rec.returncode == 0, rec.stdout + rec.stderr
        body = json.loads(rec.stdout)
        assert "stale_files" in body["done"], body
        assert not (run_dir / "ledger.lock.owner").exists()
        assert not (run_dir / "test.lock.owner").exists()
        assert not dead_tmps[0].exists()

        rec_b = harness.run_af_env(
            ["reconcile", "--run", run_b.run_id],
            cwd=ctx.path,
            binary=seam_bin,
            home=ctx.home,
            state_root=ctx.state_root,
        )
        assert rec_b.returncode == 0, rec_b.stdout + rec_b.stderr
        assert live_tmps[0].exists(), f"live owner's tmp file {live_tmps[0]} must NOT be removed!"
    finally:
        _kill_proc(live_ab)
        _kill_proc(holder)
        harness.run_af_env(
            ["reconcile", "--run", started.run_id],
            cwd=ctx.path,
            binary=seam_bin,
            home=ctx.home,
            state_root=ctx.state_root,
        )
        _stop_timer_unit(started.run_id)
        harness.cleanup_scope_root(sroot)


# ---------------------------------------------------------------------------
# 20. test_timer_carries_repo_and_state_root
# ---------------------------------------------------------------------------
def test_timer_carries_repo_and_state_root(tmp_path: Path) -> None:
    seam_bin = harness.seam_af_bin()
    ctx, sroot, started = _setup_scoped_run(tmp_path, binary=seam_bin, subdir="timer_repo_sr")
    run_dir = ctx.common / "agent-flow" / "runs" / started.run_id
    s19 = _systemctl_is_running()
    try:
        # Disable guard, sup_watch, sweep -> ONLY OS timer remains!
        ab = harness.run_af_env(
            ["abort", "--run", started.run_id],
            cwd=ctx.path,
            binary=seam_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env=_merged_test_env(
                {
                    "AF_TEST_FAULT": "abort.intent_written:kill",
                    "AF_TEST_DISABLE": "guard,sup_watch,sweep",
                }
            ),
        )
        assert ab.returncode != 0

        if s19:
            assert (run_dir / "timer.unit").is_file()
            row = _board_run_row(seam_bin, ctx, started.run_id)
            assert "timer" in row["cleanup"]["recovery"], f"expected timer in recovery: {row}"

            # Wait from $HOME (outside the repo!): timer carries repo cwd + state_root and converges <= 30s!
            old_cwd = os.getcwd()
            try:
                os.chdir(Path.home())
                _wait_p1_to_p3(
                    seam_bin, ctx, sroot, started.run_id, Path(started.ws_path), [], timeout_s=30.0
                )
            finally:
                os.chdir(old_cwd)
        else:
            assert not (run_dir / "timer.unit").exists()
            row = _board_run_row(seam_bin, ctx, started.run_id)
            assert "timer" not in row["cleanup"]["recovery"], row
    finally:
        _stop_timer_unit(started.run_id)
        harness.run_af_env(
            ["reconcile", "--run", started.run_id],
            cwd=ctx.path,
            binary=seam_bin,
            home=ctx.home,
            state_root=ctx.state_root,
        )
        harness.cleanup_scope_root(sroot)


# ---------------------------------------------------------------------------
# 21. test_doctor_lists_pending
# ---------------------------------------------------------------------------
def test_doctor_lists_pending(tmp_path: Path) -> None:
    seam_bin = harness.seam_af_bin()
    ctx, sroot, started = _setup_scoped_run(tmp_path, binary=seam_bin, subdir="doctor_pending")
    req_id = "0196f3a0-1111-7000-8000-000000000021"
    start_proc: subprocess.Popen[str] | None = None
    fault_log = tmp_path / "doctor_pending" / "start_fault.log"
    try:
        # 1. Leave a run with pending cleanup.
        ab = harness.run_af_env(
            ["abort", "--run", started.run_id],
            cwd=ctx.path,
            binary=seam_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env=_merged_test_env(
                {
                    "AF_TEST_FAULT": "abort.intent_written:kill",
                    "AF_TEST_DISABLE": "guard,sup_watch,timer,sweep",
                }
            ),
        )
        assert ab.returncode != 0

        # 2. Leave a tombstoned request with remaining start journal (pause start after worktree, tombstone & kill).
        spec_doc = tmp_path / "doctor_pending" / "spec-doc.md"
        spec_doc.write_text(harness.DEFAULT_SPEC, encoding="utf-8")
        start_proc = harness.popen_af_env(
            [
                "start",
                "--composition",
                harness.DEFAULT_COMPOSITION,
                "--spec",
                str(spec_doc),
                "--request-id",
                req_id,
                "--origin",
                "card:doc-pending",
            ],
            cwd=ctx.path,
            binary=seam_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env=_merged_test_env(
                {
                    "AF_TEST_FAULT": "start.worktree:hang",
                    "AF_TEST_FAULT_LOG": str(fault_log),
                    "AF_TEST_DISABLE": "sweep",
                }
            ),
        )
        harness.wait_fault(fault_log, "start.worktree", timeout=15.0)
        _wait_stopped(start_proc.pid)
        ab_req = harness.run_af_env(
            ["abort", "--request", req_id],
            cwd=ctx.path,
            binary=seam_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env=_merged_test_env(
                {
                    "AF_TEST_FAULT": "abort.tombstoned:kill",
                    "AF_TEST_DISABLE": "guard,timer,sweep",
                }
            ),
        )
        assert ab_req.returncode != 0

        doc = harness.parse_report(
            harness.run_af_env(
                ["doctor"],
                cwd=ctx.path,
                binary=seam_bin,
                home=ctx.home,
                state_root=ctx.state_root,
            )
        )["doctor"]
        pending_list = doc["pending_cleanup"]
        assert any(item.get("run") == started.run_id for item in pending_list), pending_list
        assert any(item.get("request_id") == req_id for item in pending_list), pending_list

        # Kill the paused starter? No, let `af reconcile --all` clean both!
        rec = harness.run_af_env(
            ["reconcile", "--all"],
            cwd=ctx.path,
            binary=seam_bin,
            home=ctx.home,
            state_root=ctx.state_root,
        )
        assert rec.returncode == 0, rec.stdout + rec.stderr
        start_proc.wait(timeout=10)

        doc_after = harness.parse_report(
            harness.run_af_env(
                ["doctor"],
                cwd=ctx.path,
                binary=seam_bin,
                home=ctx.home,
                state_root=ctx.state_root,
            )
        )["doctor"]
        assert doc_after["pending_cleanup"] == [], doc_after["pending_cleanup"]
    finally:
        _kill_proc(start_proc)
        _stop_timer_unit(started.run_id)
        harness.cleanup_scope_root(sroot)


# ---------------------------------------------------------------------------
# 22. test_stopped_guard_is_replaced
# ---------------------------------------------------------------------------
def test_stopped_guard_is_replaced(tmp_path: Path) -> None:
    seam_bin = harness.seam_af_bin()
    ctx, sroot, run_a = _setup_scoped_run(tmp_path, binary=seam_bin, subdir="stopped_guard")
    run_b = harness.start_run(ctx, binary=seam_bin)
    fault_log = tmp_path / "stopped_guard" / "fault.log"
    try:
        # Abort dies at intent_written; its guard runs promotion and gets SIGSTOP'd at `guard.promoting:hang`
        # WHILE HOLDING BOTH `guard.lock` AND `run.lock`!
        ab = harness.run_af_env(
            ["abort", "--run", run_a.run_id],
            cwd=ctx.path,
            binary=seam_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env=_merged_test_env(
                {
                    "AF_TEST_FAULT": "abort.intent_written:kill,guard.promoting:hang",
                    "AF_TEST_FAULT_LOG": str(fault_log),
                    "AF_TEST_DISABLE": "sup_watch,timer",
                }
            ),
        )
        assert ab.returncode != 0

        hit = harness.wait_fault(fault_log, "guard.promoting", timeout=15.0)
        stopped_guard_pid = hit.pid
        _wait_stopped(stopped_guard_pid)

        # `cleanup.recovery` must NOT count the stopped guard!
        row = _board_run_row(seam_bin, ctx, run_a.run_id)
        assert "guard" not in row["cleanup"]["recovery"], (
            f"stopped guard {stopped_guard_pid} must not be reported as valid guard: {row}"
        )

        # ONE `af continue` on run_b: sweep detects invalid stopped guard -> kills it -> converges run_a!
        cont = harness.run_af_env(
            ["continue", "--run", run_b.run_id],
            cwd=ctx.path,
            binary=seam_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env=_merged_test_env({"AF_TEST_DISABLE": "sup_watch,timer"}),
        )
        assert cont.returncode in (0, 2), cont.stdout + cont.stderr

        _wait_p1_to_p3(
            seam_bin,
            ctx,
            sroot,
            run_a.run_id,
            Path(run_a.ws_path),
            [stopped_guard_pid],
            timeout_s=30.0,
        )

        # Part 2 (#189 #20): ensure ONE `af continue` spawns a NEW replacement guard (`guard.started`
        # != stopped guard PID) when a stopped invalid guard sits on `guard.lock` while a paused
        # `continue` holds `run.lock`.
        run_c = harness.start_run(ctx, binary=seam_bin)
        fl_hold = tmp_path / "stopped_guard" / "hold.log"
        fl_g1 = tmp_path / "stopped_guard" / "g1.log"
        fl_rep = tmp_path / "stopped_guard" / "rep.log"
        holder = None
        try:
            holder = harness.popen_af_env(
                ["continue", "--run", run_c.run_id],
                cwd=ctx.path,
                binary=seam_bin,
                home=ctx.home,
                state_root=ctx.state_root,
                env=_merged_test_env(
                    {
                        "AF_TEST_FAULT": "continue.locked:hang",
                        "AF_TEST_FAULT_LOG": str(fl_hold),
                    }
                ),
            )
            harness.wait_fault(fl_hold, "continue.locked", timeout=15.0)
            _wait_stopped(holder.pid)

            ab_c = harness.run_af_env(
                ["abort", "--run", run_c.run_id],
                cwd=ctx.path,
                binary=seam_bin,
                home=ctx.home,
                state_root=ctx.state_root,
                env=_merged_test_env(
                    {
                        "AF_TEST_FAULT": "abort.intent_written:kill,guard.started:hang",
                        "AF_TEST_FAULT_LOG": str(fl_g1),
                        "AF_TEST_DISABLE": "sup_watch,timer,sweep",
                        "AF_TEST_LOCK_DEADLINE_S": "1",
                    }
                ),
            )
            assert ab_c.returncode != 0
            g1_hit = harness.wait_fault(fl_g1, "guard.started", timeout=15.0)
            _wait_stopped(g1_hit.pid)

            cont_rep = harness.run_af_env(
                ["continue", "--run", run_b.run_id],
                cwd=ctx.path,
                binary=seam_bin,
                home=ctx.home,
                state_root=ctx.state_root,
                env=_merged_test_env(
                    {
                        "AF_TEST_FAULT_LOG": str(fl_rep),
                        "AF_TEST_DISABLE": "sup_watch,timer",
                    }
                ),
            )
            assert cont_rep.returncode in (0, 2), cont_rep.stdout + cont_rep.stderr
            rep_hit = harness.wait_fault(fl_rep, "guard.started", timeout=15.0)
            assert rep_hit.pid != g1_hit.pid, (
                f"expected replacement guard PID != {g1_hit.pid}, got {rep_hit.pid}"
            )
            _wait_p1_to_p3(
                seam_bin,
                ctx,
                sroot,
                run_c.run_id,
                Path(run_c.ws_path),
                [g1_hit.pid, holder.pid],
                timeout_s=30.0,
            )
        finally:
            _kill_proc(holder)
            _stop_timer_unit(run_c.run_id)
    finally:
        harness.run_af_env(
            ["abort", "--run", run_b.run_id],
            cwd=ctx.path,
            binary=seam_bin,
            home=ctx.home,
            state_root=ctx.state_root,
        )
        _stop_timer_unit(run_a.run_id)
        _stop_timer_unit(run_b.run_id)
        harness.cleanup_scope_root(sroot)


# ---------------------------------------------------------------------------
# 23. test_empty_is_confirmed_under_lock
# ---------------------------------------------------------------------------
def test_empty_is_confirmed_under_lock(tmp_path: Path) -> None:
    seam_bin = harness.seam_af_bin()
    gate_py = (
        "import os, pathlib\n"
        "p = pathlib.Path(os.environ['AF_VERIFY_OUT']) / 'junit.xml'\n"
        "p.parent.mkdir(parents=True, exist_ok=True)\n"
        "p.write_text('<testsuite tests=\"1\"><testcase name=\"ok\"/></testsuite>', encoding='utf-8')\n"
    )

    def _setup_verify_ready(subdir: str) -> tuple[harness.RepoContext, Path, harness.RunResult]:
        ctx, sroot, started = _setup_scoped_run(tmp_path, binary=seam_bin, subdir=subdir)
        prof_dir = ctx.path / ".agent-flow" / "profiles"
        prof_dir.mkdir(parents=True, exist_ok=True)
        (prof_dir / "k5p.yaml").write_text(
            "id: k5p\nbranching:\n  base: main\n  integration: main\n"
            "pr:\n  target_branch: main\ngates:\n  - id: ok\n"
            "    command: [\"python3\", \"gate.py\"]\n    required: true\n    timeout_s: 30\n"
            "judge_inputs: [\"gate.py\"]\n",
            encoding="utf-8",
        )
        (ctx.path / "gate.py").write_text(gate_py, encoding="utf-8")
        harness.run_git(ctx.path, "add", "-A", "-f", "--", "gate.py")
        harness.run_git(ctx.path, "-c", "user.name=w", "-c", "user.email=w@e", "commit", "-q", "-m", "base gate")
        s2 = harness.start_run(ctx, profile="k5p", binary=seam_bin)
        harness.run_af_env(["abort", "--run", started.run_id], cwd=ctx.path, binary=seam_bin, home=ctx.home, state_root=ctx.state_root)
        ws = Path(s2.ws_path)
        spec_rel = ".agent-flow/spec.md"
        if (ws / spec_rel).is_file():
            harness.run_git(ws, "add", "-f", "--", spec_rel)
            harness.run_git(ws, "-c", "user.name=w", "-c", "user.email=w@e", "commit", "-q", "-m", "spec")
        assert harness.run_af_env(["continue", "--run", s2.run_id], cwd=ctx.path, binary=seam_bin, home=ctx.home, state_root=ctx.state_root).returncode == 0
        pf = ctx.path.parent / "k5-plan.json"
        pf.write_text(json.dumps({"schema": 1, "spec_rev": 1, "tasks": [{"task_id": "t1", "title": "work", "criteria": ["S1"], "write_scope": ["**"]}]}), encoding="utf-8")
        assert harness.run_af_env(["plan", "submit", str(pf), "--run", s2.run_id], cwd=ctx.path, binary=seam_bin, home=ctx.home, state_root=ctx.state_root).returncode == 0
        assert harness.run_af_env(["continue", "--run", s2.run_id], cwd=ctx.path, binary=seam_bin, home=ctx.home, state_root=ctx.state_root).returncode == 0
        (ws / "work.txt").write_text("work\n", encoding="utf-8")
        harness.run_git(ws, "add", "-A", "-f", "--", "work.txt")
        harness.run_git(ws, "-c", "user.name=w", "-c", "user.email=w@e", "commit", "-q", "-m", "work")
        head = harness.run_git(ws, "rev-parse", "HEAD").stdout.strip()
        recs = harness.ledger_records(ctx.common, s2.run_id)
        inv = [r["payload"].get("to_invocation") or r["payload"].get("invocation") for r in recs if r["type"] in ("node.entered", "edge.taken")][-1]
        att = [r["payload"]["attempt"] for r in recs if r["type"] == "attempt.reserved"][-1]
        plan_rev = [r["payload"]["rev"] for r in recs if r["type"] == "plan.validated"][-1]
        spec_rev = max([r["payload"]["rev"] for r in recs if r["type"] in ("spec.baselined", "spec.delta_confirmed")], default=1)
        scratch = ws / ".agent-flow-scratch"
        scratch.mkdir(exist_ok=True)
        (scratch / "handoff.json").write_text(
            json.dumps(
                {
                    "schema": 1,
                    "binding": {
                        "invocation": inv,
                        "attempt": att,
                        "spec_rev": spec_rev,
                        "plan_rev": plan_rev,
                        "sha": head,
                    },
                    "objective": "k5",
                    "non_goals": [],
                    "decisions": [],
                    "open_decisions": [],
                    "remaining_criteria": [],
                    "blockers": [],
                    "evidence_refs": [],
                    "uncommitted_diff_digest": None,
                }
            ),
            encoding="utf-8",
        )
        return ctx, sroot, s2

    # Part A (normal): paused outside `af continue` at `control.checked:hang` (holding run.lock, before join);
    # `abort` killed after `abort.intent_written` -> guard/reconcile evicts cont_a under `run.lock`, logs
    # `reconcile.emptied`, and converges to P1a–P3 within 30s!
    ctx_a, sroot_a, run_a = _setup_verify_ready("empty_under_lock_a")
    fl_a = tmp_path / "empty_under_lock_a" / "fault.log"
    fl_a2 = tmp_path / "empty_under_lock_a" / "reconcile_fault.log"
    cont_a: subprocess.Popen[str] | None = None
    try:
        cont_a = harness.popen_af_env(
            ["continue", "--run", run_a.run_id],
            cwd=ctx_a.path,
            binary=seam_bin,
            home=ctx_a.home,
            state_root=ctx_a.state_root,
            env=_merged_test_env(
                {"AF_TEST_FAULT": "control.checked:hang", "AF_TEST_FAULT_LOG": str(fl_a)}
            ),
        )
        harness.wait_fault(fl_a, "control.checked", timeout=15.0)
        _wait_stopped(cont_a.pid)

        t0 = time.monotonic()
        ab_a = harness.run_af_env(
            ["abort", "--run", run_a.run_id],
            cwd=ctx_a.path,
            binary=seam_bin,
            home=ctx_a.home,
            state_root=ctx_a.state_root,
            env=_merged_test_env(
                {
                    "AF_TEST_FAULT": "abort.intent_written:kill",
                    "AF_TEST_FAULT_LOG": str(fl_a2),
                    "AF_TEST_DISABLE": "sup_watch,timer,sweep",
                }
            ),
        )
        assert ab_a.returncode != 0
        _wait_p1_to_p3(
            seam_bin,
            ctx_a,
            sroot_a,
            run_a.run_id,
            Path(run_a.ws_path),
            [cont_a.pid],
            timeout_s=30.0,
        )
        elapsed_a = time.monotonic() - t0
        assert elapsed_a <= 30.0, f"Part A exceeded 30s: {elapsed_a:.2f}s"
        harness.wait_fault(fl_a2, "reconcile.emptied", timeout=5.0)
        cont_a.wait(timeout=10)
    finally:
        _kill_proc(cont_a)
        _stop_timer_unit(run_a.run_id)
        harness.cleanup_scope_root(sroot_a)

    # Part B (D2F / Model 8 #63): isolate ONLY `empty_under_lock,lock_evidence` (plus `guard,timer,sweep`
    # for determinism, NEVER bypassing §5.2(1) post-join recheck or Drop handover!).
    ctx_b, sroot_b, run_b = _setup_verify_ready("empty_under_lock_b")
    fl_b = tmp_path / "empty_under_lock_b" / "fault.log"
    cont_b: subprocess.Popen[str] | None = None
    try:
        # Ensure `<scope_root>/run-<run_b>` actually exists on disk before `cont_b` pauses at
        # `control.checked:hang`, so `rec_b` (empty_under_lock disabled) must actively delete it
        # and woken `cont_b` then recreates it!
        prime = harness.run_af_env(
            ["continue", "--run", run_b.run_id],
            cwd=ctx_b.path,
            binary=seam_bin,
            home=ctx_b.home,
            state_root=ctx_b.state_root,
            env=_merged_test_env({"AF_TEST_FAULT": "verify.unlocked:fail"}),
        )
        assert prime.returncode != 0
        assert (sroot_b / f"run-{run_b.run_id}").is_dir()
        cont_b = harness.popen_af_env(
            ["continue", "--run", run_b.run_id],
            cwd=ctx_b.path,
            binary=seam_bin,
            home=ctx_b.home,
            state_root=ctx_b.state_root,
            env=_merged_test_env(
                {
                    "AF_TEST_FAULT": "control.checked:hang",
                    "AF_TEST_FAULT_LOG": str(fl_b),
                }
            ),
        )
        harness.wait_fault(fl_b, "control.checked", timeout=15.0)
        _wait_stopped(cont_b.pid)

        # First with ONLY `lock_evidence` disabled (`empty_under_lock` ENABLED): abort MUST fail
        # lock timeout with exit 4 and keep `<scope_root>/run-<run>` intact!
        ab_safe = harness.run_af_env(
            ["abort", "--run", run_b.run_id],
            cwd=ctx_b.path,
            binary=seam_bin,
            home=ctx_b.home,
            state_root=ctx_b.state_root,
            env=_merged_test_env(
                {
                    "AF_TEST_DISABLE": "lock_evidence,guard,timer,sweep",
                    "AF_TEST_LOCK_DEADLINE_S": "1",
                }
            ),
        )
        assert ab_safe.returncode == 4, ab_safe.stdout + ab_safe.stderr
        assert _pid_alive(cont_b.pid)
        assert (sroot_b / f"run-{run_b.run_id}").is_dir()

        # Now run `af reconcile` with `empty_under_lock,lock_evidence` disabled: lockless Step 1
        # emptiness bypasses lock confirmation -> scope deleted while cont_b still holds `run.lock`
        # AND `run.aborted` is NOT in ledger (P1a/P2/P3 all fail before SIGCONT)!
        rec_b = harness.run_af_env(
            ["reconcile", "--run", run_b.run_id],
            cwd=ctx_b.path,
            binary=seam_bin,
            home=ctx_b.home,
            state_root=ctx_b.state_root,
            env=_merged_test_env(
                {
                    "AF_TEST_DISABLE": "empty_under_lock,lock_evidence,guard,timer,sweep",
                    "AF_TEST_LOCK_DEADLINE_S": "1",
                }
            ),
        )
        assert rec_b.returncode == 0, rec_b.stdout + rec_b.stderr
        assert _pid_alive(cont_b.pid)
        lock_file = ctx_b.common / "agent-flow" / "runs" / run_b.run_id / "ledger.lock"
        with lock_file.open("rb") as lf:
            locked_by_cont = False
            try:
                fcntl.flock(lf.fileno(), fcntl.LOCK_EX | fcntl.LOCK_NB)
                fcntl.flock(lf.fileno(), fcntl.LOCK_UN)
            except BlockingIOError:
                locked_by_cont = True
            assert locked_by_cont, "cont_b must still hold run.lock!"
        assert not (sroot_b / f"run-{run_b.run_id}").exists(), (
            "disabled empty_under_lock must have bypassed lock check and removed scope!"
        )
        assert not any(
            r["type"] == "run.aborted" for r in harness.ledger_records(ctx_b.common, run_b.run_id)
        ), "run.aborted must NOT have been promoted!"

        # After SIGCONT: cont_b joins & recreates `<scope_root>/run-<run>` (P1b fail!), then §5.2(1)
        # post-join recheck refuses admission (exit 2, `run_not_live`) -> verify dir is NOT created (#63)!
        os.kill(cont_b.pid, signal.SIGCONT)
        out_b, err_b = cont_b.communicate(timeout=15)
        assert cont_b.returncode == 2, out_b + err_b
        assert "run_not_live" in (out_b + err_b), out_b + err_b
        assert (sroot_b / f"run-{run_b.run_id}").exists(), (
            "expected woken cont_b to recreate run-<run> scope dir before §5.2(1) post-join recheck (P1b)"
        )
        verify_created = list((ctx_b.state_root / "verify").glob(f"*/{run_b.run_id}"))
        assert not verify_created, (
            f"expected §5.2(1) post-join recheck to block verify creation, got {verify_created}"
        )
    finally:
        _kill_proc(cont_b)
        _stop_timer_unit(run_b.run_id)
        harness.cleanup_repo_scopes(ctx_b, binary=seam_bin)
        harness.cleanup_scope_root(sroot_b)


# ---------------------------------------------------------------------------
# 24. test_timer_unit_name_uses_full_run_id
# ---------------------------------------------------------------------------
def test_timer_unit_name_uses_full_run_id(tmp_path: Path) -> None:
    seam_bin = harness.seam_af_bin()
    ctx, sroot, run_1 = _setup_scoped_run(tmp_path, binary=seam_bin, subdir="timer_full_uuid")
    run_2 = harness.start_run(ctx, binary=seam_bin)
    if run_1.run_id[:8] != run_2.run_id[:8]:
        # Crossed a 65.536s UUIDv7 prefix boundary between start calls: start a 3rd run right away.
        run_1 = run_2
        run_2 = harness.start_run(ctx, binary=seam_bin)
    s19 = _systemctl_is_running()
    try:
        for run in (run_1, run_2):
            ab = harness.run_af_env(
                ["abort", "--run", run.run_id],
                cwd=ctx.path,
                binary=seam_bin,
                home=ctx.home,
                state_root=ctx.state_root,
                env=_merged_test_env(
                    {
                        "AF_TEST_FAULT": "abort.intent_written:kill",
                        "AF_TEST_DISABLE": "guard,sup_watch,sweep",
                    }
                ),
            )
            assert ab.returncode != 0

        t1_file = ctx.common / "agent-flow" / "runs" / run_1.run_id / "timer.unit"
        t2_file = ctx.common / "agent-flow" / "runs" / run_2.run_id / "timer.unit"
        if s19:
            assert t1_file.is_file() and t2_file.is_file()
            u1 = t1_file.read_text(encoding="utf-8").strip()
            u2 = t2_file.read_text(encoding="utf-8").strip()
            assert len(run_1.run_id) == 36 and len(run_2.run_id) == 36
            assert run_1.run_id[:8] == run_2.run_id[:8], (
                f"runs should share 65.5s UUIDv7 prefix to prove full-UUID disambiguation: {run_1.run_id} vs {run_2.run_id}"
            )
            assert u1 == f"afdesk-reconcile-{run_1.run_id}", f"expected full 36-char UUID, got {u1!r}"
            assert u2 == f"afdesk-reconcile-{run_2.run_id}", f"expected full 36-char UUID, got {u2!r}"
            assert u1 != u2
            assert _is_timer_active(u1), f"timer {u1} is not active"
            assert _is_timer_active(u2), f"timer {u2} is not active"
        else:
            assert not t1_file.exists() and not t2_file.exists()

        # Also assert CLI validation: non-UUIDv7 -> exit 2; missing UUIDv7 -> converged=False, exit 4 (#179 M20, #180 m7);
        # bare `af reconcile` defaults to `--all`; public & `--internal-rearm-timer` reject in-scope callers (#189 #18, B6).
        bad_run = harness.run_af_env(
            ["reconcile", "--run", "not-a-uuid"],
            cwd=ctx.path,
            binary=seam_bin,
            home=ctx.home,
            state_root=ctx.state_root,
        )
        assert bad_run.returncode == 2, bad_run.stdout + bad_run.stderr
        missing_run = harness.run_af_env(
            ["reconcile", "--run", "0192f3a4-5b6c-7001-8000-000000000000"],
            cwd=ctx.path,
            binary=seam_bin,
            home=ctx.home,
            state_root=ctx.state_root,
        )
        assert missing_run.returncode == 4, missing_run.stdout + missing_run.stderr
        mbody = json.loads(missing_run.stdout)
        assert mbody["converged"] is False and mbody["desired"] == "unknown", mbody

        # Public `af reconcile --all` / `--run` and `--internal-rearm-timer` inside worker scope -> exit 2!
        run_live = harness.start_run(ctx, binary=seam_bin)
        try:
            in_scope_pub = harness.run_af_env(
                [
                    "scope", "exec", "--run", run_live.run_id, "--role", "worker", "--task", "t1", "--attempt", "1",
                    "--", str(seam_bin), "reconcile", "--all",
                ],
                cwd=ctx.path,
                binary=seam_bin,
                home=ctx.home,
                state_root=ctx.state_root,
            )
            assert in_scope_pub.returncode == 2, in_scope_pub.stdout + in_scope_pub.stderr
            assert "in_scope" in (in_scope_pub.stdout + in_scope_pub.stderr)

            in_scope_rearm = harness.run_af_env(
                [
                    "scope", "exec", "--run", run_live.run_id, "--role", "worker", "--task", "t1", "--attempt", "1",
                    "--", str(seam_bin), "reconcile", "--internal-rearm-timer", "--run", run_1.run_id,
                ],
                cwd=ctx.path,
                binary=seam_bin,
                home=ctx.home,
                state_root=ctx.state_root,
            )
            assert in_scope_rearm.returncode == 2, in_scope_rearm.stdout + in_scope_rearm.stderr
            assert "in_scope" in (in_scope_rearm.stdout + in_scope_rearm.stderr)
        finally:
            harness.run_af_env(
                ["abort", "--run", run_live.run_id],
                cwd=ctx.path,
                binary=seam_bin,
                home=ctx.home,
                state_root=ctx.state_root,
            )
            _stop_timer_unit(run_live.run_id)

        if s19:
            # Verify real service timer re-registration (`--internal-rearm-timer --already-detached` +
            # `KillMode=process`) and the 20-rearm cap (#189 #12, #20, #190 M1)!
            run_1_dir = ctx.common / "agent-flow" / "runs" / run_1.run_id
            _stop_timer_unit(run_1.run_id)
            srun = shutil.which("systemd-run")
            assert srun is not None
            arm_env = os.environ.copy()
            if not arm_env.get("XDG_RUNTIME_DIR"):
                uid = os.geteuid()
                if Path(f"/run/user/{uid}").exists():
                    arm_env["XDG_RUNTIME_DIR"] = f"/run/user/{uid}"
            subprocess.run(["systemctl", "--user", "reset-failed", f"{u1}", f"afdesk-reconcile-{run_1.run_id}.service"], capture_output=True, env=arm_env, timeout=5)
            reg = subprocess.run(
                [
                    srun,
                    "--user",
                    "--quiet",
                    "--collect",
                    "--property=KillMode=process",
                    "--on-active=1",
                    "--timer-property=AccuracySec=1s",
                    "--unit",
                    f"afdesk-reconcile-{run_1.run_id}",
                    f"--working-directory={ctx.path}",
                    f"--setenv=AGENT_FLOW_STATE_ROOT={ctx.state_root}",
                    f"--setenv=HOME={ctx.home}",
                    "--setenv=AF_TEST_FAULT=reconcile.read:fail",
                    "--setenv=AF_TEST_DISABLE=guard,sup_watch,sweep",
                    "--",
                    str(seam_bin),
                    "reconcile",
                    "--run",
                    run_1.run_id,
                    "--rearm",
                    "--timeout",
                    "1",
                ],
                capture_output=True,
                text=True,
                env=arm_env,
                timeout=10,
            )
            assert reg.returncode == 0, reg.stdout + reg.stderr
            harness.wait_until(
                lambda: (
                    (run_1_dir / "reconcile.rearm").is_file() and _is_timer_active(u1),
                    f"waiting for real service rearm to re-register {u1}",
                ),
                timeout_s=15.0,
                interval_s=0.1,
            )
            # Drive rearm counter up to 20, stop timer, and prove 21st `--rearm` AND direct
            # `--internal-rearm-timer` both refuse to re-arm past 20!
            for _ in range(25):
                cur_cnt = int((run_1_dir / "reconcile.rearm").read_text(encoding="utf-8").strip())
                if cur_cnt >= 20:
                    break
                r_step = harness.run_af_env(
                    ["reconcile", "--run", run_1.run_id, "--rearm"],
                    cwd=ctx.path,
                    binary=seam_bin,
                    home=ctx.home,
                    state_root=ctx.state_root,
                    env=_merged_test_env(
                        {
                            "AF_TEST_FAULT": "reconcile.read:fail",
                            "AF_TEST_DISABLE": "guard,sup_watch,sweep",
                        }
                    ),
                )
                assert r_step.returncode == 4, r_step.stdout + r_step.stderr
            assert int((run_1_dir / "reconcile.rearm").read_text(encoding="utf-8").strip()) == 20
            _stop_timer_unit(run_1.run_id)
            assert not _is_timer_active(u1)

            r_21 = harness.run_af_env(
                ["reconcile", "--run", run_1.run_id, "--rearm"],
                cwd=ctx.path,
                binary=seam_bin,
                home=ctx.home,
                state_root=ctx.state_root,
                env=_merged_test_env(
                    {
                        "AF_TEST_FAULT": "reconcile.read:fail",
                        "AF_TEST_DISABLE": "guard,sup_watch,sweep",
                    }
                ),
            )
            assert r_21.returncode == 4
            assert not _is_timer_active(u1), "21st --rearm MUST NOT re-activate timer past REARM_CAP=20"

            helper_22 = harness.run_af_env(
                ["reconcile", "--internal-rearm-timer", "--run", run_1.run_id],
                cwd=ctx.path,
                binary=seam_bin,
                home=ctx.home,
                state_root=ctx.state_root,
            )
            assert helper_22.returncode != 0, helper_22.stdout + helper_22.stderr
            assert not _is_timer_active(u1), "--internal-rearm-timer MUST NOT bypass REARM_CAP=20"

        # Bare `af reconcile` defaults to `--all` (#189 #18).
        bare = harness.run_af_env(
            ["reconcile"],
            cwd=ctx.path,
            binary=seam_bin,
            home=ctx.home,
            state_root=ctx.state_root,
        )
        assert bare.returncode == 0, bare.stdout + bare.stderr
        assert json.loads(bare.stdout)["desired"] == "all", bare.stdout
    finally:
        _stop_timer_unit(run_1.run_id)
        _stop_timer_unit(run_2.run_id)
        for run in (run_1, run_2):
            harness.run_af_env(
                ["reconcile", "--run", run.run_id],
                cwd=ctx.path,
                binary=seam_bin,
                home=ctx.home,
                state_root=ctx.state_root,
            )
        harness.cleanup_scope_root(sroot)


# ---------------------------------------------------------------------------
# 25. test_guard_reconciles_when_spawner_stopped_at_intent_written
# ---------------------------------------------------------------------------
def test_guard_reconciles_when_spawner_stopped_at_intent_written(tmp_path: Path) -> None:
    seam_bin = harness.seam_af_bin()
    ctx, sroot, started = _setup_scoped_run(tmp_path, binary=seam_bin, subdir="guard_stopped_spawner")
    task, att = _advance_to_attempt(ctx, started.run_id, seam_bin)
    report = tmp_path / "guard_stopped_spawner" / "worker.json"
    status_file = tmp_path / "guard_stopped_spawner" / "status.jsonl"
    fault_log = tmp_path / "guard_stopped_spawner" / "fault.log"
    wproc = _spawn_worker(
        ctx,
        started.run_id,
        task,
        att,
        binary=seam_bin,
        worker_args=["--report", str(report)],
        status_file=status_file,
        extra_env={"AF_TEST_DISABLE": "sup_watch"},
    )
    ab_proc = None
    try:
        winfo = _wait_worker_report(report, wproc)
        wpid = int(winfo["pid"])

        # SIGSTOP foreground `af abort` right after `abort.intent_written`; ONLY guard is active!
        ab_proc = harness.popen_af_env(
            ["abort", "--run", started.run_id],
            cwd=ctx.path,
            binary=seam_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env=_merged_test_env(
                {
                    "AF_TEST_FAULT": "abort.intent_written:hang",
                    "AF_TEST_FAULT_LOG": str(fault_log),
                    "AF_TEST_DISABLE": "sup_watch,timer,sweep",
                }
            ),
        )
        harness.wait_fault(fault_log, "abort.intent_written", timeout=15.0)
        _wait_stopped(ab_proc.pid)

        # Even while spawner remains SIGSTOP'd (alive, NOT dead), guard MUST NOT wait 120s:
        # it converges worker/scope/claim/ledger promptly (<15s) while staying alive until spawner exits!
        claim_path = ctx.path / ".agent-flow" / "runs" / started.run_id / "active"

        def _converged_except_actors() -> tuple[bool, str]:
            ok_p1a, why_p1a = harness.p1a_members_dead([wpid], sroot / f"run-{started.run_id}")
            if not ok_p1a:
                return False, f"P1a: {why_p1a}"
            ok_p1b, why_p1b = harness.p1b_scope_and_cwd_clear(sroot, started.run_id, started.ws_path)
            if not ok_p1b:
                return False, f"P1b: {why_p1b}"
            if claim_path.exists():
                return False, "claim still exists"
            ok_p3, why_p3 = harness.p3_ledger_aborted(
                seam_bin, ctx.path, ctx.common, started.run_id, state_root=ctx.state_root, home=ctx.home
            )
            if not ok_p3:
                return False, f"P3: {why_p3}"
            return True, "ok"

        harness.wait_until(_converged_except_actors, timeout_s=15.0, interval_s=0.1)
        gpid_file = ctx.common / "agent-flow" / "runs" / started.run_id / "guard.pid"
        assert gpid_file.is_file(), "guard must stay alive while spawner is still alive"
        gpid = int(json.loads(gpid_file.read_text(encoding="utf-8"))["pid"])
        assert _pid_alive(gpid), f"guard {gpid} exited before spawner terminated"

        # Kill stopped spawner -> guard exits cleanly and full P1a-P3 converges.
        ab_proc.kill()
        ab_proc.wait(timeout=10)
        _wait_p1_to_p3(seam_bin, ctx, sroot, started.run_id, Path(started.ws_path), [wpid], timeout_s=15.0)
        wproc.wait(timeout=10)
    finally:
        _kill_proc(ab_proc)
        _kill_proc(wproc)
        gpid_file = ctx.common / "agent-flow" / "runs" / started.run_id / "guard.pid"
        if gpid_file.is_file():
            try:
                gmeta = json.loads(gpid_file.read_text(encoding="utf-8"))
                if isinstance(gmeta.get("pid"), int) and isinstance(gmeta.get("start_time"), int):
                    _safe_kill_pid(int(gmeta["pid"]), int(gmeta["start_time"]), signal.SIGKILL)
            except Exception:
                pass
        _stop_timer_unit(started.run_id)
        harness.cleanup_scope_root(sroot)


# ---------------------------------------------------------------------------
# 26. test_reconcile_converges_when_live_guard_holds_lock
# ---------------------------------------------------------------------------
def test_reconcile_converges_when_live_guard_holds_lock(tmp_path: Path) -> None:
    seam_bin = harness.seam_af_bin()
    ctx, sroot, started = _setup_scoped_run(tmp_path, binary=seam_bin, subdir="reconcile_live_guard")
    task, att = _advance_to_attempt(ctx, started.run_id, seam_bin)
    report = tmp_path / "reconcile_live_guard" / "worker.json"
    status_file = tmp_path / "reconcile_live_guard" / "status.jsonl"
    fault_log = tmp_path / "reconcile_live_guard" / "fault.log"
    wproc = _spawn_worker(
        ctx,
        started.run_id,
        task,
        att,
        binary=seam_bin,
        worker_args=["--report", str(report)],
        status_file=status_file,
        extra_env={"AF_TEST_DISABLE": "sup_watch"},
    )
    ab_proc = None
    try:
        winfo = _wait_worker_report(report, wproc)
        wpid = int(winfo["pid"])

        # Pause `af abort` after `abort.intent_written` (with guard + timer armed); guard finishes
        # Steps 0-7 and stays live holding `guard.lock` because spawner `ab_proc` has not exited yet.
        ab_proc = harness.popen_af_env(
            ["abort", "--run", started.run_id],
            cwd=ctx.path,
            binary=seam_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env=_merged_test_env(
                {
                    "AF_TEST_FAULT": "abort.intent_written:hang",
                    "AF_TEST_FAULT_LOG": str(fault_log),
                    "AF_TEST_DISABLE": "sup_watch",
                }
            ),
        )
        harness.wait_fault(fault_log, "abort.intent_written", timeout=15.0)
        _wait_stopped(ab_proc.pid)

        def _ready_with_live_guard() -> tuple[bool, str]:
            ok_p1b, why_p1b = harness.p1b_scope_and_cwd_clear(sroot, started.run_id, started.ws_path)
            if not ok_p1b:
                return False, f"P1b: {why_p1b}"
            ok_p3, why_p3 = harness.p3_ledger_aborted(
                seam_bin, ctx.path, ctx.common, started.run_id, state_root=ctx.state_root, home=ctx.home
            )
            if not ok_p3:
                return False, f"P3: {why_p3}"
            gpid_file = ctx.common / "agent-flow" / "runs" / started.run_id / "guard.pid"
            if not gpid_file.is_file():
                return False, "guard.pid missing"
            gpid = int(json.loads(gpid_file.read_text(encoding="utf-8"))["pid"])
            if not _pid_alive(gpid):
                return False, f"guard {gpid} not alive"
            return True, "ok"

        harness.wait_until(_ready_with_live_guard, timeout_s=15.0, interval_s=0.1)

        # `af reconcile --run <id>` MUST converge (`rc == 0`, `converged == True`) by cleaning up
        # the redundant live guard & timer instead of failing with `guard_lock_held*` (`rc == 4`).
        rec = harness.run_af_env(
            ["reconcile", "--run", started.run_id],
            cwd=ctx.path,
            binary=seam_bin,
            home=ctx.home,
            state_root=ctx.state_root,
        )
        assert rec.returncode == 0, rec.stdout + rec.stderr
        body = json.loads(rec.stdout)
        assert body["converged"] is True, body
        assert body["pending"] == [], body
        assert not list((ctx.common / "agent-flow" / "runs" / started.run_id).glob("*.owner"))

        _wait_p1_to_p3(seam_bin, ctx, sroot, started.run_id, Path(started.ws_path), [wpid], timeout_s=15.0)
        wproc.wait(timeout=10)
    finally:
        _kill_proc(ab_proc)
        _kill_proc(wproc)
        gpid_file = ctx.common / "agent-flow" / "runs" / started.run_id / "guard.pid"
        if gpid_file.is_file():
            try:
                gmeta = json.loads(gpid_file.read_text(encoding="utf-8"))
                if isinstance(gmeta.get("pid"), int) and isinstance(gmeta.get("start_time"), int):
                    _safe_kill_pid(int(gmeta["pid"]), int(gmeta["start_time"]), signal.SIGKILL)
            except Exception:
                pass
        _stop_timer_unit(started.run_id)
        harness.cleanup_scope_root(sroot)
