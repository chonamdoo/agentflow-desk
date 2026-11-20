"""K6 acceptance tests: `af abort` rewrite, commit gate, bounded lock deadlines,
and §6.5 flock holder eviction.

Covers all 23 tests in SPEC/M0.md §4 K6 (L339-361) and CONTRACTS.md §2.3, §3.5,
§5.3(2), §6.4-§6.6, §12. Strictly P6 pure (zero direct writes to ledger/intent/
markers/claims/cgroup) and zero skip/xfail.
"""

from __future__ import annotations

import json
import os
import shutil
import signal
import subprocess
import sys
import tempfile
import time
from pathlib import Path

import pytest

sys.path.insert(0, str(Path(__file__).resolve().parent))
import harness
import session_driver

FAKE_WORKER = Path(__file__).resolve().parent / "fake_worker.py"
HUMAN_ENV = {"AF_HUMAN_SURFACE": "1"}
DEFAULT_TASK = "t1"


def _merged_test_env(
    overrides: dict[str, str | None] | None = None,
) -> dict[str, str | None]:
    """Merge comma-separated AF_TEST_DISABLE flags so outer D2F disables stay active."""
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
        proc.wait(timeout=5)
    except Exception:
        pass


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


def _cleanup_run_scope_pids(sroot: Path, run_id: str | None) -> None:
    if not run_id:
        return
    _stop_timer_unit(run_id)
    run_scope = sroot / f"run-{run_id}"
    if not run_scope.exists():
        return
    for pfile in run_scope.rglob("cgroup.procs"):
        try:
            for line in pfile.read_text(encoding="utf-8", errors="replace").splitlines():
                line = line.strip()
                if line.isdigit():
                    pid = int(line)
                    try:
                        os.kill(pid, signal.SIGCONT)
                        os.kill(pid, signal.SIGKILL)
                    except OSError:
                        pass
        except OSError:
            pass


def _run_dir(common: Path, run_id: str) -> Path:
    return common / "agent-flow" / "runs" / run_id


def _board_run_row(
    binary: Path,
    ctx: harness.RepoContext,
    run_id: str,
    extra_env: dict[str, str | None] | None = None,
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


def _setup_scoped_run(
    tmp_path: Path,
    *,
    binary: Path,
    subdir: str = "case",
    install_args: tuple[str, ...] = ("--ci",),
    spec_text: str = harness.DEFAULT_SPEC,
    extra_env: dict[str, str | None] | None = None,
    with_reviewers: bool = False,
) -> tuple[harness.RepoContext, Path, harness.RunResult, dict[str, str | None]]:
    base = tmp_path / subdir
    base.mkdir(parents=True, exist_ok=True)
    files: dict[str, str | bytes] | None = None
    eff_install_args = list(install_args)
    profile: str | None = None
    if with_reviewers:
        fixtures = harness.write_fixture_reviewers(base / "fixture-bin", {})
        files = {
            "gate.py": harness.PASS_GATE_SCRIPT,
            ".agent-flow/profiles/fixture.yaml": harness.FIXTURE_PROFILE_YAML,
        }
        eff_install_args.extend(
            [
                "--toolchain",
                f"claude={fixtures['claude']}",
                "--toolchain",
                f"codex={fixtures['codex']}",
            ]
        )
        profile = "fixture"
    ctx = harness.new_repo(
        base / "repo",
        files=files,
        binary=binary,
        state_root=base / "state",
        home=base / "home",
        install_args=eff_install_args,
    )
    env: dict[str, str | None] = dict(extra_env or {})
    sroot = harness.scope_root(home=ctx.home, state_root=ctx.state_root, binary=binary)
    started = harness.start_run(
        ctx,
        binary=binary,
        composition=harness.DEFAULT_COMPOSITION,
        profile=profile,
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
            return False, f"worker exited early rc={proc.returncode} out={out} err={err}"
        return False, f"waiting for {report_path}"

    harness.wait_until(_pred, timeout_s=timeout_s)
    return data


def _read_status_lines(status_file: Path) -> list[dict]:
    if not status_file.is_file():
        return []
    out = []
    for line in status_file.read_text(encoding="utf-8", errors="replace").splitlines():
        line = line.strip()
        if line:
            out.append(json.loads(line))
    return out


def _wait_fault_count(
    log_path: Path, point: str, min_count: int, timeout: float = 15.0
) -> list[harness.FaultHit]:
    hits: list[harness.FaultHit] = []

    def _pred() -> tuple[bool, str]:
        nonlocal hits
        if not log_path.is_file():
            return False, f"{log_path} missing"
        found: list[harness.FaultHit] = []
        for line in log_path.read_text(encoding="utf-8", errors="replace").splitlines():
            parts = line.split()
            if len(parts) == 3 and parts[0] == point:
                found.append(harness.FaultHit(parts[0], int(parts[1]), int(parts[2])))
        hits = found
        if len(found) >= min_count:
            return True, "ok"
        return False, f"count({point})={len(found)} < {min_count}"

    harness.wait_until(_pred, timeout_s=timeout, interval_s=0.02)
    return hits


def _assert_p1_to_p3(
    binary: Path,
    ctx: harness.RepoContext,
    sroot: Path,
    run_id: str,
    ws_path: Path,
    pids: list[int],
) -> None:
    scope_dir = sroot / f"run-{run_id}"
    ok1a, why1a = harness.p1a_members_dead(pids, scope_dir)
    assert ok1a, why1a
    ok1b, why1b = harness.p1b_scope_and_cwd_clear(sroot, run_id, ws_path)
    assert ok1b, why1b
    ok2, why2 = harness.p2_no_residue(ctx.common, ctx.state_root, run_id, leader=ctx.path)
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


def _proc_locks_entries_for(path: Path) -> list[tuple[int, str]]:
    """Return [(pid, dev_ino)] from /proc/locks matching `path` (read-only)."""
    st = os.stat(path)
    major = os.major(st.st_dev)
    minor = os.minor(st.st_dev)
    ino = st.st_ino
    target = f"{major:02x}:{minor:02x}:{ino}"
    out: list[tuple[int, str]] = []
    for line in Path("/proc/locks").read_text(encoding="utf-8", errors="replace").splitlines():
        parts = line.split()
        if len(parts) < 6 or parts[1] != "FLOCK":
            continue
        if parts[4].isdigit() and parts[5] == target:
            out.append((int(parts[4]), parts[5]))
    return out


def _drive_up_to_handoff_committed(
    ctx: harness.RepoContext,
    run_id: str,
    ws_path: Path,
    binary: Path,
    base_env: dict[str, str | None],
) -> None:
    """Drive via session_driver helper verbs to executing + committed flag.txt + handoff.json."""
    if (ws_path / ".agent-flow" / "spec.md").is_file():
        dirty = session_driver._git(ws_path, "status", "--porcelain", "--", ".agent-flow/spec.md")
        if dirty:
            harness.run_git(ws_path, "add", "-f", "--", ".agent-flow/spec.md")
            harness.run_git(
                ws_path, "-c", "user.name=w", "-c", "user.email=w@e", "commit", "-q", "-m", "spec"
            )

    r1 = harness.run_af_env(
        ["continue", "--run", run_id],
        cwd=ws_path,
        binary=binary,
        home=ctx.home,
        state_root=ctx.state_root,
        env=_merged_test_env(base_env),
    )
    assert r1.returncode == 0, r1.stdout + r1.stderr

    meta_plan = session_driver._render_binding_metadata(
        ctx.common, run_id, expected_phase="planned"
    )
    plan_file = ws_path / ".agent-flow-scratch" / f"plan-{run_id}.json"
    plan_file.parent.mkdir(parents=True, exist_ok=True)
    plan_file.write_text(
        json.dumps(
            {
                "schema": 1,
                "spec_rev": meta_plan["spec_rev"],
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
        cwd=ws_path,
        binary=binary,
        home=ctx.home,
        state_root=ctx.state_root,
        env=_merged_test_env(base_env),
    )
    assert r2.returncode == 0, r2.stdout + r2.stderr
    plan_file.unlink(missing_ok=True)

    r3 = harness.run_af_env(
        ["continue", "--run", run_id],
        cwd=ws_path,
        binary=binary,
        home=ctx.home,
        state_root=ctx.state_root,
        env=_merged_test_env(base_env),
    )
    assert r3.returncode == 0, r3.stdout + r3.stderr

    (ws_path / "flag.txt").write_text("x\n", encoding="utf-8")
    harness.run_git(ws_path, "add", "-f", "--", "flag.txt")
    harness.run_git(
        ws_path, "-c", "user.name=w", "-c", "user.email=w@e", "commit", "-q", "-m", "work"
    )
    meta_work = session_driver._render_binding_metadata(
        ctx.common, run_id, expected_phase="executing"
    )
    (ws_path / ".agent-flow-scratch").mkdir(parents=True, exist_ok=True)
    (ws_path / ".agent-flow-scratch" / "handoff.json").write_text(
        json.dumps(session_driver._handoff_doc(ws_path, meta_work)),
        encoding="utf-8",
    )


# ---------------------------------------------------------------------------
# 1. test_abort_happy
# ---------------------------------------------------------------------------
def test_abort_happy(tmp_path: Path) -> None:
    ok_p6, why_p6 = harness.p6_harness_no_direct_writes()
    assert ok_p6, why_p6

    af_bin = harness.seam_af_bin()
    ctx, sroot, started, _ = _setup_scoped_run(tmp_path, binary=af_bin)
    run_id = started.run_id
    assert run_id and started.ws_path
    report = tmp_path / "worker.json"
    status_file = tmp_path / "worker.status"
    sup = None
    pids: list[int] = []
    try:
        sup = _spawn_worker(
            ctx,
            run_id,
            binary=af_bin,
            worker_args=[
                "--ignore-term",
                "--setsid-children",
                "3",
                "--report",
                str(report),
            ],
            status_file=status_file,
        )
        data = _wait_worker_report(report, sup)
        pids = list(data["all_pids"])
        assert len(pids) == 4, data

        t0 = time.monotonic()
        ab = harness.run_af_env(
            ["abort", "--run", run_id, "--cause", "user"],
            cwd=ctx.path,
            binary=af_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env=_merged_test_env(),
            timeout=25.0,
        )
        elapsed = time.monotonic() - t0
        assert ab.returncode == 0, f"rc={ab.returncode} out={ab.stdout} err={ab.stderr}"
        assert elapsed < 20.0, f"abort took {elapsed:.2f}s >= 20s"

        sup.wait(timeout=10.0)
        _assert_p1_to_p3(af_bin, ctx, sroot, run_id, started.ws_path, pids)

        recs = harness.ledger_records(ctx.common, run_id)
        last = recs[-1]
        assert last["type"] == "run.aborted", last
        assert last["payload"].get("via") in ("command", "promotion"), last

        # Also confirm `af abort --cause user` writes `via: "command"` when abort wins Step 5:
        ctx_cmd, sroot_cmd, st_cmd, _ = _setup_scoped_run(
            tmp_path, binary=af_bin, subdir="cmd_via"
        )
        try:
            ab_cmd = harness.run_af_env(
                ["abort", "--run", st_cmd.run_id, "--cause", "user"],
                cwd=ctx_cmd.path,
                binary=af_bin,
                home=ctx_cmd.home,
                state_root=ctx_cmd.state_root,
                env=_merged_test_env({"AF_TEST_DISABLE": "guard,timer"}),
                timeout=20.0,
            )
            assert ab_cmd.returncode == 0, ab_cmd.stdout + ab_cmd.stderr
            cmd_last = harness.ledger_records(ctx_cmd.common, st_cmd.run_id)[-1]
            assert cmd_last["type"] == "run.aborted", cmd_last
            assert cmd_last["payload"].get("cause") == "user", cmd_last
            assert cmd_last["payload"].get("via") == "command", cmd_last
        finally:
            _cleanup_run_scope_pids(sroot_cmd, st_cmd.run_id)
            harness.cleanup_scope_root(sroot_cmd)

        expected_len = len(recs)

        def _stim() -> None:
            stim_status = tmp_path / "stim.status"
            r = harness.run_af_env(
                [
                    "scope",
                    "exec",
                    "--run",
                    run_id,
                    "--role",
                    "worker",
                    "--attempt",
                    "2",
                    "--status-file",
                    str(stim_status),
                    "--",
                    "/bin/true",
                ],
                cwd=ctx.path,
                binary=af_bin,
                home=ctx.home,
                state_root=ctx.state_root,
                env=_merged_test_env(),
            )
            ok5, why5 = harness.p5_no_failure_record_on_refusal(
                r.returncode,
                r.stdout,
                r.stderr,
                ctx.common,
                run_id,
                verb="scope",
                expected_ledger_len=expected_len,
                expected_codes=("run_not_live",),
                status_file=stim_status,
            )
            assert ok5, why5

        ok4, why4 = harness.p4_stays_dead(
            sroot, run_id, duration_s=4.5, interval_s=1.0, stimulate=_stim
        )
        assert ok4, why4
    finally:
        _cleanup_run_scope_pids(sroot, run_id)
        _kill_proc(sup)
        harness.cleanup_scope_root(sroot)


# ---------------------------------------------------------------------------
# 2. test_intent_is_atomic
# ---------------------------------------------------------------------------
def test_intent_is_atomic(tmp_path: Path) -> None:
    if shutil.which("strace") is None:
        pytest.fail("strace is required for test_intent_is_atomic")
    af_bin = harness.seam_af_bin()
    ctx, sroot, started, _ = _setup_scoped_run(tmp_path, binary=af_bin)
    run_id = started.run_id
    assert run_id
    try:
        env = harness._build_env(
            _merged_test_env({"AF_TEST_DISABLE": "guard,timer"}),
            state_root=ctx.state_root,
            home=ctx.home,
        )
        proc = subprocess.run(
            [
                "strace",
                "-f",
                "-e",
                "trace=linkat",
                "-e",
                "inject=linkat:error=EIO",
                str(af_bin),
                "abort",
                "--run",
                run_id,
            ],
            cwd=ctx.path,
            env=env,
            capture_output=True,
            text=True,
            timeout=20.0,
        )
        assert proc.returncode != 0, proc.stdout + proc.stderr
        intent_file = _run_dir(ctx.common, run_id) / "abort.intent"
        if intent_file.exists():
            raw = intent_file.read_text(encoding="utf-8")
            assert raw.strip(), "abort.intent MUST NEVER be an empty file"
            doc = json.loads(raw)
            assert doc.get("run") == run_id, doc
        else:
            row = _board_run_row(af_bin, ctx, run_id)
            assert row.get("intent_pending") is False, row

        ok = harness.run_af_env(
            ["abort", "--run", run_id],
            cwd=ctx.path,
            binary=af_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env=_merged_test_env(),
        )
        assert ok.returncode == 0, ok.stdout + ok.stderr
    finally:
        _cleanup_run_scope_pids(sroot, run_id)
        harness.cleanup_scope_root(sroot)


# ---------------------------------------------------------------------------
# 3. test_abort_does_not_need_lock
# ---------------------------------------------------------------------------
def test_abort_does_not_need_lock(tmp_path: Path) -> None:
    af_bin = harness.seam_af_bin()
    ctx, sroot, started, _ = _setup_scoped_run(tmp_path, binary=af_bin)
    run_id = started.run_id
    assert run_id and started.ws_path
    report = tmp_path / "worker.json"
    worker_status = tmp_path / "worker.status"
    gate_status = tmp_path / "gate.status"
    cont_log = tmp_path / "cont.fault.log"
    sup = None
    cont_proc = None
    holder_pid = None
    holder_st = None
    try:
        sup = _spawn_worker(
            ctx,
            run_id,
            binary=af_bin,
            worker_args=["--ignore-term", "--setsid-children", "2", "--report", str(report)],
            status_file=worker_status,
            extra_env={"AF_TEST_DISABLE": "lock_evidence"},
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
                }
            ),
        )
        hit = harness.wait_fault(cont_log, "continue.locked", timeout=10.0)
        holder_pid = hit.pid
        holder_st = _proc_start_time(holder_pid)
        _wait_stopped(holder_pid)

        ab = harness.run_af_env(
            ["abort", "--run", run_id],
            cwd=ctx.path,
            binary=af_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env=_merged_test_env({"AF_TEST_DISABLE": "lock_evidence"}),
            timeout=25.0,
        )
        assert ab.returncode == 4, f"rc={ab.returncode} out={ab.stdout} err={ab.stderr}"
        ab_doc = json.loads(ab.stdout.splitlines()[-1])
        assert ab_doc.get("accepted") is True, ab_doc

        row = _board_run_row(af_bin, ctx, run_id, {"AF_TEST_DISABLE": "sweep,guard"})
        assert row.get("intent_pending") is True, row
        harness.wait_until(
            lambda: harness.p1a_members_dead(pids, sroot / f"run-{run_id}"),
            timeout_s=10.0,
            interval_s=0.05,
        )

        gate = harness.run_af_env(
            [
                "scope",
                "exec",
                "--run",
                run_id,
                "--role",
                "worker",
                "--attempt",
                "2",
                "--status-file",
                str(gate_status),
                "--",
                "/bin/true",
            ],
            cwd=ctx.path,
            binary=af_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env=_merged_test_env(),
        )
        assert gate.returncode == 3, gate.stdout + gate.stderr
        slines = _read_status_lines(gate_status)
        assert slines and slines[0].get("code") == "busy", slines

        _safe_kill_pid(holder_pid, holder_st, signal.SIGCONT)
        out, err = cont_proc.communicate(timeout=15.0)
        assert cont_proc.returncode == 2, f"rc={cont_proc.returncode} out={out} err={err}"
        sup.wait(timeout=15.0)

        _wait_p1_to_p3(af_bin, ctx, sroot, run_id, started.ws_path, pids, timeout_s=30.0)
        recs = harness.ledger_records(ctx.common, run_id)
        assert recs[-1]["payload"].get("via") == "promotion", recs[-1]
    finally:
        if holder_pid is not None:
            _safe_kill_pid(holder_pid, holder_st, signal.SIGCONT)
        _kill_proc(cont_proc)
        _kill_proc(sup)
        _cleanup_run_scope_pids(sroot, run_id)
        harness.cleanup_scope_root(sroot)


# ---------------------------------------------------------------------------
# 4. test_abort_kills_lock_holder_with_evidence
# ---------------------------------------------------------------------------
def test_abort_kills_lock_holder_with_evidence(tmp_path: Path) -> None:
    af_bin = harness.seam_af_bin()
    ctx, sroot, started, _ = _setup_scoped_run(tmp_path, binary=af_bin)
    run_id = started.run_id
    assert run_id and started.ws_path
    cont_log = tmp_path / "cont.fault.log"
    cont_proc = None
    try:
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
                }
            ),
        )
        hit = harness.wait_fault(cont_log, "continue.locked", timeout=10.0)
        _wait_stopped(hit.pid)

        ab = harness.run_af_env(
            ["abort", "--run", run_id],
            cwd=ctx.path,
            binary=af_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env=_merged_test_env(),
            timeout=25.0,
        )
        assert ab.returncode == 0, f"rc={ab.returncode} out={ab.stdout} err={ab.stderr}"
        cont_proc.wait(timeout=10.0)
        assert cont_proc.returncode != 0
        _assert_p1_to_p3(af_bin, ctx, sroot, run_id, started.ws_path, [hit.pid])
    finally:
        _kill_proc(cont_proc)
        _cleanup_run_scope_pids(sroot, run_id)
        harness.cleanup_scope_root(sroot)


# ---------------------------------------------------------------------------
# 5. test_holder_kill_checks_dev_and_inode
# ---------------------------------------------------------------------------
def test_holder_kill_checks_dev_and_inode(tmp_path: Path) -> None:
    uid = os.getuid()
    shm_root = Path(tempfile.mkdtemp(prefix="afdesk-devA-", dir="/dev/shm"))
    run_user_dir = Path(f"/run/user/{uid}")
    if not run_user_dir.is_dir() or not os.access(run_user_dir, os.W_OK):
        pytest.fail(f"/run/user/{uid} tmpfs unavailable for st_dev test")
    usr_root = Path(tempfile.mkdtemp(prefix="afdesk-devB-", dir=str(run_user_dir)))

    cont_proc = None
    decoy_proc = None
    sroot = None
    run_id = None
    try:
        p_shm = shm_root / "probe"
        p_usr = usr_root / "probe"
        p_shm.write_text("", encoding="utf-8")
        p_usr.write_text("", encoding="utf-8")
        st_shm = os.stat(p_shm)
        st_usr = os.stat(p_usr)
        assert st_shm.st_dev != st_usr.st_dev, (st_shm.st_dev, st_usr.st_dev)
        p_shm.unlink()
        p_usr.unlink()

        if st_shm.st_ino >= st_usr.st_ino:
            state_base, decoy_base = shm_root, usr_root
        else:
            state_base, decoy_base = usr_root, shm_root

        af_bin = harness.seam_af_bin()
        ctx, sroot, started, _ = _setup_scoped_run(state_base, binary=af_bin, subdir="run")
        run_id = started.run_id
        assert run_id and started.ws_path

        lock_path = _run_dir(ctx.common, run_id) / "ledger.lock"
        target_st = os.stat(lock_path)

        decoy_file: Path | None = None
        for idx in range(50_000):
            cand = decoy_base / f"f_{idx}"
            cand.write_text("", encoding="utf-8")
            cst = os.stat(cand)
            assert cst.st_dev != target_st.st_dev
            if cst.st_ino == target_st.st_ino:
                decoy_file = cand
                break
            cand.unlink()
            if cst.st_ino > target_st.st_ino:
                pytest.fail(
                    f"decoy tmpfs inode {cst.st_ino} overshot target {target_st.st_ino}"
                )
        assert decoy_file is not None, "could not match target inode on second tmpfs"

        decoy_ready = tmp_path / "decoy.ready"
        decoy_proc = subprocess.Popen(
            [
                sys.executable,
                "-c",
                (
                    "import fcntl, os, pathlib, time; "
                    f"fd = os.open({str(decoy_file)!r}, os.O_RDWR); "
                    "fcntl.flock(fd, fcntl.LOCK_EX); "
                    f"pathlib.Path({str(decoy_ready)!r}).write_text('locked'); "
                    "time.sleep(60)"
                ),
            ]
        )
        harness.wait_until(
            lambda: (decoy_ready.is_file(), "waiting decoy flock"), timeout_s=10.0
        )

        cont_log = tmp_path / "cont.fault.log"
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
                }
            ),
        )
        hit = harness.wait_fault(cont_log, "continue.locked", timeout=10.0)
        _wait_stopped(hit.pid)

        ab = harness.run_af_env(
            ["abort", "--run", run_id],
            cwd=ctx.path,
            binary=af_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env=_merged_test_env(),
            timeout=25.0,
        )
        assert ab.returncode == 0, ab.stdout + ab.stderr
        assert _pid_alive(decoy_proc.pid), (
            "decoy holder on different st_dev with matching st_ino MUST NOT be killed"
        )
        cont_proc.wait(timeout=10.0)
        assert cont_proc.returncode != 0
    finally:
        _kill_proc(decoy_proc)
        _kill_proc(cont_proc)
        if sroot is not None and run_id is not None:
            _cleanup_run_scope_pids(sroot, run_id)
            harness.cleanup_scope_root(sroot)
        shutil.rmtree(shm_root, ignore_errors=True)
        shutil.rmtree(usr_root, ignore_errors=True)


# ---------------------------------------------------------------------------
# 6. test_holder_kill_rechecks_after_pidfd
# ---------------------------------------------------------------------------
def test_holder_kill_rechecks_after_pidfd(tmp_path: Path) -> None:
    af_bin = harness.seam_af_bin()
    ctx, sroot, started, _ = _setup_scoped_run(tmp_path, binary=af_bin)
    run_id = started.run_id
    assert run_id and started.ws_path
    cont_log = tmp_path / "cont.fault.log"
    abort_log = tmp_path / "abort.fault.log"
    cont_proc = None
    abort_proc = None
    try:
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
                }
            ),
        )
        cont_hit = harness.wait_fault(cont_log, "continue.locked", timeout=10.0)
        cont_st = _proc_start_time(cont_hit.pid)
        _wait_stopped(cont_hit.pid)

        abort_proc = harness.popen_af_env(
            ["abort", "--run", run_id],
            cwd=ctx.path,
            binary=af_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env=_merged_test_env(
                {
                    "AF_TEST_FAULT": "holder.pidfd_opened:hang",
                    "AF_TEST_FAULT_LOG": str(abort_log),
                }
            ),
        )
        ab_hit = harness.wait_fault(abort_log, "holder.pidfd_opened", timeout=15.0)
        ab_st = _proc_start_time(ab_hit.pid)
        _wait_stopped(ab_hit.pid)

        _safe_kill_pid(cont_hit.pid, cont_st, signal.SIGCONT)
        out, err = cont_proc.communicate(timeout=15.0)
        assert cont_proc.returncode == 2, f"holder rc={cont_proc.returncode} out={out} err={err}"

        _safe_kill_pid(ab_hit.pid, ab_st, signal.SIGCONT)
        ab_out, ab_err = abort_proc.communicate(timeout=20.0)
        assert abort_proc.returncode == 0, f"rc={abort_proc.returncode} out={ab_out} err={ab_err}"
        assert cont_proc.returncode == 2, "holder exited 2 voluntarily (not SIGKILL -9)"
        _assert_p1_to_p3(af_bin, ctx, sroot, run_id, started.ws_path, [cont_hit.pid])
    finally:
        _kill_proc(cont_proc)
        _kill_proc(abort_proc)
        _cleanup_run_scope_pids(sroot, run_id)
        harness.cleanup_scope_root(sroot)


# ---------------------------------------------------------------------------
# 7. test_abort_other_build_holds_lock
# ---------------------------------------------------------------------------
def test_abort_other_build_holds_lock(tmp_path: Path) -> None:
    if shutil.which("strace") is None:
        pytest.fail("strace is required for test_abort_other_build_holds_lock")
    default_bin = harness.default_af_bin()
    seam_bin = harness.seam_af_bin()
    ctx, sroot, started, _ = _setup_scoped_run(
        tmp_path, binary=seam_bin, install_args=(), extra_env=HUMAN_ENV
    )
    run_id = started.run_id
    assert run_id and started.ws_path
    lock_path = _run_dir(ctx.common, run_id) / "ledger.lock"

    holder_proc = None
    af_pid = None
    af_st = None
    try:
        env = harness._build_env(HUMAN_ENV, state_root=ctx.state_root, home=ctx.home)
        holder_proc = subprocess.Popen(
            [
                "strace",
                "-f",
                "-P",
                str(lock_path),
                "-e",
                "trace=flock",
                "-e",
                "inject=flock:signal=SIGSTOP:when=1",
                str(default_bin),
                "decision",
                "answer",
                "d1",
                "--worktree",
                f"int-{run_id}",
                "--text",
                "hi",
            ],
            cwd=started.ws_path,
            env=env,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
        )

        def _lock_held() -> tuple[bool, str]:
            entries = _proc_locks_entries_for(lock_path)
            if entries:
                return True, "ok"
            if holder_proc.poll() is not None:
                o, e = holder_proc.communicate()
                return False, f"default af holder exited early rc={holder_proc.returncode} {o}{e}"
            return False, "waiting for default af to hold ledger.lock"

        harness.wait_until(_lock_held, timeout_s=10.0, interval_s=0.02)
        entries = _proc_locks_entries_for(lock_path)
        af_pid = entries[0][0]
        af_st = _proc_start_time(af_pid)
        _wait_stopped(af_pid)

        ab = harness.run_af_env(
            ["abort", "--run", run_id],
            cwd=ctx.path,
            binary=seam_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env=_merged_test_env(),
            timeout=25.0,
        )
        assert ab.returncode == 0, f"rc={ab.returncode} out={ab.stdout} err={ab.stderr}"
        _assert_p1_to_p3(seam_bin, ctx, sroot, run_id, started.ws_path, [af_pid])
    finally:
        if af_pid is not None:
            _safe_kill_pid(af_pid, af_st, signal.SIGKILL)
        _kill_proc(holder_proc)
        _cleanup_run_scope_pids(sroot, run_id)
        harness.cleanup_scope_root(sroot)


# ---------------------------------------------------------------------------
# 8. test_abort_from_inside_leaf
# ---------------------------------------------------------------------------
def test_abort_from_inside_leaf(tmp_path: Path) -> None:
    af_bin = harness.seam_af_bin()
    ctx, sroot, started, _ = _setup_scoped_run(tmp_path, binary=af_bin)
    run_id = started.run_id
    assert run_id and started.ws_path
    report = tmp_path / "inleaf_report.json"
    worker_status = tmp_path / "worker.status"
    abort_log = tmp_path / "inleaf.abort.log"
    sup = None
    pids: list[int] = []
    try:
        sup = _spawn_worker(
            ctx,
            run_id,
            binary=af_bin,
            worker_args=[
                "--ignore-term",
                "--setsid-children",
                "1",
                "--run",
                run_id,
                "--af-bin",
                str(af_bin),
                "--call",
                f"{af_bin} abort --run {run_id}",
                "--report",
                str(report),
            ],
            status_file=worker_status,
            extra_env={
                "AF_TEST_DISABLE": "guard",
                "AF_TEST_FAULT_LOG": str(abort_log),
            },
        )
        data = _wait_worker_report(report, sup, timeout_s=15.0)
        pids = list(data["all_pids"])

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
                return False, f"supervisor exited before report rc={sup.returncode}"
            return False, "waiting call_exit_code"

        harness.wait_until(_call_finished, timeout_s=15.0, interval_s=0.02)
        final_data = json.loads(report.read_text(encoding="utf-8"))
        assert final_data["call_exit_code"] == 4, final_data

        if abort_log.is_file():
            pts = [ln.split()[0] for ln in abort_log.read_text().splitlines() if ln.strip()]
            assert "abort.frozen" not in pts and "abort.killed" not in pts, pts

        deadline = time.monotonic() + 30.0
        sup.wait(timeout=max(0.5, deadline - time.monotonic()))
        _wait_p1_to_p3(
            af_bin,
            ctx,
            sroot,
            run_id,
            started.ws_path,
            pids,
            timeout_s=max(0.5, deadline - time.monotonic()),
        )
    finally:
        _kill_proc(sup)
        _cleanup_run_scope_pids(sroot, run_id)
        harness.cleanup_scope_root(sroot)


# ---------------------------------------------------------------------------
# 9. test_abort_twice_concurrent
# ---------------------------------------------------------------------------
def test_abort_twice_concurrent(tmp_path: Path) -> None:
    af_bin = harness.seam_af_bin()
    ctx, sroot, started, _ = _setup_scoped_run(tmp_path, binary=af_bin)
    run_id = started.run_id
    assert run_id and started.ws_path
    report = tmp_path / "worker.json"
    worker_status = tmp_path / "worker.status"
    sup = None
    p1 = None
    p2 = None
    try:
        sup = _spawn_worker(
            ctx,
            run_id,
            binary=af_bin,
            worker_args=["--ignore-term", "--setsid-children", "2", "--report", str(report)],
            status_file=worker_status,
        )
        data = _wait_worker_report(report, sup)
        pids = list(data["all_pids"])

        p1 = harness.popen_af_env(
            ["abort", "--run", run_id],
            cwd=ctx.path,
            binary=af_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env=_merged_test_env(),
        )
        p2 = harness.popen_af_env(
            ["abort", "--run", run_id],
            cwd=ctx.path,
            binary=af_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env=_merged_test_env(),
        )
        o1, e1 = p1.communicate(timeout=25.0)
        o2, e2 = p2.communicate(timeout=25.0)
        assert p1.returncode == 0, f"p1 rc={p1.returncode} {o1}{e1}"
        assert p2.returncode == 0, f"p2 rc={p2.returncode} {o2}{e2}"

        sup.wait(timeout=10.0)
        _assert_p1_to_p3(af_bin, ctx, sroot, run_id, started.ws_path, pids)
        recs = harness.ledger_records(ctx.common, run_id)
        ab_recs = [r for r in recs if r["type"] == "run.aborted"]
        assert len(ab_recs) == 1, ab_recs
    finally:
        _kill_proc(p1)
        _kill_proc(p2)
        _kill_proc(sup)
        _cleanup_run_scope_pids(sroot, run_id)
        harness.cleanup_scope_root(sroot)


# ---------------------------------------------------------------------------
# 10. test_abort_after_done
# ---------------------------------------------------------------------------
def test_abort_after_done(tmp_path: Path) -> None:
    af_bin = harness.seam_af_bin()
    ctx, sroot, started, env = _setup_scoped_run(
        tmp_path, binary=af_bin, with_reviewers=True
    )
    run_id = started.run_id
    assert run_id and started.ws_path
    try:
        session_driver.drive_session(
            ctx.path,
            run_id=run_id,
            af_bin=af_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env=env,
        )
        before_recs = harness.ledger_records(ctx.common, run_id)
        assert before_recs[-1]["type"] == "run.done", before_recs[-1]

        ab = harness.run_af_env(
            ["abort", "--run", run_id],
            cwd=ctx.path,
            binary=af_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env=_merged_test_env(),
        )
        assert ab.returncode == 0, ab.stdout + ab.stderr
        doc = json.loads(ab.stdout.splitlines()[-1])
        assert doc.get("already") == "done", doc

        after_recs = harness.ledger_records(ctx.common, run_id)
        assert after_recs == before_recs
        ok1b, why1b = harness.p1b_scope_and_cwd_clear(sroot, run_id, started.ws_path)
        assert ok1b, why1b
        ok2, why2 = harness.p2_no_residue(ctx.common, ctx.state_root, run_id, leader=ctx.path)
        assert ok2, why2
    finally:
        _cleanup_run_scope_pids(sroot, run_id)
        harness.cleanup_scope_root(sroot)


# ---------------------------------------------------------------------------
# 11. test_done_vs_intent
# ---------------------------------------------------------------------------
def test_done_vs_intent(tmp_path: Path) -> None:
    af_bin = harness.seam_af_bin()

    # Subcase A: outside-leaf short append (`af spec approve`) stopped at append.checked:hang
    ctx_a, sroot_a, st_a, _ = _setup_scoped_run(
        tmp_path,
        binary=af_bin,
        subdir="outside_append",
        install_args=(),
        spec_text="- S1: check manual approval (verify: manual)\n",
        extra_env=HUMAN_ENV,
    )
    run_a = st_a.run_id
    assert run_a and st_a.ws_path
    holder_a = None
    abort_a = None
    try:
        harness.run_git(st_a.ws_path, "add", "-f", "--", ".agent-flow/spec.md")
        harness.run_git(
            st_a.ws_path, "-c", "user.name=w", "-c", "user.email=w@e", "commit", "-q", "-m", "spec"
        )
        hlog = tmp_path / "holder_a.fault.log"
        holder_a = harness.popen_af_env(
            ["spec", "approve", "S1", "--worktree", f"int-{run_a}", "--spec-rev", "1"],
            cwd=st_a.ws_path,
            binary=af_bin,
            home=ctx_a.home,
            state_root=ctx_a.state_root,
            env=_merged_test_env(
                {
                    **HUMAN_ENV,
                    "AF_TEST_FAULT": "append.checked:hang",
                    "AF_TEST_FAULT_LOG": str(hlog),
                }
            ),
        )
        hhit = harness.wait_fault(hlog, "append.checked", timeout=10.0)
        hst = _proc_start_time(hhit.pid)
        _wait_stopped(hhit.pid)

        alog = tmp_path / "abort_a.fault.log"
        abort_a = harness.popen_af_env(
            ["abort", "--run", run_a],
            cwd=ctx_a.path,
            binary=af_bin,
            home=ctx_a.home,
            state_root=ctx_a.state_root,
            env=_merged_test_env(
                {
                    "AF_TEST_FAULT": "abort.intent_written:hang",
                    "AF_TEST_FAULT_LOG": str(alog),
                }
            ),
        )
        ahit = harness.wait_fault(alog, "abort.intent_written", timeout=15.0)
        ast_t = _proc_start_time(ahit.pid)
        _wait_stopped(ahit.pid)

        if _pid_alive(hhit.pid):
            _safe_kill_pid(hhit.pid, hst, signal.SIGCONT)
            holder_a.wait(timeout=10.0)

        recs_a = harness.ledger_records(ctx_a.common, run_a)
        assert not any(r["type"] == "approval.spec_item" for r in recs_a), (
            "append holding commit.gate MUST NOT commit after intent won commit.gate"
        )

        _safe_kill_pid(ahit.pid, ast_t, signal.SIGCONT)
        out_a, err_a = abort_a.communicate(timeout=15.0)
        assert abort_a.returncode == 0, f"rc={abort_a.returncode} {out_a}{err_a}"
        _assert_p1_to_p3(af_bin, ctx_a, sroot_a, run_a, st_a.ws_path, [hhit.pid])
    finally:
        _kill_proc(holder_a)
        _kill_proc(abort_a)
        _cleanup_run_scope_pids(sroot_a, run_a)
        harness.cleanup_scope_root(sroot_a)

    # Subcase B: worker `af continue` attempting `run.done` at append.checked:hang vs abort
    ctx_b, sroot_b, st_b, env_b = _setup_scoped_run(
        tmp_path, binary=af_bin, subdir="worker_done", with_reviewers=True
    )
    run_b = st_b.run_id
    assert run_b and st_b.ws_path
    sup_b = None
    abort_b = None
    try:
        _drive_up_to_handoff_committed(ctx_b, run_b, st_b.ws_path, af_bin, env_b)
        blog = tmp_path / "worker_done.fault.log"
        bstatus = tmp_path / "worker_done.status"
        sup_b = harness.popen_af_env(
            [
                "scope",
                "exec",
                "--run",
                run_b,
                "--role",
                "worker",
                "--attempt",
                "1",
                "--status-file",
                str(bstatus),
                "--",
                str(af_bin),
                "continue",
                "--run",
                run_b,
            ],
            cwd=st_b.ws_path,
            binary=af_bin,
            home=ctx_b.home,
            state_root=ctx_b.state_root,
            env=_merged_test_env(
                {
                    **env_b,
                    "AF_TEST_FAULT": "append.checked:hang",
                    "AF_TEST_FAULT_LOG": str(blog),
                }
            ),
        )
        count = 0
        while True:
            count += 1
            hits = _wait_fault_count(blog, "append.checked", count, timeout=20.0)
            w_pid = hits[-1].pid
            w_st = _proc_start_time(w_pid)
            _wait_stopped(w_pid)
            recs_now = harness.ledger_records(ctx_b.common, run_b)
            at_done_edge = any(
                r["type"] == "edge.taken" and r["payload"].get("to_path") == "done"
                for r in recs_now
            )
            if at_done_edge:
                break
            _safe_kill_pid(w_pid, w_st, signal.SIGCONT)

        assert not any(
            r["type"] == "run.done" for r in harness.ledger_records(ctx_b.common, run_b)
        )

        ab_log_b = tmp_path / "abort_b.fault.log"
        abort_b = harness.popen_af_env(
            ["abort", "--run", run_b],
            cwd=ctx_b.path,
            binary=af_bin,
            home=ctx_b.home,
            state_root=ctx_b.state_root,
            env=_merged_test_env(
                {
                    "AF_TEST_FAULT": "abort.intent_written:hang",
                    "AF_TEST_FAULT_LOG": str(ab_log_b),
                }
            ),
        )
        ahit_b = harness.wait_fault(ab_log_b, "abort.intent_written", timeout=15.0)
        ast_b = _proc_start_time(ahit_b.pid)
        _wait_stopped(ahit_b.pid)

        if _pid_alive(w_pid):
            _safe_kill_pid(w_pid, w_st, signal.SIGCONT)
            sup_b.wait(timeout=15.0)

        recs_b = harness.ledger_records(ctx_b.common, run_b)
        assert not any(r["type"] == "run.done" for r in recs_b), (
            "run.done MUST NOT commit after abort.intent won commit.gate"
        )

        _safe_kill_pid(ahit_b.pid, ast_b, signal.SIGCONT)
        out_b, err_b = abort_b.communicate(timeout=15.0)
        assert abort_b.returncode == 0, f"rc={abort_b.returncode} {out_b}{err_b}"
        sup_b.wait(timeout=10.0)
        _assert_p1_to_p3(af_bin, ctx_b, sroot_b, run_b, st_b.ws_path, [w_pid])
    finally:
        _kill_proc(abort_b)
        _kill_proc(sup_b)
        _cleanup_run_scope_pids(sroot_b, run_b)
        harness.cleanup_scope_root(sroot_b)

    # Subcase C: reverse order — committed run.done first, then abort -> already done
    ctx_c, sroot_c, st_c, env_c = _setup_scoped_run(
        tmp_path, binary=af_bin, subdir="done_first", with_reviewers=True
    )
    run_c = st_c.run_id
    assert run_c and st_c.ws_path
    try:
        session_driver.drive_session(
            ctx_c.path,
            run_id=run_c,
            af_bin=af_bin,
            home=ctx_c.home,
            state_root=ctx_c.state_root,
            env=env_c,
        )
        ab_c = harness.run_af_env(
            ["abort", "--run", run_c],
            cwd=ctx_c.path,
            binary=af_bin,
            home=ctx_c.home,
            state_root=ctx_c.state_root,
            env=_merged_test_env(),
        )
        assert ab_c.returncode == 0, ab_c.stdout + ab_c.stderr
        assert json.loads(ab_c.stdout.splitlines()[-1]).get("already") == "done"
        assert harness.ledger_records(ctx_c.common, run_c)[-1]["type"] == "run.done"
    finally:
        _cleanup_run_scope_pids(sroot_c, run_c)
        harness.cleanup_scope_root(sroot_c)


# ---------------------------------------------------------------------------
# 12. test_inside_af_does_not_promote
# ---------------------------------------------------------------------------
def test_inside_af_does_not_promote(tmp_path: Path) -> None:
    af_bin = harness.seam_af_bin()
    ctx, sroot, started, _ = _setup_scoped_run(tmp_path, binary=af_bin)
    run_id = started.run_id
    assert run_id and started.ws_path
    abort_log = tmp_path / "abort.fault.log"
    abort_proc = None
    sup = None
    try:
        before_len = len(harness.ledger_records(ctx.common, run_id))
        trigger = tmp_path / "go.flag"
        ready = tmp_path / "worker.ready"
        report = tmp_path / "inside_cont.json"
        wstatus = tmp_path / "inside_cont.status"
        call_script = tmp_path / "wait_and_call.py"
        call_script.write_text(
            "import pathlib, subprocess, time\n"
            f"pathlib.Path({str(ready)!r}).write_text('ok', encoding='utf-8')\n"
            "deadline = time.monotonic() + 20\n"
            f"while not pathlib.Path({str(trigger)!r}).exists() and time.monotonic() < deadline:\n"
            "    time.sleep(0.02)\n"
            f"r = subprocess.run([{str(af_bin)!r}, 'continue', '--run', {run_id!r}])\n"
            "raise SystemExit(r.returncode)\n",
            encoding="utf-8",
        )
        sup = _spawn_worker(
            ctx,
            run_id,
            binary=af_bin,
            worker_args=[
                "--run",
                run_id,
                "--af-bin",
                str(af_bin),
                "--call",
                f"{sys.executable} {call_script}",
                "--report",
                str(report),
            ],
            status_file=wstatus,
            extra_env={"AF_TEST_DISABLE": "sup_watch"},
            cwd=started.ws_path,
        )
        harness.wait_until(lambda: (ready.is_file(), "wait worker inside leaf"), timeout_s=10.0)

        abort_proc = harness.popen_af_env(
            ["abort", "--run", run_id],
            cwd=ctx.path,
            binary=af_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env=_merged_test_env(
                {
                    "AF_TEST_FAULT": "abort.intent_written:hang",
                    "AF_TEST_FAULT_LOG": str(abort_log),
                    "AF_TEST_DISABLE": "guard,timer",
                }
            ),
        )
        ab_hit = harness.wait_fault(abort_log, "abort.intent_written", timeout=10.0)
        ab_st = _proc_start_time(ab_hit.pid)
        _wait_stopped(ab_hit.pid)
        intent_file = _run_dir(ctx.common, run_id) / "abort.intent"
        assert intent_file.is_file(), "abort.intent must exist at abort.intent_written"
        intent_doc = json.loads(intent_file.read_text(encoding="utf-8"))
        assert intent_doc.get("by") == "ci", intent_doc

        trigger.write_text("go", encoding="utf-8")
        sup.wait(timeout=15.0)
        assert report.is_file()
        data = json.loads(report.read_text(encoding="utf-8"))
        assert data.get("call_exit_code") == 2, data
        recs = harness.ledger_records(ctx.common, run_id)
        assert len(recs) == before_len, (
            f"in-leaf continue MUST NOT promote or write ledger (len {before_len} -> {len(recs)})"
        )

        _safe_kill_pid(ab_hit.pid, ab_st, signal.SIGCONT)
        out, err = abort_proc.communicate(timeout=15.0)
        assert abort_proc.returncode == 0, f"rc={abort_proc.returncode} {out}{err}"
    finally:
        _kill_proc(sup)
        _kill_proc(abort_proc)
        _cleanup_run_scope_pids(sroot, run_id)
        harness.cleanup_scope_root(sroot)


# ---------------------------------------------------------------------------
# 13. test_abort_unreadable_ledger
# ---------------------------------------------------------------------------
def test_abort_unreadable_ledger(tmp_path: Path) -> None:
    if shutil.which("strace") is None:
        pytest.fail("strace is required for test_abort_unreadable_ledger")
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
            worker_args=["--ignore-term", "--setsid-children", "2", "--report", str(report)],
            status_file=wstatus,
            extra_env={"AF_TEST_DISABLE": "sup_watch"},
        )
        data = _wait_worker_report(report, sup)
        pids = list(data["all_pids"])

        ledger_abs = os.path.realpath(_run_dir(ctx.common, run_id) / "ledger.jsonl")
        env = harness._build_env(
            _merged_test_env({"AF_TEST_DISABLE": "guard,timer"}),
            state_root=ctx.state_root,
            home=ctx.home,
        )
        ab = subprocess.run(
            [
                "strace",
                "-f",
                "-P",
                ledger_abs,
                "-P",
                "ledger.jsonl",
                "-e",
                "trace=openat",
                "-e",
                "inject=openat:error=EACCES",
                str(af_bin),
                "abort",
                "--run",
                run_id,
            ],
            cwd=ctx.path,
            env=env,
            capture_output=True,
            text=True,
            timeout=25.0,
        )
        assert ab.returncode == 4, f"rc={ab.returncode} out={ab.stdout} err={ab.stderr}"
        doc = json.loads(ab.stdout.splitlines()[-1])
        assert doc.get("accepted") is True, doc
        assert any("ledger_unreadable" in str(p) for p in doc.get("pending", [])), doc

        row = _board_run_row(af_bin, ctx, run_id)
        assert row.get("intent_pending") is True, row
        sup.wait(timeout=10.0)
        ok1a, why1a = harness.p1a_members_dead(pids, sroot / f"run-{run_id}")
        assert ok1a, why1a

        rec = harness.run_af_env(
            ["reconcile", "--run", run_id],
            cwd=ctx.path,
            binary=af_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env=_merged_test_env(),
        )
        assert rec.returncode == 0, rec.stdout + rec.stderr
        _assert_p1_to_p3(af_bin, ctx, sroot, run_id, started.ws_path, pids)
    finally:
        _kill_proc(sup)
        _cleanup_run_scope_pids(sroot, run_id)
        harness.cleanup_scope_root(sroot)


# ---------------------------------------------------------------------------
# 14. test_abort_corrupt_ledger
# ---------------------------------------------------------------------------
def test_abort_corrupt_ledger(tmp_path: Path) -> None:
    af_bin = harness.seam_af_bin()
    ctx, sroot, started, _ = _setup_scoped_run(tmp_path, binary=af_bin)
    run_id = started.run_id
    assert run_id and started.ws_path
    try:
        ab = harness.run_af_env(
            ["abort", "--run", run_id],
            cwd=ctx.path,
            binary=af_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env=_merged_test_env({"AF_TEST_FAULT": "ledger.corrupt_on_read:fail"}),
        )
        assert ab.returncode == 0, ab.stdout + ab.stderr
        marker = _run_dir(ctx.common, run_id) / "aborted.json"
        assert marker.is_file(), "aborted.json marker MUST be written on corrupt ledger"

        row = _board_run_row(af_bin, ctx, run_id)
        assert row.get("intent_pending") is False, (
            f"intent_pending must be false when aborted.json seals corrupt ledger: {row}"
        )

        rec = harness.run_af_env(
            ["reconcile", "--run", run_id],
            cwd=ctx.path,
            binary=af_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env=_merged_test_env(),
        )
        assert rec.returncode == 0, rec.stdout + rec.stderr
        assert "promotion" not in rec.stdout
    finally:
        _cleanup_run_scope_pids(sroot, run_id)
        harness.cleanup_scope_root(sroot)


# ---------------------------------------------------------------------------
# 15. test_abort_append_failure
# ---------------------------------------------------------------------------
def test_abort_append_failure(tmp_path: Path) -> None:
    if shutil.which("strace") is None:
        pytest.fail("strace is required for test_abort_append_failure")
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
            worker_args=["--ignore-term", "--setsid-children", "2", "--report", str(report)],
            status_file=wstatus,
            extra_env={"AF_TEST_DISABLE": "sup_watch"},
        )
        data = _wait_worker_report(report, sup)
        pids = list(data["all_pids"])

        env = harness._build_env(
            _merged_test_env({"AF_TEST_DISABLE": "guard,timer"}),
            state_root=ctx.state_root,
            home=ctx.home,
        )
        ab = subprocess.run(
            [
                "strace",
                "-f",
                "-e",
                "trace=renameat,renameat2",
                "-e",
                "inject=renameat,renameat2:error=ENOSPC",
                str(af_bin),
                "abort",
                "--run",
                run_id,
            ],
            cwd=ctx.path,
            env=env,
            capture_output=True,
            text=True,
            timeout=25.0,
        )
        assert ab.returncode == 4, f"rc={ab.returncode} out={ab.stdout} err={ab.stderr}"
        sup.wait(timeout=10.0)
        ok1a, why1a = harness.p1a_members_dead(pids, sroot / f"run-{run_id}")
        assert ok1a, why1a
        row = _board_run_row(af_bin, ctx, run_id)
        assert row.get("intent_pending") is True, row

        rec = harness.run_af_env(
            ["reconcile", "--run", run_id],
            cwd=ctx.path,
            binary=af_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env=_merged_test_env(),
        )
        assert rec.returncode == 0, rec.stdout + rec.stderr
        _assert_p1_to_p3(af_bin, ctx, sroot, run_id, started.ws_path, pids)
    finally:
        _kill_proc(sup)
        _cleanup_run_scope_pids(sroot, run_id)
        harness.cleanup_scope_root(sroot)


# ---------------------------------------------------------------------------
# 16. test_budget_is_total
# ---------------------------------------------------------------------------
def test_budget_is_total(tmp_path: Path) -> None:
    af_bin = harness.seam_af_bin()
    ctx, sroot, started, _ = _setup_scoped_run(tmp_path, binary=af_bin)
    run_id = started.run_id
    assert run_id
    cont_log = tmp_path / "cont.fault.log"
    ab_log = tmp_path / "abort.fault.log"
    wreport = tmp_path / "worker.json"
    wstatus = tmp_path / "worker.status"
    sup = None
    cont_proc = None
    ab_proc = None
    try:
        sup = _spawn_worker(
            ctx,
            run_id,
            binary=af_bin,
            worker_args=["--ignore-term", "--setsid-children", "1", "--report", str(wreport)],
            status_file=wstatus,
            extra_env={"AF_TEST_DISABLE": "sup_watch"},
        )
        _wait_worker_report(wreport, sup)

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
                }
            ),
        )
        hit = harness.wait_fault(cont_log, "continue.locked", timeout=10.0)
        _wait_stopped(hit.pid)

        t0 = time.monotonic()
        ab_proc = harness.popen_af_env(
            ["abort", "--run", run_id, "--budget", "10"],
            cwd=ctx.path,
            binary=af_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env=_merged_test_env(
                {
                    "AF_TEST_FAULT": "abort.frozen:hang",
                    "AF_TEST_FAULT_LOG": str(ab_log),
                    "AF_TEST_DISABLE": "lock_evidence,guard,timer",
                }
            ),
        )
        ab_hit = harness.wait_fault(ab_log, "abort.frozen", timeout=10.0)
        ab_st = _proc_start_time(ab_hit.pid)
        _wait_stopped(ab_hit.pid)
        # Keep Step 3 delayed ~7.0s inside total 10s budget, then let Step 4 wait up to remaining (~3s)
        time.sleep(8.0)
        _safe_kill_pid(ab_hit.pid, ab_st, signal.SIGCONT)
        out, err = ab_proc.communicate(timeout=15.0)
        elapsed = time.monotonic() - t0
        assert ab_proc.returncode == 4, f"rc={ab_proc.returncode} out={out} err={err}"
        assert 9.5 <= elapsed <= 12.0, f"total budget elapsed={elapsed:.2f}s not in [9.5, 12.0]"
    finally:
        _kill_proc(ab_proc)
        _kill_proc(cont_proc)
        _kill_proc(sup)
        _cleanup_run_scope_pids(sroot, run_id)
        harness.cleanup_scope_root(sroot)


# ---------------------------------------------------------------------------
# 17. test_lock_deadline_on_continue
# ---------------------------------------------------------------------------
def test_lock_deadline_on_continue(tmp_path: Path) -> None:
    af_bin = harness.seam_af_bin()
    ctx, sroot, started, _ = _setup_scoped_run(
        tmp_path, binary=af_bin, install_args=(), extra_env=HUMAN_ENV
    )
    run_id = started.run_id
    assert run_id and started.ws_path
    cont_log = tmp_path / "cont.fault.log"
    cont_proc = None
    try:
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
                }
            ),
        )
        hit = harness.wait_fault(cont_log, "continue.locked", timeout=10.0)
        _wait_stopped(hit.pid)

        t0 = time.monotonic()
        ans = harness.run_af_env(
            ["decision", "answer", "d1", "--worktree", f"int-{run_id}", "--text", "yes"],
            cwd=started.ws_path,
            binary=af_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env=_merged_test_env({**HUMAN_ENV, "AF_TEST_LOCK_DEADLINE_S": "2"}),
            timeout=10.0,
        )
        elapsed = time.monotonic() - t0
        assert ans.returncode == 3, f"rc={ans.returncode} out={ans.stdout} err={ans.stderr}"
        assert 1.8 <= elapsed <= 4.0, f"lock deadline elapsed={elapsed:.2f}s not in [1.8, 4.0]"
    finally:
        _kill_proc(cont_proc)
        _cleanup_run_scope_pids(sroot, run_id)
        harness.cleanup_scope_root(sroot)


# ---------------------------------------------------------------------------
# 18. test_stale_holder_killed_by_waiter
# ---------------------------------------------------------------------------
def test_stale_holder_killed_by_waiter(tmp_path: Path) -> None:
    af_bin = harness.seam_af_bin()
    ctx, sroot, started, _ = _setup_scoped_run(tmp_path, binary=af_bin)
    run_id = started.run_id
    assert run_id and started.ws_path
    cont_log = tmp_path / "cont.fault.log"
    cont_proc = None
    try:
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
                }
            ),
        )
        hit = harness.wait_fault(cont_log, "continue.locked", timeout=10.0)
        _wait_stopped(hit.pid)

        time.sleep(3.2)

        waiter = harness.run_af_env(
            ["continue", "--run", run_id],
            cwd=ctx.path,
            binary=af_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env=_merged_test_env({"AF_TEST_LOCK_DEADLINE_S": "2"}),
            timeout=15.0,
        )
        assert waiter.returncode == 0, f"rc={waiter.returncode} out={waiter.stdout} err={waiter.stderr}"
        cont_proc.wait(timeout=10.0)
        assert cont_proc.returncode != 0
        assert not _pid_alive(hit.pid)
    finally:
        _kill_proc(cont_proc)
        _cleanup_run_scope_pids(sroot, run_id)
        harness.cleanup_scope_root(sroot)


# ---------------------------------------------------------------------------
# 19. test_frozen_before_record
# ---------------------------------------------------------------------------
def test_frozen_before_record(tmp_path: Path) -> None:
    af_bin = harness.seam_af_bin()
    ctx, sroot, started, _ = _setup_scoped_run(tmp_path, binary=af_bin)
    run_id = started.run_id
    assert run_id and started.ws_path
    report = tmp_path / "worker.json"
    wstatus = tmp_path / "worker.status"
    fork_log = tmp_path / "worker.fork.log"
    abort_log = tmp_path / "abort.fault.log"
    sup = None
    try:
        sup = _spawn_worker(
            ctx,
            run_id,
            binary=af_bin,
            worker_args=["--fork-loop", "--fork-log", str(fork_log), "--report", str(report)],
            status_file=wstatus,
        )
        data = _wait_worker_report(report, sup)
        pids = list(data["all_pids"])
        harness.wait_until(
            lambda: (fork_log.is_file() and len(fork_log.read_text().splitlines()) >= 5, "wait forks"),
            timeout_s=10.0,
            interval_s=0.02,
        )

        ab = harness.run_af_env(
            ["abort", "--run", run_id],
            cwd=ctx.path,
            binary=af_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env=_merged_test_env(
                {
                    "AF_TEST_DISABLE": "pre_record_kill",
                    "AF_TEST_FAULT_LOG": str(abort_log),
                }
            ),
            timeout=25.0,
        )
        assert ab.returncode == 0, f"rc={ab.returncode} out={ab.stdout} err={ab.stderr}"
        sup.wait(timeout=10.0)

        pts = [ln.split()[0] for ln in abort_log.read_text().splitlines() if ln.strip()]
        assert "freeze.confirmed" in pts and "abort.recorded" in pts, pts
        assert pts.index("freeze.confirmed") < pts.index("abort.recorded"), pts

        ok7, why7 = harness.p7_no_fork_after_recorded(fork_log, abort_log)
        assert ok7, why7
        _assert_p1_to_p3(af_bin, ctx, sroot, run_id, started.ws_path, pids)
    finally:
        _kill_proc(sup)
        _cleanup_run_scope_pids(sroot, run_id)
        harness.cleanup_scope_root(sroot)


# ---------------------------------------------------------------------------
# 20. test_gate_unavailable_is_not_accepted
# ---------------------------------------------------------------------------
def test_gate_unavailable_is_not_accepted(tmp_path: Path) -> None:
    af_bin = harness.seam_af_bin()
    ctx, sroot, started, _ = _setup_scoped_run(
        tmp_path,
        binary=af_bin,
        install_args=(),
        spec_text="- S1: manual gate check (verify: manual)\n",
        extra_env=HUMAN_ENV,
    )
    run_id = started.run_id
    assert run_id and started.ws_path
    report = tmp_path / "worker.json"
    wstatus = tmp_path / "worker.status"
    hlog = tmp_path / "gate_holder.fault.log"
    sup = None
    gate_holder = None
    try:
        st_ws = started.ws_path
        harness.run_git(st_ws, "add", "-f", "--", ".agent-flow/spec.md")
        harness.run_git(
            st_ws, "-c", "user.name=w", "-c", "user.email=w@e", "commit", "-q", "-m", "spec"
        )
        sup = _spawn_worker(
            ctx,
            run_id,
            binary=af_bin,
            worker_args=["--ignore-term", "--setsid-children", "1", "--report", str(report)],
            status_file=wstatus,
        )
        data = _wait_worker_report(report, sup)
        pids = list(data["all_pids"])

        gate_holder = harness.popen_af_env(
            ["spec", "approve", "S1", "--worktree", f"int-{run_id}", "--spec-rev", "1"],
            cwd=st_ws,
            binary=af_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env=_merged_test_env(
                {
                    **HUMAN_ENV,
                    "AF_TEST_FAULT": "append.checked:hang",
                    "AF_TEST_FAULT_LOG": str(hlog),
                }
            ),
        )
        hhit = harness.wait_fault(hlog, "append.checked", timeout=10.0)
        hst = _proc_start_time(hhit.pid)
        _wait_stopped(hhit.pid)

        ab3 = harness.run_af_env(
            ["abort", "--run", run_id],
            cwd=ctx.path,
            binary=af_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env=_merged_test_env({"AF_TEST_DISABLE": "lock_evidence"}),
            timeout=15.0,
        )
        assert ab3.returncode == 3, f"rc={ab3.returncode} out={ab3.stdout} err={ab3.stderr}"
        row = _board_run_row(af_bin, ctx, run_id)
        assert row.get("intent_pending") is False, f"no intent allowed when rc=3: {row}"
        assert all(_pid_alive(p) for p in pids), "worker processes MUST keep running after rc 3"

        _safe_kill_pid(hhit.pid, hst, signal.SIGCONT)
        gh_out, gh_err = gate_holder.communicate(timeout=10.0)
        assert gate_holder.returncode == 0, gh_out + gh_err

        ab0 = harness.run_af_env(
            ["abort", "--run", run_id],
            cwd=ctx.path,
            binary=af_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env=_merged_test_env(),
            timeout=25.0,
        )
        assert ab0.returncode == 0, ab0.stdout + ab0.stderr
        sup.wait(timeout=10.0)
        _assert_p1_to_p3(af_bin, ctx, sroot, run_id, st_ws, pids)
    finally:
        _kill_proc(gate_holder)
        _kill_proc(sup)
        _cleanup_run_scope_pids(sroot, run_id)
        harness.cleanup_scope_root(sroot)


# ---------------------------------------------------------------------------
# 21. test_intent_tmp_is_reclaimed
# ---------------------------------------------------------------------------
def test_intent_tmp_is_reclaimed(tmp_path: Path) -> None:
    af_bin = harness.seam_af_bin()
    ctx, sroot, started, _ = _setup_scoped_run(tmp_path, binary=af_bin)
    run_id = started.run_id
    assert run_id and started.ws_path
    try:
        ab = harness.run_af_env(
            ["abort", "--run", run_id],
            cwd=ctx.path,
            binary=af_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env=_merged_test_env(
                {
                    "AF_TEST_FAULT": "abort.intent_linked:kill",
                    "AF_TEST_DISABLE": "guard,timer",
                }
            ),
        )
        assert ab.returncode != 0
        run_dir = _run_dir(ctx.common, run_id)
        assert list(run_dir.glob("*.tmp*")), "expected leftover tmp file right after abort.intent_linked:kill"
        row = _board_run_row(af_bin, ctx, run_id)
        assert row.get("intent_pending") is True, row

        nxt = harness.run_af_env(
            ["continue", "--run", run_id],
            cwd=ctx.path,
            binary=af_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env=_merged_test_env(),
        )
        assert nxt.returncode in (0, 2), nxt.stdout + nxt.stderr
        assert not list(run_dir.glob("*.tmp*")), f"orphan tmp files left: {list(run_dir.glob('*'))}"
        _assert_p1_to_p3(af_bin, ctx, sroot, run_id, started.ws_path, [])
    finally:
        _cleanup_run_scope_pids(sroot, run_id)
        harness.cleanup_scope_root(sroot)


# ---------------------------------------------------------------------------
# 22. test_intent_fsync_precedes_accept
# ---------------------------------------------------------------------------
def test_intent_fsync_precedes_accept(tmp_path: Path) -> None:
    if shutil.which("strace") is None:
        pytest.fail("strace is required for test_intent_fsync_precedes_accept")
    af_bin = harness.seam_af_bin()
    ctx, sroot, started, _ = _setup_scoped_run(tmp_path, binary=af_bin)
    run_id = started.run_id
    assert run_id and started.ws_path
    abort_log = tmp_path / "fsync_order.fault.log"
    strace_log = tmp_path / "strace.trace"
    report = tmp_path / "worker.json"
    wstatus = tmp_path / "worker.status"
    sup = None
    try:
        sup = _spawn_worker(
            ctx,
            run_id,
            binary=af_bin,
            worker_args=["--ignore-term", "--setsid-children", "2", "--report", str(report)],
            status_file=wstatus,
            extra_env={"AF_TEST_DISABLE": "sup_watch"},
        )
        _wait_worker_report(report, sup)
        env = harness._build_env(
            _merged_test_env({"AF_TEST_FAULT_LOG": str(abort_log)}),
            state_root=ctx.state_root,
            home=ctx.home,
        )
        ab = subprocess.run(
            [
                "strace",
                "-y",
                "-f",
                "-o",
                str(strace_log),
                "-e",
                "trace=linkat,fsync,write,flock,close",
                str(af_bin),
                "abort",
                "--run",
                run_id,
            ],
            cwd=ctx.path,
            env=env,
            capture_output=True,
            text=True,
            timeout=25.0,
        )
        assert ab.returncode == 0, ab.stdout + ab.stderr
        lines = strace_log.read_text(encoding="utf-8", errors="replace").splitlines()
        run_dir_real = os.path.realpath(_run_dir(ctx.common, run_id))

        link_idx = None
        fsync_idx = None
        gate_un_idx = None
        synced_write_idx = None
        cgroup_kill_idx = None

        for idx, line in enumerate(lines):
            if "linkat(" in line and "abort.intent" in line and "= 0" in line and link_idx is None:
                link_idx = idx
            if (
                link_idx is not None
                and "fsync(" in line
                and f"<{run_dir_real}>" in line
                and "= 0" in line
                and fsync_idx is None
            ):
                fsync_idx = idx
            if "commit.gate>" in line and (("flock(" in line and "LOCK_UN" in line) or "close(" in line):
                if link_idx is not None:
                    gate_un_idx = idx if gate_un_idx is None else gate_un_idx
            if "write(" in line and "abort.intent_synced" in line and synced_write_idx is None:
                synced_write_idx = idx
            if "write(" in line and "cgroup.kill>" in line and cgroup_kill_idx is None:
                cgroup_kill_idx = idx

        assert link_idx is not None, "linkat(abort.intent) not found in trace"
        assert fsync_idx is not None, "dir fsync(run_dir) after linkat(abort.intent) missing"
        assert synced_write_idx is not None, "abort.intent_synced fault log write missing"
        assert cgroup_kill_idx is not None, "cgroup.kill write missing"
        assert gate_un_idx is not None, "commit.gate LOCK_UN missing"
        assert link_idx < fsync_idx < gate_un_idx, (link_idx, fsync_idx, gate_un_idx)
        assert fsync_idx < synced_write_idx, (fsync_idx, synced_write_idx)
        assert fsync_idx < cgroup_kill_idx, (fsync_idx, cgroup_kill_idx)
        sup.wait(timeout=10.0)
    finally:
        _kill_proc(sup)
        _cleanup_run_scope_pids(sroot, run_id)
        harness.cleanup_scope_root(sroot)


# ---------------------------------------------------------------------------
# 23. test_intent_fsync_failure_is_exit_4
# ---------------------------------------------------------------------------
def test_intent_fsync_failure_is_exit_4(tmp_path: Path) -> None:
    if shutil.which("strace") is None:
        pytest.fail("strace is required for test_intent_fsync_failure_is_exit_4")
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
            worker_args=["--ignore-term", "--setsid-children", "2", "--report", str(report)],
            status_file=wstatus,
            extra_env={"AF_TEST_DISABLE": "sup_watch"},
        )
        data = _wait_worker_report(report, sup)
        pids = list(data["all_pids"])

        run_dir_real = os.path.realpath(_run_dir(ctx.common, run_id))
        env = harness._build_env(
            _merged_test_env({"AF_TEST_DISABLE": "guard,timer"}),
            state_root=ctx.state_root,
            home=ctx.home,
        )
        ab = subprocess.run(
            [
                "strace",
                "-f",
                "-P",
                run_dir_real,
                "-e",
                "trace=fsync",
                "-e",
                "inject=fsync:error=EIO",
                str(af_bin),
                "abort",
                "--run",
                run_id,
            ],
            cwd=ctx.path,
            env=env,
            capture_output=True,
            text=True,
            timeout=25.0,
        )
        assert ab.returncode == 4, f"rc={ab.returncode} out={ab.stdout} err={ab.stderr}"
        doc = json.loads(ab.stdout.splitlines()[-1])
        assert any("intent_durability" in str(p) for p in doc.get("pending", [])), doc
        assert (_run_dir(ctx.common, run_id) / "abort.intent").is_file()
        sup.wait(timeout=10.0)
        ok1a, why1a = harness.p1a_members_dead(pids, sroot / f"run-{run_id}")
        assert ok1a, why1a

        rec = harness.run_af_env(
            ["reconcile", "--run", run_id],
            cwd=ctx.path,
            binary=af_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env=_merged_test_env(),
        )
        assert rec.returncode == 0, rec.stdout + rec.stderr
        _assert_p1_to_p3(af_bin, ctx, sroot, run_id, started.ws_path, pids)
    finally:
        _kill_proc(sup)
        _cleanup_run_scope_pids(sroot, run_id)
        harness.cleanup_scope_root(sroot)
