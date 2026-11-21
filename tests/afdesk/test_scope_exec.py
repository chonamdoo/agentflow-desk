"""K3 (#5) black-box acceptance tests for `af scope exec`, `af work`, execution gate,
principal scope-first rules, and supervisor intent watch (SPEC/M0.md §4 K3, CONTRACTS.md
§3.2, §4.2, §4.4–§4.5, §5.1, §5.3–§5.4, §11, §13–§14).

All tests use tests/afdesk/harness.py (zero direct ledger/marker/cgroup writes, zero skip/xfail).
"""

from __future__ import annotations

import hashlib
import fcntl
import json
import os
from pathlib import Path
import pty
import re
import select
import shutil
import signal
import subprocess
import sys
import termios
import time

import pytest

from afdesk import harness

FAKE_WORKER = Path(__file__).resolve().parent / "fake_worker.py"
HUMAN_ENV = {"AF_HUMAN_SURFACE": "1"}


def _sha256_file(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as f:
        for chunk in iter(lambda: f.read(65536), b""):
            h.update(chunk)
    return h.hexdigest()


def _wait_file(path: Path, timeout_s: float = 10.0) -> str:
    deadline = time.monotonic() + timeout_s
    while time.monotonic() < deadline:
        if path.is_file():
            data = path.read_text(encoding="utf-8", errors="replace")
            if data.strip():
                return data
        time.sleep(0.05)
    raise AssertionError(f"timed out waiting for non-empty file {path}")


def _read_status_lines(path: Path) -> list[dict]:
    if not path.is_file():
        return []
    out = []
    for line in path.read_text(encoding="utf-8").splitlines():
        line = line.strip()
        if line:
            out.append(json.loads(line))
    return out


def _with_inherited_disable(extra: dict[str, str] | None = None) -> dict[str, str]:
    merged = dict(extra or {})
    outer = os.environ.get("AF_TEST_DISABLE", "").strip()
    if outer:
        existing = merged.get("AF_TEST_DISABLE", "").strip()
        parts = [p for p in (existing.split(",") if existing else []) if p]
        for item in outer.split(","):
            item = item.strip()
            if item and item not in parts:
                parts.append(item)
        merged["AF_TEST_DISABLE"] = ",".join(parts)
    return merged


def _wait_stopped(pid: int, timeout_s: float = 5.0) -> None:
    harness.wait_until(
        lambda: (_proc_stat_state(pid) == "T", f"pid={pid} state={_proc_stat_state(pid)}"),
        timeout_s=timeout_s,
    )


def _kill_pids(pids: list[int]) -> None:
    for pid in pids:
        try:
            os.kill(pid, signal.SIGKILL)
        except (ProcessLookupError, PermissionError):
            pass
    deadline = time.monotonic() + 2.0
    while time.monotonic() < deadline:
        if not any(_pid_alive(pid) for pid in pids):
            break
        time.sleep(0.05)


def _cleanup_run_scope_pids(scope_root: Path, run_id: str | None) -> None:
    if not run_id:
        return
    scope_dir = scope_root / f"run-{run_id}"
    if not scope_dir.exists():
        return
    pids: list[int] = []
    for procs_file in scope_dir.rglob("cgroup.procs"):
        try:
            for line in procs_file.read_text(encoding="utf-8", errors="replace").splitlines():
                line = line.strip()
                if line.isdigit():
                    pids.append(int(line))
        except OSError:
            pass
    if pids:
        _kill_pids(pids)


def _first_stderr_line(stderr: str) -> str:
    for line in stderr.splitlines():
        if line.strip():
            return line.strip()
    return ""


def _proc_stat_state(pid: int) -> str | None:
    try:
        stat = Path(f"/proc/{pid}/stat").read_text(encoding="utf-8", errors="replace")
    except OSError:
        return None
    idx = stat.rfind(")")
    if idx < 0:
        return None
    fields = stat[idx + 1 :].split()
    return fields[0] if fields else None


def _pid_alive(pid: int) -> bool:
    st = _proc_stat_state(pid)
    return st is not None and st != "Z"


def _leaf_dir(scope_root: Path, run_id: str, leaf: str = "worker-1") -> Path:
    return scope_root / f"run-{run_id}" / leaf


def _receipt_path(common: Path, run_id: str, leaf: str = "worker-1") -> Path:
    return common / "agent-flow" / "runs" / run_id / "scope" / f"{leaf}.json"


def _setup_scoped_run(
    tmp_path: Path,
    *,
    binary: Path | None = None,
    name: str = "repo",
    extra_env: dict[str, str] | None = None,
):
    """Create a repo, initialize a Grade A scope root, and start one live run."""
    af_bin = binary or harness.seam_af_bin()
    repo_dir = tmp_path / name
    ctx = harness.new_repo(repo_dir, binary=af_bin, home=tmp_path / f"{name}-home", state_root=tmp_path / f"{name}-state")
    sroot = harness.scope_root(home=ctx.home, state_root=ctx.state_root, binary=af_bin)
    started = harness.start_run(ctx, binary=af_bin, env=extra_env)
    assert started.result.returncode == 0, started.result.stdout + started.result.stderr
    assert started.run_id and started.ws_path
    return ctx, sroot, started


# 1. test_gate_admits_attempt_1
def test_gate_admits_attempt_1(tmp_path: Path) -> None:
    af_bin = harness.default_af_bin()
    ctx, sroot, started = _setup_scoped_run(tmp_path, binary=af_bin)
    try:
        run_id = started.run_id
        assert run_id is not None
        status_file = tmp_path / "status.jsonl"
        probe_out = tmp_path / "child_probe.json"
        child_script = (
            "import json, pathlib, sys; "
            f"st = pathlib.Path({str(status_file)!r}).read_text() if pathlib.Path({str(status_file)!r}).exists() else \"\"; "
            "cg = pathlib.Path(\"/proc/self/cgroup\").read_text(); "
            f"pathlib.Path({str(probe_out)!r}).write_text(json.dumps({{\"status_before_output\": st, \"cgroup\": cg}})); "
            "print(\"CHILD_FIRST_OUTPUT\", flush=True)"
        )
        res = harness.run_af_env(
            [
                "scope",
                "exec",
                "--run",
                run_id,
                "--role",
                "worker",
                "--attempt",
                "1",
                "--stdio",
                "pipe",
                "--status-file",
                str(status_file),
                "--",
                sys.executable,
                "-c",
                child_script,
            ],
            cwd=ctx.path,
            home=ctx.home,
            state_root=ctx.state_root,
            binary=af_bin,
        )
        assert res.returncode == 0, res.stdout + res.stderr
        probe = json.loads(probe_out.read_text(encoding="utf-8"))
        # Status line `admitted` MUST be written BEFORE child's first output.
        assert "\"admitted\"" in probe["status_before_output"], probe
        assert f"/run-{run_id}/worker-1" in probe["cgroup"], probe["cgroup"]
        lines = _read_status_lines(status_file)
        assert len(lines) == 1
        assert lines[0]["scope"] == "admitted"
        assert lines[0]["run"] == run_id
        assert lines[0]["leaf"] == "worker-1"
        assert isinstance(lines[0]["pid"], int) and lines[0]["pid"] > 0

        # Also exercise scope.locked & scope.admitted fault points + --status-fd via real pipe.
        seam_bin = harness.seam_af_bin()
        flog = tmp_path / "admit_faults.log"
        r_fd, w_fd = os.pipe()
        try:
            os.set_inheritable(w_fd, True)
            env = harness._build_env(
                {"AF_TEST_FAULT_LOG": str(flog)},
                home=ctx.home,
                state_root=ctx.state_root,
            )
            r_fd_proc = subprocess.run(
                [
                    str(seam_bin),
                    "scope",
                    "exec",
                    "--run",
                    run_id,
                    "--role",
                    "worker",
                    "--attempt",
                    "1",
                    "--stdio",
                    "pipe",
                    "--status-fd",
                    str(w_fd),
                    "--",
                    "true",
                ],
                cwd=str(ctx.path),
                env=env,
                pass_fds=(w_fd,),
                capture_output=True,
                text=True,
                timeout=30,
            )
            os.close(w_fd)
            w_fd = -1
            pipe_data = os.read(r_fd, 4096).decode("utf-8", errors="replace").strip()
            assert r_fd_proc.returncode == 0, r_fd_proc.stdout + r_fd_proc.stderr
            fd_msg = json.loads(pipe_data)
            assert fd_msg["scope"] == "admitted" and fd_msg["leaf"] == "worker-1", fd_msg
            logged = flog.read_text(encoding="utf-8")
            assert "scope.locked " in logged and "scope.admitted " in logged, logged
        finally:
            if w_fd >= 0:
                os.close(w_fd)
            os.close(r_fd)
    finally:
        harness.cleanup_repo_scopes(ctx, binary=af_bin)
        harness.cleanup_scope_root(sroot)


# 2. test_gate_stale_attempt
def test_gate_stale_attempt(tmp_path: Path) -> None:
    af_bin = harness.default_af_bin()
    ctx, sroot, started = _setup_scoped_run(tmp_path, binary=af_bin)
    try:
        run_id = started.run_id
        assert run_id is not None
        for bad_attempt in ("0", "2"):
            status_file = tmp_path / f"status-{bad_attempt}.jsonl"
            res = harness.run_af_env(
                [
                    "scope",
                    "exec",
                    "--run",
                    run_id,
                    "--role",
                    "worker",
                    "--attempt",
                    bad_attempt,
                    "--status-file",
                    str(status_file),
                    "--",
                    "true",
                ],
                cwd=ctx.path,
                home=ctx.home,
                state_root=ctx.state_root,
                binary=af_bin,
            )
            assert res.returncode == 2, f"attempt {bad_attempt}: {res.stdout} {res.stderr}"
            assert _first_stderr_line(res.stderr).startswith("af: stale_attempt:"), res.stderr
            lines = _read_status_lines(status_file)
            assert lines and lines[0]["scope"] == "refused" and lines[0]["code"] == "stale_attempt"
            assert not _leaf_dir(sroot, run_id, f"worker-{bad_attempt}").exists()
    finally:
        harness.cleanup_scope_root(sroot)


# 3. test_gate_single_worker
def test_gate_single_worker(tmp_path: Path) -> None:
    af_bin = harness.default_af_bin()
    ctx, sroot, started = _setup_scoped_run(tmp_path, binary=af_bin)
    proc = None
    try:
        run_id = started.run_id
        assert run_id is not None
        ready = tmp_path / "worker1.ready"
        proc = harness.popen_af_env(
            [
                "scope",
                "exec",
                "--run",
                run_id,
                "--role",
                "worker",
                "--attempt",
                "1",
                "--stdio",
                "pipe",
                "--",
                sys.executable,
                "-c",
                f"import pathlib, time; pathlib.Path({str(ready)!r}).write_text(\"ok\"); time.sleep(30)",
            ],
            cwd=ctx.path,
            home=ctx.home,
            state_root=ctx.state_root,
            binary=af_bin,
        )
        _wait_file(ready, timeout_s=10.0)

        status2 = tmp_path / "status2.jsonl"
        res2 = harness.run_af_env(
            [
                "scope",
                "exec",
                "--run",
                run_id,
                "--role",
                "worker",
                "--attempt",
                "1",
                "--status-file",
                str(status2),
                "--",
                "true",
            ],
            cwd=ctx.path,
            home=ctx.home,
            state_root=ctx.state_root,
            binary=af_bin,
        )
        assert res2.returncode == 2, res2.stdout + res2.stderr
        assert _first_stderr_line(res2.stderr).startswith("af: already_running:"), res2.stderr
        lines = _read_status_lines(status2)
        assert lines and lines[0]["scope"] == "refused" and lines[0]["code"] == "already_running"
    finally:
        if proc is not None and proc.poll() is None:
            proc.terminate()
            try:
                proc.wait(timeout=5)
            except subprocess.TimeoutExpired:
                proc.kill()
                proc.wait(timeout=5)
        harness.cleanup_repo_scopes(ctx, binary=af_bin)
        harness.cleanup_scope_root(sroot)


# 4. test_gate_run_not_live
def test_gate_run_not_live(tmp_path: Path) -> None:
    af_bin = harness.seam_af_bin()
    ctx, sroot, started = _setup_scoped_run(tmp_path, binary=af_bin)
    try:
        run_id = started.run_id
        assert run_id is not None
        ab = harness.run_af_env(
            ["abort", "--run", run_id],
            cwd=ctx.path,
            home=ctx.home,
            state_root=ctx.state_root,
            binary=af_bin,
        )
        assert ab.returncode == 0, ab.stdout + ab.stderr
        ledger_path = ctx.common / "agent-flow" / "runs" / run_id / "ledger.jsonl"
        before_bytes = ledger_path.read_bytes()

        res = harness.run_af_env(
            ["scope", "exec", "--run", run_id, "--role", "worker", "--attempt", "1", "--", "true"],
            cwd=ctx.path,
            home=ctx.home,
            state_root=ctx.state_root,
            binary=af_bin,
            env=_with_inherited_disable(),
        )
        assert res.returncode == 2, res.stdout + res.stderr
        assert _first_stderr_line(res.stderr).startswith("af: run_not_live:"), res.stderr
        assert ledger_path.read_bytes() == before_bytes, "refusal must not modify ledger"
        assert not (sroot / f"run-{run_id}").exists(), "refused gate MUST NOT recreate run-<id> cgroup!"
    finally:
        harness.cleanup_scope_root(sroot)


# 5. test_gate_promotes_then_refuses
def test_gate_promotes_then_refuses(tmp_path: Path) -> None:
    af_bin = harness.seam_af_bin()
    ctx, sroot, started = _setup_scoped_run(tmp_path, binary=af_bin)
    try:
        run_id = started.run_id
        assert run_id is not None
        fault_log = tmp_path / "fault.log"
        # Publish intent only, then die at abort.intent_written:kill.
        ab = harness.run_af_env(
            ["abort", "--run", run_id],
            cwd=ctx.path,
            home=ctx.home,
            state_root=ctx.state_root,
            binary=af_bin,
            env={
                "AF_TEST_FAULT": "abort.intent_written:kill",
                "AF_TEST_FAULT_LOG": str(fault_log),
                "AF_TEST_DISABLE": "sweep",
            },
        )
        assert ab.returncode != 0
        harness.wait_fault(fault_log, "abort.intent_written", timeout=5.0)
        assert (ctx.common / "agent-flow" / "runs" / run_id / "abort.intent").exists()

        res = harness.run_af_env(
            ["scope", "exec", "--run", run_id, "--role", "worker", "--attempt", "1", "--", "true"],
            cwd=ctx.path,
            home=ctx.home,
            state_root=ctx.state_root,
            binary=af_bin,
            env={"AF_TEST_DISABLE": "sweep"},
        )
        assert res.returncode == 2, res.stdout + res.stderr
        assert _first_stderr_line(res.stderr).startswith("af: run_not_live:"), res.stderr
        recs = harness.ledger_records(ctx.common, run_id)
        aborted = [r for r in recs if r.get("type") == "run.aborted"]
        assert aborted, f"expected promoted run.aborted in ledger: {recs}"
        assert aborted[-1]["payload"].get("via") == "promotion", aborted[-1]
    finally:
        harness.cleanup_scope_root(sroot)


# 6. test_gate_rechecks_intent_before_admit
def test_gate_rechecks_intent_before_admit(tmp_path: Path) -> None:
    af_bin = harness.seam_af_bin()
    ctx, sroot, started = _setup_scoped_run(tmp_path, binary=af_bin)
    gate_proc = None
    abort_proc = None
    try:
        run_id = started.run_id
        assert run_id is not None
        gate_log = tmp_path / "gate.fault.log"
        abort_log = tmp_path / "abort.fault.log"
        status_file = tmp_path / "status.jsonl"
        marker = tmp_path / "child_executed"

        # 1. Pause gate at scope.joined:hang (after child joined leaf, before step 6 recheck).
        gate_proc = harness.popen_af_env(
            [
                "scope",
                "exec",
                "--run",
                run_id,
                "--role",
                "worker",
                "--attempt",
                "1",
                "--stdio",
                "pipe",
                "--status-file",
                str(status_file),
                "--",
                sys.executable,
                "-c",
                f"import pathlib; pathlib.Path({str(marker)!r}).write_text(\"RAN\")",
            ],
            cwd=ctx.path,
            home=ctx.home,
            state_root=ctx.state_root,
            binary=af_bin,
            env=_with_inherited_disable({
                "AF_TEST_FAULT": "scope.joined:hang",
                "AF_TEST_FAULT_LOG": str(gate_log),
            }),
        )
        hit = harness.wait_fault(gate_log, "scope.joined", timeout=10.0)
        _wait_stopped(hit.pid)

        # 2. While gate is paused, publish abort.intent and pause abort at abort.intent_written:hang.
        abort_proc = harness.popen_af_env(
            ["abort", "--run", run_id],
            cwd=ctx.path,
            home=ctx.home,
            state_root=ctx.state_root,
            binary=af_bin,
            env=_with_inherited_disable({
                "AF_TEST_FAULT": "abort.intent_written:hang",
                "AF_TEST_FAULT_LOG": str(abort_log),
                "AF_TEST_DISABLE": "guard,timer",
            }),
        )
        abort_hit = harness.wait_fault(abort_log, "abort.intent_written", timeout=10.0)
        _wait_stopped(abort_hit.pid)

        # 3. Resume gate -> step 6 MUST see abort.intent, kill leaf, refuse without exec,
        # AND drive full convergence handover standalone BEFORE abort_proc is resumed!
        os.kill(hit.pid, signal.SIGCONT)
        out, err = gate_proc.communicate(timeout=15.0)
        assert gate_proc.returncode == 2, f"out={out} err={err}"
        assert not marker.exists(), "child MUST NOT execute when intent appeared before admit!"
        lines = _read_status_lines(status_file)
        assert lines and lines[0]["scope"] == "refused" and lines[0]["code"] == "run_not_live", lines

        # Verify gate standalone handover converged P1b–P3 while abort_proc is STILL stopped!
        assert abort_proc.poll() is None, "abort_proc should still be paused during gate handover check"
        ok_p1b, why_p1b = harness.p1b_scope_and_cwd_clear(sroot, run_id, started.ws_path)
        assert ok_p1b, f"gate standalone handover failed P1b: {why_p1b}"
        ok_p2, why_p2 = harness.p2_no_residue(ctx.common, ctx.state_root, run_id, leader=ctx.path)
        assert ok_p2, f"gate standalone handover failed P2: {why_p2}"
        ok_p3, why_p3 = harness.p3_ledger_aborted(
            af_bin, ctx.path, ctx.common, run_id, state_root=ctx.state_root, home=ctx.home
        )
        assert ok_p3, f"gate standalone handover failed P3: {why_p3}"

        # Resume abort cleanly.
        os.kill(abort_hit.pid, signal.SIGCONT)
        abort_proc.communicate(timeout=15.0)
    finally:
        _cleanup_run_scope_pids(sroot, started.run_id)
        for p in (gate_proc, abort_proc):
            if p is not None and p.poll() is None:
                try:
                    os.kill(p.pid, signal.SIGKILL)
                except ProcessLookupError:
                    pass
                p.wait(timeout=5)
        harness.cleanup_scope_root(sroot)


# 7. test_gate_busy
def test_gate_busy(tmp_path: Path) -> None:
    af_bin = harness.seam_af_bin()
    ctx, sroot, started = _setup_scoped_run(tmp_path, binary=af_bin)
    holder = None
    try:
        run_id = started.run_id
        assert run_id is not None
        fault_log = tmp_path / "holder.fault.log"
        holder = harness.popen_af_env(
            ["continue", "--run", run_id],
            cwd=started.ws_path,
            home=ctx.home,
            state_root=ctx.state_root,
            binary=af_bin,
            env={
                "AF_TEST_FAULT": "continue.locked:hang",
                "AF_TEST_FAULT_LOG": str(fault_log),
            },
        )
        hit = harness.wait_fault(fault_log, "continue.locked", timeout=10.0)
        _wait_stopped(hit.pid)

        t0 = time.monotonic()
        res = harness.run_af_env(
            ["scope", "exec", "--run", run_id, "--role", "worker", "--attempt", "1", "--", "true"],
            cwd=ctx.path,
            home=ctx.home,
            state_root=ctx.state_root,
            binary=af_bin,
            timeout=20.0,
        )
        elapsed = time.monotonic() - t0
        assert res.returncode == 3, f"expected 3 (busy), got {res.returncode}: {res.stdout} {res.stderr}"
        assert _first_stderr_line(res.stderr).startswith("af: busy:"), res.stderr
        assert 4.9 <= elapsed <= 7.0, f"expected 5-7s lock timeout, got {elapsed:.2f}s"

        os.kill(hit.pid, signal.SIGCONT)
        holder.communicate(timeout=15.0)
    finally:
        if holder is not None and holder.poll() is None:
            try:
                os.kill(holder.pid, signal.SIGKILL)
            except ProcessLookupError:
                pass
            holder.wait(timeout=5)
        harness.cleanup_scope_root(sroot)


# 8. test_refusal_codes
def test_refusal_codes(tmp_path: Path) -> None:
    af_bin = harness.default_af_bin()
    ctx, sroot, started = _setup_scoped_run(tmp_path, binary=af_bin)
    try:
        run_id = started.run_id
        assert run_id is not None
        # stale_attempt
        r_stale = harness.run_af_env(
            ["scope", "exec", "--run", run_id, "--role", "worker", "--attempt", "9", "--", "true"],
            cwd=ctx.path,
            home=ctx.home,
            state_root=ctx.state_root,
            binary=af_bin,
        )
        assert r_stale.returncode == 2
        assert _first_stderr_line(r_stale.stderr).startswith("af: stale_attempt:"), r_stale.stderr

        # already_running
        ready = tmp_path / "rc.ready"
        p = harness.popen_af_env(
            [
                "scope",
                "exec",
                "--run",
                run_id,
                "--role",
                "worker",
                "--attempt",
                "1",
                "--stdio",
                "pipe",
                "--",
                sys.executable,
                "-c",
                f"import pathlib, time; pathlib.Path({str(ready)!r}).write_text(\"ok\"); time.sleep(30)",
            ],
            cwd=ctx.path,
            home=ctx.home,
            state_root=ctx.state_root,
            binary=af_bin,
        )
        try:
            _wait_file(ready)
            r_dup = harness.run_af_env(
                ["scope", "exec", "--run", run_id, "--role", "worker", "--attempt", "1", "--", "true"],
                cwd=ctx.path,
                home=ctx.home,
                state_root=ctx.state_root,
                binary=af_bin,
            )
            assert r_dup.returncode == 2
            assert _first_stderr_line(r_dup.stderr).startswith("af: already_running:"), r_dup.stderr
        finally:
            p.terminate()
            p.wait(timeout=10)

        # run_not_live
        ab = harness.run_af_env(
            ["abort", "--run", run_id],
            cwd=ctx.path,
            home=ctx.home,
            state_root=ctx.state_root,
            binary=af_bin,
        )
        assert ab.returncode == 0
        r_dead = harness.run_af_env(
            ["scope", "exec", "--run", run_id, "--role", "worker", "--attempt", "1", "--", "true"],
            cwd=ctx.path,
            home=ctx.home,
            state_root=ctx.state_root,
            binary=af_bin,
        )
        assert r_dead.returncode == 2
        assert _first_stderr_line(r_dead.stderr).startswith("af: run_not_live:"), r_dead.stderr
    finally:
        harness.cleanup_scope_root(sroot)


# 9. test_orphan_leaf_is_cleared
def test_orphan_leaf_is_cleared(tmp_path: Path) -> None:
    af_bin = harness.default_af_bin()
    ctx, sroot, started = _setup_scoped_run(tmp_path, binary=af_bin)
    sup = None
    try:
        run_id = started.run_id
        assert run_id is not None
        report = tmp_path / "orphan.json"
        sup = harness.popen_af_env(
            [
                "scope",
                "exec",
                "--run",
                run_id,
                "--role",
                "worker",
                "--attempt",
                "1",
                "--stdio",
                "pipe",
                "--",
                sys.executable,
                str(FAKE_WORKER),
                "--setsid-children",
                "1",
                "--report",
                str(report),
            ],
            cwd=started.ws_path,
            home=ctx.home,
            state_root=ctx.state_root,
            binary=af_bin,
        )
        data = json.loads(_wait_file(report, timeout_s=10.0))
        worker_pid = data["pid"]
        child_pids = data["child_pids"]
        assert len(child_pids) == 1
        assert _pid_alive(child_pids[0])

        # SIGKILL supervisor FIRST so it cannot race cleanup, then kill worker -> leaves orphan setsid child.
        os.kill(sup.pid, signal.SIGKILL)
        sup.wait(timeout=5)
        sup = None
        try:
            os.kill(worker_pid, signal.SIGKILL)
        except ProcessLookupError:
            pass
        assert _pid_alive(child_pids[0]), "setsid child should survive supervisor+worker SIGKILL"

        # Next scope exec MUST clear orphan leaf (killing old setsid child) and succeed.
        res = harness.run_af_env(
            ["scope", "exec", "--run", run_id, "--role", "worker", "--attempt", "1", "--stdio", "pipe", "--", "true"],
            cwd=ctx.path,
            home=ctx.home,
            state_root=ctx.state_root,
            binary=af_bin,
        )
        assert res.returncode == 0, res.stdout + res.stderr
        assert not _pid_alive(child_pids[0]), f"orphan setsid child {child_pids[0]} still alive!"
    finally:
        if sup is not None and sup.poll() is None:
            sup.kill()
            sup.wait(timeout=5)
        if "child_pids" in locals():
            _kill_pids(child_pids)
        _cleanup_run_scope_pids(sroot, started.run_id)
        harness.cleanup_repo_scopes(ctx, binary=af_bin)
        harness.cleanup_scope_root(sroot)


# 10. test_child_env
def test_child_env(tmp_path: Path) -> None:
    raw_bin = harness.default_af_bin()
    sup_dir = tmp_path / "sup-bin"
    sup_dir.mkdir(parents=True, exist_ok=True)
    af_bin = sup_dir / "af"
    shutil.copy2(raw_bin, af_bin)
    af_bin.chmod(0o755)
    repo_dir = tmp_path / "env-repo"
    home_dir = tmp_path / "env-home"
    xdg_state = tmp_path / "xdg-state"
    expected_state = xdg_state / "agent-flow"
    ctx = harness.new_repo(repo_dir, binary=af_bin, home=home_dir, state_root=expected_state)
    sroot = harness.scope_root(home=ctx.home, state_root=ctx.state_root, binary=af_bin)
    try:
        started = harness.start_run(ctx, binary=af_bin)
        assert started.result.returncode == 0
        run_id = started.run_id
        assert run_id is not None

        probe_file = tmp_path / "env_probe.json"
        script = (
            "import json, os, pathlib, subprocess; "
            f"doc = subprocess.run([\"af\", \"doctor\"], cwd={str(started.ws_path)!r}, capture_output=True, text=True); "
            f"pathlib.Path({str(probe_file)!r}).write_text(json.dumps({{"
            "\"AGENT_FLOW_STATE_ROOT\": os.environ.get(\"AGENT_FLOW_STATE_ROOT\"), "
            "\"AF_RUN\": os.environ.get(\"AF_RUN\"), "
            "\"AF_SCOPE_LEAF\": os.environ.get(\"AF_SCOPE_LEAF\"), "
            "\"DBUS_PRESENT\": \"DBUS_SESSION_BUS_ADDRESS\" in os.environ, "
            "\"PATH\": os.environ.get(\"PATH\", \"\"), "
            "\"doctor_rc\": doc.returncode, "
            "\"doctor_out\": doc.stdout"
            "}))"
        )
        # Invoke supervisor with XDG_STATE_HOME ONLY (no AGENT_FLOW_STATE_ROOT) + DBUS set.
        env = os.environ.copy()
        env.pop("AGENT_FLOW_STATE_ROOT", None)
        env["HOME"] = str(home_dir)
        env["XDG_STATE_HOME"] = str(xdg_state)
        env["DBUS_SESSION_BUS_ADDRESS"] = "unix:path=/tmp/fake-dbus-sock"
        res = subprocess.run(
            [
                str(af_bin),
                "scope",
                "exec",
                "--run",
                run_id,
                "--role",
                "worker",
                "--attempt",
                "1",
                "--stdio",
                "pipe",
                "--",
                sys.executable,
                "-c",
                script,
            ],
            cwd=str(ctx.path),
            env=env,
            capture_output=True,
            text=True,
            timeout=30,
        )
        assert res.returncode == 0, res.stdout + res.stderr
        probe = json.loads(probe_file.read_text(encoding="utf-8"))
        assert Path(probe["AGENT_FLOW_STATE_ROOT"]).resolve() == expected_state.resolve(), probe
        assert probe["AF_RUN"] == run_id, probe
        assert probe["AF_SCOPE_LEAF"] == "worker-1", probe
        assert probe["DBUS_PRESENT"] is False, probe
        assert probe["PATH"].split(":")[0] == str(af_bin.parent), probe["PATH"]
        doc = json.loads(probe["doctor_out"])["doctor"]
        assert doc["self"]["sha256"] == _sha256_file(af_bin), doc["self"]
    finally:
        harness.cleanup_repo_scopes(ctx, binary=af_bin)
        harness.cleanup_scope_root(sroot)


# 11. test_worker_leaf_is_not_human
def test_worker_leaf_is_not_human(tmp_path: Path) -> None:
    af_bin = harness.default_af_bin()
    ctx, sroot, started = _setup_scoped_run(tmp_path, binary=af_bin)
    try:
        run_id = started.run_id
        assert run_id is not None and started.ws_path is not None
        # Trigger leader drift approval block.
        (ctx.path / "README.md").write_text("user edited leader\n", encoding="utf-8")
        outside_blocked = harness.run_af_env(
            ["continue", "--run", run_id],
            cwd=started.ws_path,
            home=ctx.home,
            state_root=ctx.state_root,
            binary=af_bin,
            env=HUMAN_ENV,
        )
        assert outside_blocked.returncode == 2, outside_blocked.stdout + outside_blocked.stderr
        m = re.search(r"approval_command:\s+af continue --worktree \S+ --approve ([0-9a-f]{64})", outside_blocked.stdout)
        assert m, f"expected approval_command outside leaf: {outside_blocked.stdout}"
        token = m.group(1)

        # Inside worker leaf (even with AF_HUMAN_SURFACE=1 and CLAUDECODE=1!):
        # (a) `af continue` must NOT receive approval token;
        # (b) `af continue --approve <token>` MUST be refused;
        # (c) `af spec approve` MUST be refused (CONTRACTS.md §5.3)!
        leaf_probe = tmp_path / "leaf_approve.json"
        ws_name = f"int-{run_id}"
        child_script = (
            "import json, os, pathlib, subprocess; "
            "env = os.environ.copy(); env[\"AF_HUMAN_SURFACE\"] = \"1\"; env[\"CLAUDECODE\"] = \"1\"; "
            f"c1 = subprocess.run([{str(af_bin)!r}, \"continue\", \"--run\", {run_id!r}], cwd={str(started.ws_path)!r}, env=env, capture_output=True, text=True); "
            f"c2 = subprocess.run([{str(af_bin)!r}, \"continue\", \"--run\", {run_id!r}, \"--approve\", {token!r}], cwd={str(started.ws_path)!r}, env=env, capture_output=True, text=True); "
            f"c3 = subprocess.run([{str(af_bin)!r}, \"spec\", \"approve\", \"S1\", \"--worktree\", {ws_name!r}, \"--spec-rev\", \"1\"], cwd={str(started.ws_path)!r}, env=env, capture_output=True, text=True); "
            f"pathlib.Path({str(leaf_probe)!r}).write_text(json.dumps({{\"c1_rc\": c1.returncode, \"c1_out\": c1.stdout, \"c2_rc\": c2.returncode, \"c2_out\": c2.stdout, \"c2_err\": c2.stderr, \"c3_rc\": c3.returncode, \"c3_err\": c3.stderr}}))"
        )
        res = harness.run_af_env(
            [
                "scope",
                "exec",
                "--run",
                run_id,
                "--role",
                "worker",
                "--attempt",
                "1",
                "--stdio",
                "pipe",
                "--",
                sys.executable,
                "-c",
                child_script,
            ],
            cwd=ctx.path,
            home=ctx.home,
            state_root=ctx.state_root,
            binary=af_bin,
            env=HUMAN_ENV,
        )
        assert res.returncode == 0, res.stdout + res.stderr
        data = json.loads(leaf_probe.read_text(encoding="utf-8"))
        status_line = next(ln for ln in data["c1_out"].splitlines() if ln.startswith("status_json: "))
        status_obj = json.loads(status_line.split("status_json: ", 1)[1])
        assert status_obj["approval_command"] is None, f"worker leaf leaked approval_command: {status_obj}"
        assert token not in data["c1_out"], f"worker leaf leaked raw token: {data}"
        assert data["c2_rc"] == 2, f"worker leaf must NOT approve: {data}"
        assert data["c3_rc"] == 2 and "execution scope" in data["c3_err"], f"worker leaf must NOT run spec approve: {data}"
        recs = harness.ledger_records(ctx.common, run_id)
        assert not [r for r in recs if r.get("type") == "approval.leader_drift_ack"], recs

        # Outside leaf with human principal: same token MUST succeed!
        ok = harness.run_af_env(
            ["continue", "--run", run_id, "--approve", token],
            cwd=started.ws_path,
            home=ctx.home,
            state_root=ctx.state_root,
            binary=af_bin,
            env=HUMAN_ENV,
        )
        assert ok.returncode == 0, ok.stdout + ok.stderr
        recs_after = harness.ledger_records(ctx.common, run_id)
        assert [r for r in recs_after if r.get("type") == "approval.leader_drift_ack"], recs_after
    finally:
        harness.cleanup_repo_scopes(ctx, binary=af_bin)
        harness.cleanup_scope_root(sroot)


# 12. test_supervisor_takes_over_on_intent
def test_supervisor_takes_over_on_intent(tmp_path: Path) -> None:
    af_bin = harness.seam_af_bin()
    ctx, sroot, started = _setup_scoped_run(tmp_path, binary=af_bin)
    sup = None
    try:
        run_id = started.run_id
        assert run_id is not None and started.ws_path is not None
        report = tmp_path / "sup_takeover.json"
        # Fake worker inside leaf calls `af abort --run <run>` (publishes intent & exits 4)
        # while keeping a setsid child alive. Harness calls NOTHING else!
        sup = harness.popen_af_env(
            [
                "scope",
                "exec",
                "--run",
                run_id,
                "--role",
                "worker",
                "--attempt",
                "1",
                "--stdio",
                "pipe",
                "--",
                sys.executable,
                str(FAKE_WORKER),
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
            cwd=started.ws_path,
            home=ctx.home,
            state_root=ctx.state_root,
            binary=af_bin,
            env=_with_inherited_disable(),
        )
        data = json.loads(_wait_file(report, timeout_s=10.0))
        pids = [data["pid"], *data["child_pids"]]

        # Single shared 30s budget: supervisor's sup_watch must detect abort.intent and converge P1a-P3!
        deadline = time.monotonic() + 30.0
        sup.wait(timeout=max(0.1, deadline - time.monotonic()))
        scope_dir = sroot / f"run-{run_id}"
        harness.wait_until(
            lambda: harness.p1a_members_dead(pids, scope_dir),
            timeout_s=max(0.1, deadline - time.monotonic()),
        )
        harness.wait_until(
            lambda: harness.p1b_scope_and_cwd_clear(sroot, run_id, started.ws_path),
            timeout_s=max(0.1, deadline - time.monotonic()),
        )
        harness.wait_until(
            lambda: harness.p2_no_residue(ctx.common, ctx.state_root, run_id, leader=ctx.path),
            timeout_s=max(0.1, deadline - time.monotonic()),
        )
        ok, why = harness.p3_ledger_aborted(af_bin, ctx.path, ctx.common, run_id, state_root=ctx.state_root, home=ctx.home)
        assert ok, why
        assert time.monotonic() <= deadline, "P3 ledger replay exceeded single 30s convergence budget"
    finally:
        if sup is not None and sup.poll() is None:
            sup.kill()
            sup.wait(timeout=5)
        if "pids" in locals():
            _kill_pids(pids)
        _cleanup_run_scope_pids(sroot, started.run_id)
        harness.cleanup_scope_root(sroot)


# 13. test_work_reads_latest_and_is_interactive
def test_work_reads_latest_and_is_interactive(tmp_path: Path) -> None:
    af_bin = harness.default_af_bin()
    ctx, sroot, started = _setup_scoped_run(tmp_path, binary=af_bin)
    master_fd, slave_fd = pty.openpty()
    proc = None
    try:
        run_id = started.run_id
        assert run_id is not None and started.ws_path is not None
        # Rotate to attempt 2 via takeover so af work MUST read latest attempt (2), not hardcode 1!
        takeover = harness.run_af_env(
            ["continue", "--worktree", f"int-{run_id}", "--take-over"],
            cwd=started.ws_path,
            home=ctx.home,
            state_root=ctx.state_root,
            binary=af_bin,
            env=HUMAN_ENV,
        )
        assert takeover.returncode == 0, takeover.stdout + takeover.stderr
        receipt_copy = tmp_path / "seen_receipt.json"
        receipt_src = _receipt_path(ctx.common, run_id, "worker-2")
        script = (
            "import os, pathlib, sys; "
            f"pathlib.Path({str(receipt_copy)!r}).write_text(pathlib.Path({str(receipt_src)!r}).read_text()); "
            "is_tty = int(os.isatty(0)); "
            "fg_ok = int(os.tcgetpgrp(0) == os.getpgrp()); "
            "cwd = os.getcwd(); "
            "print(f\"READY {is_tty} {fg_ok} {cwd}\", flush=True); "
            "line = sys.stdin.readline().strip(); "
            "print(f\"ECHO:{line}\", flush=True)"
        )
        env = harness._build_env(
            {"AF_HUMAN_SURFACE": "1"},
            home=ctx.home,
            state_root=ctx.state_root,
        )
        def _attach_ctty() -> None:
            os.setsid()
            fcntl.ioctl(0, termios.TIOCSCTTY, 0)

        proc = subprocess.Popen(
            [str(af_bin), "work", "--run", run_id, "--", sys.executable, "-c", script],
            cwd=str(ctx.path),
            env=env,
            stdin=slave_fd,
            stdout=slave_fd,
            stderr=slave_fd,
            preexec_fn=_attach_ctty,
            close_fds=True,
        )
        os.close(slave_fd)
        slave_fd = -1

        transcript = ""
        sent = False
        deadline = time.monotonic() + 15.0
        while time.monotonic() < deadline:
            r, _, _ = select.select([master_fd], [], [], 0.1)
            if r:
                try:
                    chunk = os.read(master_fd, 4096).decode("utf-8", errors="replace")
                except OSError:
                    break
                if not chunk:
                    break
                transcript += chunk
                if not sent and "READY " in transcript:
                    os.write(master_fd, b"hello-af-work\n")
                    sent = True
                if "ECHO:hello-af-work" in transcript:
                    break
            elif proc.poll() is not None:
                break

        rc = proc.wait(timeout=10.0)
        assert rc == 0, f"af work rc={rc}, transcript={transcript!r}"
        assert "READY 1 1 " in transcript, transcript
        assert str(started.ws_path.resolve()) in transcript, transcript
        assert "ECHO:hello-af-work" in transcript, transcript
        rec = json.loads(receipt_copy.read_text(encoding="utf-8"))
        assert rec["state"] == "admitted"
        assert rec["attempt"] == 2
        assert rec["leaf"] == "worker-2"
        assert rec["run"] == run_id
    finally:
        if slave_fd >= 0:
            os.close(slave_fd)
        os.close(master_fd)
        if proc is not None and proc.poll() is None:
            proc.kill()
            proc.wait(timeout=5)
        harness.cleanup_repo_scopes(ctx, binary=af_bin)
        harness.cleanup_scope_root(sroot)


# 14. test_root_is_same_from_anywhere
def test_root_is_same_from_anywhere(tmp_path: Path) -> None:
    af_bin = harness.default_af_bin()
    ctx, sroot, started = _setup_scoped_run(tmp_path, binary=af_bin)
    try:
        run_id = started.run_id
        assert run_id is not None and started.ws_path is not None

        # Shell 1 (caller's current cgroup)
        cg1 = Path("/proc/self/cgroup").read_text(encoding="utf-8").strip()
        d1 = harness.run_af_env(
            ["doctor"],
            cwd=started.ws_path,
            home=ctx.home,
            state_root=ctx.state_root,
            binary=af_bin,
        )
        assert d1.returncode in (0, 1), d1.stdout + d1.stderr
        root1 = json.loads(d1.stdout)["doctor"]["scope"]["root"]

        # Shell 2: DIFFERENT cgroup (second run's sibling leaf, ZERO systemd-run --user dependency!)
        # AND DIFFERENT AGENT_FLOW_STATE_ROOT with NO template scope.json!
        # Proves `af doctor` reads run_a's pinned `<run_dir>/scope.json` rather than caller template.
        run_b = harness.start_run(ctx, binary=af_bin)
        assert run_b.result.returncode == 0 and run_b.run_id is not None
        other_state = tmp_path / "shell2-no-template-state"
        other_state.mkdir(parents=True, exist_ok=True)
        d2_out = tmp_path / "doctor_shell2.json"
        script2 = (
            "import json, os, pathlib, subprocess; "
            "env = os.environ.copy(); "
            f"env['AGENT_FLOW_STATE_ROOT'] = {str(other_state)!r}; "
            f"r = subprocess.run([{str(af_bin)!r}, 'doctor'], cwd={str(started.ws_path)!r}, env=env, capture_output=True, text=True); "
            "cg = pathlib.Path('/proc/self/cgroup').read_text(encoding='utf-8').strip(); "
            f"pathlib.Path({str(d2_out)!r}).write_text(json.dumps({{'rc': r.returncode, 'out': r.stdout, 'cg': cg}}))"
        )
        r2 = harness.run_af_env(
            [
                "scope",
                "exec",
                "--run",
                run_b.run_id,
                "--role",
                "worker",
                "--attempt",
                "1",
                "--stdio",
                "pipe",
                "--",
                sys.executable,
                "-c",
                script2,
            ],
            cwd=ctx.path,
            home=ctx.home,
            state_root=ctx.state_root,
            binary=af_bin,
        )
        assert r2.returncode == 0, r2.stdout + r2.stderr
        d2_data = json.loads(d2_out.read_text(encoding="utf-8"))
        assert d2_data["rc"] in (0, 1), d2_data
        root2 = json.loads(d2_data["out"])["doctor"]["scope"]["root"]
        cg2 = d2_data["cg"]

        # Shell 3 (inside run_a's own worker leaf via af scope exec)
        d3_out = tmp_path / "doctor_in_leaf.json"
        script3 = (
            "import json, pathlib, subprocess; "
            f"r = subprocess.run([{str(af_bin)!r}, 'doctor'], cwd={str(started.ws_path)!r}, capture_output=True, text=True); "
            "cg = pathlib.Path('/proc/self/cgroup').read_text(encoding='utf-8').strip(); "
            f"pathlib.Path({str(d3_out)!r}).write_text(json.dumps({{'rc': r.returncode, 'out': r.stdout, 'cg': cg}}))"
        )
        r3 = harness.run_af_env(
            [
                "scope",
                "exec",
                "--run",
                run_id,
                "--role",
                "worker",
                "--attempt",
                "1",
                "--stdio",
                "pipe",
                "--",
                sys.executable,
                "-c",
                script3,
            ],
            cwd=ctx.path,
            home=ctx.home,
            state_root=ctx.state_root,
            binary=af_bin,
        )
        assert r3.returncode == 0, r3.stdout + r3.stderr
        d3_data = json.loads(d3_out.read_text(encoding="utf-8"))
        assert d3_data["rc"] in (0, 1), d3_data
        root3 = json.loads(d3_data["out"])["doctor"]["scope"]["root"]
        cg3 = d3_data["cg"]

        assert len({cg1, cg2, cg3}) == 3, f"expected 3 distinct cgroups, got {(cg1, cg2, cg3)}"
        assert Path(root1).resolve() == sroot.resolve()
        assert root1 == root2 == root3, (root1, root2, root3)
    finally:
        harness.cleanup_repo_scopes(ctx, binary=af_bin)
        harness.cleanup_scope_root(sroot)


# 15. test_scope_pinned_to_run
def test_scope_pinned_to_run(tmp_path: Path) -> None:
    af_bin = harness.seam_af_bin()
    ctx, sroot, started = _setup_scoped_run(tmp_path, binary=af_bin)
    sup = None
    try:
        run_id = started.run_id
        assert run_id is not None and started.ws_path is not None
        report = tmp_path / "pinned.json"
        sup = harness.popen_af_env(
            [
                "scope",
                "exec",
                "--run",
                run_id,
                "--role",
                "worker",
                "--attempt",
                "1",
                "--stdio",
                "pipe",
                "--",
                sys.executable,
                str(FAKE_WORKER),
                "--setsid-children",
                "1",
                "--report",
                str(report),
            ],
            cwd=started.ws_path,
            home=ctx.home,
            state_root=ctx.state_root,
            binary=af_bin,
        )
        data = json.loads(_wait_file(report, timeout_s=10.0))
        pids = [data["pid"], *data["child_pids"]]

        # SIGKILL supervisor (worker dies via PDEATHSIG, setsid child stays in leaf).
        os.kill(sup.pid, signal.SIGKILL)
        sup.wait(timeout=5)
        sup = None
        assert _pid_alive(data["child_pids"][0])

        # Terminal B: DIFFERENT AGENT_FLOW_STATE_ROOT with NO template scope.json!
        state_b = tmp_path / "state-terminal-b"
        state_b.mkdir(parents=True, exist_ok=True)
        ab = harness.run_af_env(
            ["abort", "--run", run_id],
            cwd=ctx.path,
            home=ctx.home,
            state_root=state_b,
            binary=af_bin,
            env=_with_inherited_disable(),
        )
        assert ab.returncode == 0, ab.stdout + ab.stderr
        scope_dir = sroot / f"run-{run_id}"
        ok1, why1 = harness.p1a_members_dead(pids, scope_dir)
        assert ok1, why1
        ok2, why2 = harness.p1b_scope_and_cwd_clear(sroot, run_id, started.ws_path)
        assert ok2, why2
        ok3, why3 = harness.p2_no_residue(ctx.common, ctx.state_root, run_id, leader=ctx.path)
        assert ok3, why3
        ok4, why4 = harness.p3_ledger_aborted(af_bin, ctx.path, ctx.common, run_id, state_root=ctx.state_root, home=ctx.home)
        assert ok4, why4
    finally:
        if sup is not None and sup.poll() is None:
            sup.kill()
            sup.wait(timeout=5)
        if "pids" in locals():
            _kill_pids(pids)
        _cleanup_run_scope_pids(sroot, started.run_id)
        harness.cleanup_scope_root(sroot)


# 16. test_no_scope_run_is_78
def test_no_scope_run_is_78(tmp_path: Path) -> None:
    af_bin = harness.default_af_bin()
    ctx = harness.new_repo(
        tmp_path / "noscope-repo",
        binary=af_bin,
        home=tmp_path / "noscope-home",
        state_root=tmp_path / "noscope-state",
    )
    # Start WITHOUT af scope init (no template scope.json).
    started = harness.start_run(ctx, binary=af_bin)
    assert started.result.returncode == 0, started.result.stdout + started.result.stderr
    run_id = started.run_id
    assert run_id is not None

    r_exec = harness.run_af_env(
        ["scope", "exec", "--run", run_id, "--role", "worker", "--attempt", "1", "--", "true"],
        cwd=ctx.path,
        home=ctx.home,
        state_root=ctx.state_root,
        binary=af_bin,
    )
    assert r_exec.returncode == 78, r_exec.stdout + r_exec.stderr
    assert _first_stderr_line(r_exec.stderr).startswith("af: no_scope:"), r_exec.stderr

    r_work = harness.run_af_env(
        ["work", "--run", run_id, "--", "true"],
        cwd=ctx.path,
        home=ctx.home,
        state_root=ctx.state_root,
        binary=af_bin,
    )
    assert r_work.returncode == 78, r_work.stdout + r_work.stderr
    assert _first_stderr_line(r_work.stderr).startswith("af: no_scope:"), r_work.stderr

    r_abort = harness.run_af_env(
        ["abort", "--run", run_id],
        cwd=ctx.path,
        home=ctx.home,
        state_root=ctx.state_root,
        binary=af_bin,
    )
    assert r_abort.returncode == 0, r_abort.stdout + r_abort.stderr


# 17. test_zombie_supervisor_is_dead
def test_zombie_supervisor_is_dead(tmp_path: Path) -> None:
    af_bin = harness.default_af_bin()
    ctx, sroot, started = _setup_scoped_run(tmp_path, binary=af_bin)
    keeper = None
    try:
        run_id = started.run_id
        assert run_id is not None and started.ws_path is not None
        report = tmp_path / "zombie_worker.json"
        sup_pid_file = tmp_path / "zombie_sup.pid"

        # Spawn a parent helper that launches `af scope exec` and deliberately
        # does NOT wait() on it after we SIGKILL the supervisor -> zombie `Z`!
        keeper_script = (
            "import os, pathlib, subprocess, sys, time; "
            f"p = subprocess.Popen([{str(af_bin)!r}, \"scope\", \"exec\", \"--run\", {run_id!r}, \"--role\", \"worker\", \"--attempt\", \"1\", \"--stdio\", \"pipe\", \"--\", {sys.executable!r}, {str(FAKE_WORKER)!r}, \"--setsid-children\", \"1\", \"--report\", {str(report)!r}], cwd={str(ctx.path)!r}); "
            f"pathlib.Path({str(sup_pid_file)!r}).write_text(str(p.pid)); "
            "time.sleep(60)"
        )
        keeper = subprocess.Popen(
            [sys.executable, "-c", keeper_script],
            env=harness._build_env(None, home=ctx.home, state_root=ctx.state_root),
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
        )
        sup_pid = int(_wait_file(sup_pid_file, timeout_s=10.0).strip())
        data = json.loads(_wait_file(report, timeout_s=10.0))
        orphan_child = data["child_pids"][0]

        os.kill(sup_pid, signal.SIGKILL)
        # Wait until supervisor is a zombie `Z`.
        harness.wait_until(
            lambda: (_proc_stat_state(sup_pid) == "Z", f"state={_proc_stat_state(sup_pid)}"),
            timeout_s=5.0,
        )

        # Gate MUST see zombie supervisor as dead via still_running(), clear orphan leaf, and admit!
        res = harness.run_af_env(
            ["scope", "exec", "--run", run_id, "--role", "worker", "--attempt", "1", "--stdio", "pipe", "--", "true"],
            cwd=ctx.path,
            home=ctx.home,
            state_root=ctx.state_root,
            binary=af_bin,
        )
        assert res.returncode == 0, res.stdout + res.stderr
        assert not _pid_alive(orphan_child)
    finally:
        if keeper is not None and keeper.poll() is None:
            keeper.kill()
            keeper.wait(timeout=5)
        if "orphan_child" in locals():
            _kill_pids([orphan_child])
        harness.cleanup_repo_scopes(ctx, binary=af_bin)
        harness.cleanup_scope_root(sroot)


# 18. test_old_supervisor_does_not_kill_new_worker
def test_old_supervisor_does_not_kill_new_worker(tmp_path: Path) -> None:
    af_bin = harness.seam_af_bin()
    ctx, sroot, started = _setup_scoped_run(tmp_path, binary=af_bin)
    old_sup = None
    new_sup = None
    try:
        run_id = started.run_id
        assert run_id is not None
        old_log = tmp_path / "old_sup.fault.log"

        # 1. Launch old supervisor that hangs right after worker exits, before cleanup.
        old_sup = harness.popen_af_env(
            ["scope", "exec", "--run", run_id, "--role", "worker", "--attempt", "1", "--stdio", "pipe", "--", "true"],
            cwd=ctx.path,
            home=ctx.home,
            state_root=ctx.state_root,
            binary=af_bin,
            env=_with_inherited_disable({
                "AF_TEST_FAULT": "sup.child_exited:hang",
                "AF_TEST_FAULT_LOG": str(old_log),
            }),
        )
        old_hit = harness.wait_fault(old_log, "sup.child_exited", timeout=10.0)
        _wait_stopped(old_hit.pid)

        # 2. Normal gate (without disabling gate_live_sup) waits ~2s for live old supervisor,
        # then refuses with already_running! (Keeping phase 2 on default flags guarantees
        # AF_TEST_DISABLE=gate_live_sup,sup_identity reaches phase 3 and directly proves X42!)
        t0 = time.monotonic()
        r_refuse = harness.run_af_env(
            ["scope", "exec", "--run", run_id, "--role", "worker", "--attempt", "1", "--", "true"],
            cwd=ctx.path,
            home=ctx.home,
            state_root=ctx.state_root,
            binary=af_bin,
        )
        elapsed = time.monotonic() - t0
        assert r_refuse.returncode == 2, r_refuse.stdout + r_refuse.stderr
        assert _first_stderr_line(r_refuse.stderr).startswith("af: already_running:"), r_refuse.stderr
        assert 1.8 <= elapsed <= 2.5, f"gate step 4 should wait ~2s (1.8-2.5s) for live old supervisor, got {elapsed:.2f}s"

        # 3. With AF_TEST_DISABLE=gate_live_sup, new worker attaches to the SAME leaf name!
        new_ready = tmp_path / "new_worker.pid"
        new_sup = harness.popen_af_env(
            [
                "scope",
                "exec",
                "--run",
                run_id,
                "--role",
                "worker",
                "--attempt",
                "1",
                "--stdio",
                "pipe",
                "--",
                sys.executable,
                "-c",
                f"import os, pathlib, time; pathlib.Path({str(new_ready)!r}).write_text(str(os.getpid())); time.sleep(30)",
            ],
            cwd=ctx.path,
            home=ctx.home,
            state_root=ctx.state_root,
            binary=af_bin,
            env={"AF_TEST_DISABLE": "gate_live_sup"},
        )
        new_worker_pid = int(_wait_file(new_ready, timeout_s=10.0).strip())
        assert _pid_alive(new_worker_pid)

        # 4. Resume old supervisor -> MUST see receipt belongs to new supervisor, kill NOTHING!
        os.kill(old_hit.pid, signal.SIGCONT)
        old_sup.communicate(timeout=10.0)
        old_sup = None
        time.sleep(0.3)
        assert _pid_alive(new_worker_pid), "old supervisor MUST NOT kill new worker (sup_identity)!"
        assert new_sup.poll() is None
    finally:
        for p in (old_sup, new_sup):
            if p is not None and p.poll() is None:
                try:
                    os.kill(p.pid, signal.SIGKILL)
                except ProcessLookupError:
                    pass
                p.wait(timeout=5)
        if "new_worker_pid" in locals():
            _kill_pids([new_worker_pid])
        _cleanup_run_scope_pids(sroot, started.run_id)
        harness.cleanup_repo_scopes(ctx, binary=af_bin)
        harness.cleanup_scope_root(sroot)


# 19. test_inscope_af_does_not_sweep
def test_inscope_af_does_not_sweep(tmp_path: Path) -> None:
    af_bin = harness.seam_af_bin()
    ctx, sroot, run_a = _setup_scoped_run(tmp_path, binary=af_bin, name="sweep-repo")
    sup_b = None
    try:
        run_a_id = run_a.run_id
        assert run_a_id is not None and run_a.ws_path is not None
        # Start second live run B in the same repo.
        run_b = harness.start_run(ctx, binary=af_bin)
        assert run_b.result.returncode == 0, run_b.result.stdout + run_b.result.stderr
        run_b_id = run_b.run_id
        assert run_b_id is not None and run_b.ws_path is not None

        # Start worker inside run B's leaf BEFORE aborting run A so run B's outer
        # `scope exec` does not sweep run A before the in-leaf `af continue` runs.
        ready_file = tmp_path / "worker_b.ready"
        go_file = tmp_path / "worker_b.go"
        inleaf_out = tmp_path / "inleaf_continue.json"
        script = (
            "import json, pathlib, subprocess, time\n"
            f"pathlib.Path({str(ready_file)!r}).write_text('READY')\n"
            f"go = pathlib.Path({str(go_file)!r})\n"
            "deadline = time.monotonic() + 20.0\n"
            "while not go.exists() and time.monotonic() < deadline:\n"
            "    time.sleep(0.02)\n"
            f"r = subprocess.run([{str(af_bin)!r}, 'continue', '--run', {run_b_id!r}], cwd={str(run_b.ws_path)!r}, capture_output=True, text=True)\n"
            f"pathlib.Path({str(inleaf_out)!r}).write_text(json.dumps({{'rc': r.returncode, 'out': r.stdout, 'err': r.stderr}}))\n"
        )
        sup_b = harness.popen_af_env(
            [
                "scope",
                "exec",
                "--run",
                run_b_id,
                "--role",
                "worker",
                "--attempt",
                "1",
                "--stdio",
                "pipe",
                "--",
                sys.executable,
                "-c",
                script,
            ],
            cwd=ctx.path,
            home=ctx.home,
            state_root=ctx.state_root,
            binary=af_bin,
            env=_with_inherited_disable(),
        )
        _wait_file(ready_file, timeout_s=10.0)

        # Put run A into "intent-only, no live actor" state while worker B is already in leaf.
        fault_log = tmp_path / "run_a_abort.log"
        ab = harness.run_af_env(
            ["abort", "--run", run_a_id],
            cwd=ctx.path,
            home=ctx.home,
            state_root=ctx.state_root,
            binary=af_bin,
            env={
                "AF_TEST_FAULT": "abort.intent_written:kill",
                "AF_TEST_FAULT_LOG": str(fault_log),
                "AF_TEST_DISABLE": "guard,sup_watch,timer",
            },
        )
        assert ab.returncode != 0
        harness.wait_fault(fault_log, "abort.intent_written", timeout=5.0)
        intent_a = ctx.common / "agent-flow" / "runs" / run_a_id / "abort.intent"
        assert intent_a.exists()

        # Trigger worker inside run B's leaf to call `af continue --run <run_b>`.
        # It MUST succeed without EACCES and MUST NOT sweep run A!
        go_file.write_text("GO", encoding="utf-8")
        out_b, err_b = sup_b.communicate(timeout=20.0)
        assert sup_b.returncode == 0, out_b + err_b
        inleaf = json.loads(inleaf_out.read_text(encoding="utf-8"))
        assert inleaf["rc"] == 0, inleaf
        assert "EACCES" not in inleaf["err"] and "Permission denied" not in inleaf["err"], inleaf
        # Run A must STILL have its pending intent untouched and pending_cleanup (non-vacuous:
        # AF_TEST_DISABLE=inleaf_no_sweep runs sweep_other_runs -> Landlock Permission denied on stderr).
        assert intent_a.exists(), "in-scope af MUST NOT sweep another run's pending intent!"
        doc_before = harness.run_af_env(
            ["doctor"],
            cwd=ctx.path,
            home=ctx.home,
            state_root=ctx.state_root,
            binary=af_bin,
        )
        pending_before = json.loads(doc_before.stdout)["doctor"]["pending_cleanup"]
        assert any(row["run"] == run_a_id and "promote" in row["pending"] for row in pending_before), pending_before
        recs_a_before = harness.ledger_records(ctx.common, run_a_id)
        assert not [r for r in recs_a_before if r.get("type") == "run.aborted"], recs_a_before

        # Now ONE out-of-scope af verb converges run A to P1a-P3 and clears pending_cleanup!
        out_verb = harness.run_af_env(
            ["continue", "--run", run_b_id],
            cwd=run_b.ws_path,
            home=ctx.home,
            state_root=ctx.state_root,
            binary=af_bin,
        )
        assert out_verb.returncode == 0, out_verb.stdout + out_verb.stderr
        ok_p3, why_p3 = harness.p3_ledger_aborted(af_bin, ctx.path, ctx.common, run_a_id, state_root=ctx.state_root, home=ctx.home)
        assert ok_p3, why_p3
        ok_p2, why_p2 = harness.p2_no_residue(ctx.common, ctx.state_root, run_a_id, leader=ctx.path)
        assert ok_p2, why_p2
        doc_after = harness.run_af_env(
            ["doctor"],
            cwd=ctx.path,
            home=ctx.home,
            state_root=ctx.state_root,
            binary=af_bin,
        )
        pending_after = json.loads(doc_after.stdout)["doctor"]["pending_cleanup"]
        assert not any(row["run"] == run_a_id for row in pending_after), pending_after
    finally:
        if sup_b is not None and sup_b.poll() is None:
            sup_b.kill()
            sup_b.wait(timeout=5)
        harness.cleanup_repo_scopes(ctx, binary=af_bin)
        harness.cleanup_scope_root(sroot)


_SKILL_HOUSE_RULES = (
    "---\n"
    "name: house-rules\n"
    "description: house rules\n"
    "---\n"
    "# House rules\n\n"
    "Always write the test first.\n"
)

_FIXTURE_TEAM_YAML = (
    "schema: 1\n"
    "stacks:\n"
    "  - {id: default, profile: fixture, root: .}\n"
)


def _setup_pin_fixture_repo(
    tmp_path: Path,
    *,
    binary: Path,
    name: str = "pin-repo",
    with_reviewers: bool = False,
) -> harness.RepoContext:
    repo_dir = tmp_path / name
    files = {
        "gate.py": harness.PASS_GATE_SCRIPT,
        "pyproject.toml": "[project]\nname = \"pin-fixture\"\n",
        "package.json": "{\"dependencies\": {\"next\": \"14\"}}\n",
        ".agent-flow/profiles/fixture.yaml": harness.FIXTURE_PROFILE_YAML,
        ".agent-flow/team.yaml": _FIXTURE_TEAM_YAML,
        ".agent-flow/local-skills/house-rules/SKILL.md": _SKILL_HOUSE_RULES,
    }
    install_args: tuple[str, ...] = ("--ci",)
    if with_reviewers:
        fixtures = harness.write_fixture_reviewers(tmp_path / f"{name}-fixture-bin", {})
        install_args = (
            "--ci",
            "--toolchain",
            f"claude={fixtures['claude']}",
            "--toolchain",
            f"codex={fixtures['codex']}",
        )
    return harness.new_repo(
        repo_dir,
        files=files,
        binary=binary,
        home=tmp_path / f"{name}-home",
        state_root=tmp_path / f"{name}-state",
        install_args=install_args,
    )


def _snapshot_files(paths: list[Path]) -> dict[Path, bytes | None]:
    import hashlib

    out: dict[Path, bytes | None] = {}
    for p in paths:
        out[p] = hashlib.sha256(p.read_bytes()).digest() if p.exists() else None
    return out


def _af_run_digest(ctx: harness.RepoContext, run_id: str, binary: Path) -> tuple[str, int, dict]:
    """Read-only verification via `af replay` and `af status` alongside file snapshot."""
    rep = harness.run_af_env(
        ["replay", "--run", run_id],
        cwd=ctx.path,
        home=ctx.home,
        state_root=ctx.state_root,
        binary=binary,
    )
    assert rep.returncode == 0, rep.stdout + rep.stderr
    rdoc = json.loads(rep.stdout)
    st = harness.run_af_env(
        ["status", "--run", run_id],
        cwd=ctx.path,
        home=ctx.home,
        state_root=ctx.state_root,
        binary=binary,
    )
    assert st.returncode == 0, st.stdout + st.stderr
    sdoc = json.loads(st.stdout.splitlines()[0])
    for row in sdoc.get("runs", []):
        row.pop("idle_for_s", None)
        row.pop("elapsed", None)
    return (rdoc["decisions_sha256"], int(rdoc["records"]), sdoc)


def _guarded_repo_files(ctx: harness.RepoContext, run_id: str | None = None) -> list[Path]:
    paths = [
        ctx.common / "agent-flow" / "skills-staging.json",
        ctx.common / "agent-flow" / "stacks-staging.json",
        ctx.path / ".agent-flow" / "team.yaml",
        ctx.path / ".agent-flow" / "skills.local.yaml",
        ctx.path / ".agent-flow" / "stacks.local.yaml",
    ]
    if run_id is not None:
        paths.append(ctx.common / "agent-flow" / "runs" / run_id / "ledger.jsonl")
    return paths


# 20. test_inscope_pin_verbs_refused
def test_inscope_pin_verbs_refused(tmp_path: Path) -> None:
    af_bin = harness.seam_af_bin()
    ctx = _setup_pin_fixture_repo(tmp_path, binary=af_bin, name="pin-refuse")
    # Confirm fixture actually exposes `stack detect` candidates for `stack confirm --from-detect`.
    det = harness.run_af_env(
        ["stack", "detect", "--json"],
        cwd=ctx.path,
        home=ctx.home,
        state_root=ctx.state_root,
        binary=af_bin,
    )
    assert det.returncode == 0, det.stdout + det.stderr
    cands = json.loads(det.stdout)["candidates"]
    assert any(c.get("profile") == "python" and c.get("root") == "." for c in cands), cands

    with harness.scope_root_ctx(
        home=ctx.home, state_root=ctx.state_root, binary=af_bin, repo=ctx
    ) as sroot:
        started = harness.start_run(ctx, composition="core-stage1", profile="fixture", binary=af_bin)
        assert started.result.returncode == 0, started.result.stdout + started.result.stderr
        run_id = started.run_id
        assert run_id is not None

        guarded = _guarded_repo_files(ctx, run_id)
        before_files = _snapshot_files(guarded)
        before_af = _af_run_digest(ctx, run_id, af_bin)

        # 14 write verbs (both `skill add` forms + bare `af skill` Verb::Pick + `--dry-run` variants).
        write_cmds: list[list[str]] = [
            ["skill", "attach", "house-rules", "--node", "work"],
            ["skill", "attach", "house-rules", "--node", "work", "--dry-run"],
            ["skill", "detach", "house-rules", "--node", "work"],
            ["skill", "detach", "house-rules", "--node", "work", "--dry-run"],
            ["skill", "add", ".agent-flow/local-skills/house-rules"],
            ["skill", "add", ".agent-flow/local-skills/house-rules", "--dry-run"],
            ["skill", "add", "house-rules@localsrc"],
            ["skill", "add", "house-rules@localsrc", "--dry-run"],
            ["skill", "apply"],
            ["skill", "apply", "--dry-run"],
            ["skill", "remove", "house-rules"],
            ["skill", "remove", "house-rules", "--dry-run"],
            ["skill", "source", "add", "localsrc", "--kind", "path", "--url", "../localsrc"],
            ["skill", "source", "add", "localsrc", "--kind", "path", "--url", "../localsrc", "--dry-run"],
            ["skill", "source", "remove", "localsrc"],
            ["skill", "source", "remove", "localsrc", "--dry-run"],
            ["skill", "sync"],
            ["skill", "sync", "--dry-run"],
            ["skill", "update", "--all"],
            ["skill", "update", "--all", "--dry-run"],
            ["stack", "confirm", "--from-detect", "--select", "python:."],
            ["stack", "confirm", "--from-detect", "--select", "python:.", "--dry-run"],
            ["stack", "set", "default", "--profile", "fixture", "--root", ".", "--gates-always"],
            ["stack", "set", "default", "--profile", "fixture", "--root", ".", "--gates-always", "--dry-run"],
            ["stack", "remove", "default"],
            ["stack", "remove", "default", "--dry-run"],
            ["stack", "apply"],
            ["stack", "apply", "--dry-run"],
            ["skill"],
            # B1 regression: operand `"help"`, option value `-h`, and `--project` MUST NOT bypass gate.
            ["skill", "add", "help"],
            ["skill", "remove", "help"],
            ["skill", "source", "remove", "help"],
            ["stack", "confirm", "help"],
            ["stack", "remove", "help"],
            ["skill", "source", "add", "localsrc", "--kind", "path", "--url", "-h"],
            ["--project", "p1", "skill", "apply"],
            ["--project=p1", "stack", "set", "default", "--profile", "fixture", "--root", "."],
            ["stack", "set", "default", "--profile", "fixture", "--root", "--project=x", "--provision-root", "-h", "--gates-always"],
            ["skill", "add", "house-rules@localsrc", "--path", "--project=x", "--node", "-h"],
        ]

        results_file = tmp_path / "pin_refuse_results.json"
        worker_script = (
            "import fcntl, json, os, pathlib, pty, select, subprocess, termios\n"
            f"cmds = {write_cmds!r}\n"
            f"af_bin = {str(af_bin)!r}\n"
            f"cwd = {str(ctx.path)!r}\n"
            "env = os.environ.copy()\n"
            "env['AF_HUMAN_SURFACE'] = '1'\n"
            "env['CLAUDECODE'] = '1'\n"
            "env.pop('CI', None)\n"
            "is_tty = os.isatty(0) and os.isatty(2)\n"
            "def run_picker_pty():\n"
            "    m_fd, s_fd = pty.openpty()\n"
            "    def attach_ctty():\n"
            "        os.setsid()\n"
            "        fcntl.ioctl(0, termios.TIOCSCTTY, 0)\n"
            "    p = subprocess.Popen([af_bin, 'skill'], cwd=cwd, env=env, stdin=s_fd, stdout=subprocess.PIPE, stderr=s_fd, preexec_fn=attach_ctty, close_fds=True)\n"
            "    os.close(s_fd)\n"
            "    buf = bytearray()\n"
            "    prompts = 0\n"
            "    try:\n"
            "        while True:\n"
            "            rlist, _, _ = select.select([m_fd], [], [], 5.0)\n"
            "            if not rlist:\n"
            "                if p.poll() is not None:\n"
            "                    break\n"
            "                continue\n"
            "            try:\n"
            "                chunk = os.read(m_fd, 4096)\n"
            "            except OSError:\n"
            "                break\n"
            "            if not chunk:\n"
            "                break\n"
            "            buf.extend(chunk)\n"
            "            if buf.count(b'empty cancels') > prompts:\n"
            "                prompts = buf.count(b'empty cancels')\n"
            "                os.write(m_fd, b'\\x04')\n"
            "        out_b, _ = p.communicate(timeout=10)\n"
            "    finally:\n"
            "        os.close(m_fd)\n"
            "    return p.returncode, out_b.decode('utf-8', errors='replace'), buf.decode('utf-8', errors='replace')\n"
            "rows = []\n"
            "for argv in cmds:\n"
            "    if argv == ['skill']:\n"
            "        rc, out_s, err_s = run_picker_pty()\n"
            "        rows.append({'argv': argv, 'rc': rc, 'stdout': out_s, 'stderr': err_s})\n"
            "    else:\n"
            "        r = subprocess.run([af_bin, *argv], cwd=cwd, env=env, stdin=subprocess.DEVNULL, capture_output=True, text=True, timeout=15)\n"
            "        rows.append({'argv': argv, 'rc': r.returncode, 'stdout': r.stdout, 'stderr': r.stderr})\n"
            f"pathlib.Path({str(results_file)!r}).write_text(json.dumps({{'is_tty': is_tty, 'rows': rows}}), encoding='utf-8')\n"
        )

        master_fd, slave_fd = pty.openpty()
        proc = None
        try:
            env = harness._build_env(
                _with_inherited_disable({"AF_HUMAN_SURFACE": "1"}),
                home=ctx.home,
                state_root=ctx.state_root,
            )

            def _attach_ctty() -> None:
                os.setsid()
                fcntl.ioctl(0, termios.TIOCSCTTY, 0)

            proc = subprocess.Popen(
                [
                    str(af_bin),
                    "scope",
                    "exec",
                    "--run",
                    run_id,
                    "--role",
                    "worker",
                    "--attempt",
                    "1",
                    "--stdio",
                    "inherit",
                    "--",
                    sys.executable,
                    "-c",
                    worker_script,
                ],
                cwd=str(ctx.path),
                env=env,
                stdin=slave_fd,
                stdout=slave_fd,
                stderr=slave_fd,
                preexec_fn=_attach_ctty,
                close_fds=True,
            )
            os.close(slave_fd)
            slave_fd = -1
            proc.wait(timeout=45)
            assert proc.returncode == 0, f"scope exec exited {proc.returncode}"
            payload = json.loads(results_file.read_text(encoding="utf-8"))
            assert payload["is_tty"] is True, payload
            assert len(payload["rows"]) == len(write_cmds)
            for row in payload["rows"]:
                assert row["rc"] == 2, f"expected rc=2 for {row['argv']}, got {row}"
                assert _first_stderr_line(row["stderr"]).startswith("af: forbidden_in_leaf:"), row
                assert row["stdout"] == "", row
            assert _snapshot_files(guarded) == before_files
            assert _af_run_digest(ctx, run_id, af_bin) == before_af
        finally:
            if slave_fd >= 0:
                os.close(slave_fd)
            os.close(master_fd)
            if proc is not None and proc.poll() is None:
                proc.kill()
                proc.wait(timeout=5)
            _cleanup_run_scope_pids(sroot, run_id)

    # Positive control (Opus M2): with `AF_TEST_DISABLE=pin_verb_guard`, valid staging calls
    # from inside the worker leaf pass (`rc == 0`) and actually mutate staging digests.
    ctx_off = _setup_pin_fixture_repo(tmp_path, binary=af_bin, name="pin-allow-off")
    with harness.scope_root_ctx(
        home=ctx_off.home, state_root=ctx_off.state_root, binary=af_bin, repo=ctx_off
    ) as sroot_off:
        st_off = harness.start_run(ctx_off, composition="core-stage1", profile="fixture", binary=af_bin)
        assert st_off.result.returncode == 0, st_off.result.stdout + st_off.result.stderr
        run_off = st_off.run_id
        assert run_off is not None

        staging_paths = [
            ctx_off.common / "agent-flow" / "skills-staging.json",
            ctx_off.common / "agent-flow" / "stacks-staging.json",
        ]
        before_off = _snapshot_files(staging_paths)
        off_results = tmp_path / "pin_off_results.json"
        off_cmds = [
            ["skill", "attach", "house-rules", "--node", "work"],
            ["stack", "confirm", "--from-detect", "--select", "python:."],
            ["stack", "set", "default", "--profile", "fixture", "--root", ".", "--gates-always"],
        ]
        off_script = (
            "import json, os, pathlib, subprocess\n"
            f"cmds = {off_cmds!r}\n"
            f"af_bin = {str(af_bin)!r}\n"
            f"cwd = {str(ctx_off.path)!r}\n"
            "env = os.environ.copy()\n"
            "env['AF_HUMAN_SURFACE'] = '1'\n"
            "env['CLAUDECODE'] = '1'\n"
            "rows = []\n"
            "for argv in cmds:\n"
            "    r = subprocess.run([af_bin, *argv], cwd=cwd, env=env, capture_output=True, text=True, timeout=15)\n"
            "    rows.append({'argv': argv, 'rc': r.returncode, 'stdout': r.stdout, 'stderr': r.stderr})\n"
            f"pathlib.Path({str(off_results)!r}).write_text(json.dumps(rows), encoding='utf-8')\n"
        )
        try:
            res_off = harness.run_af_env(
                [
                    "scope",
                    "exec",
                    "--run",
                    run_off,
                    "--role",
                    "worker",
                    "--attempt",
                    "1",
                    "--stdio",
                    "pipe",
                    "--",
                    sys.executable,
                    "-c",
                    off_script,
                ],
                cwd=ctx_off.path,
                home=ctx_off.home,
                state_root=ctx_off.state_root,
                binary=af_bin,
                env=_with_inherited_disable({"AF_TEST_DISABLE": "pin_verb_guard"}),
            )
            assert res_off.returncode == 0, res_off.stdout + res_off.stderr
            off_rows = json.loads(off_results.read_text(encoding="utf-8"))
            assert len(off_rows) == 3
            for row in off_rows:
                assert row["rc"] == 0, f"expected mutant staging pass with pin_verb_guard off: {row}"
                assert row["stderr"] == "", row
                assert json.loads(row["stdout"]).get("staged"), row
            after_off = _snapshot_files(staging_paths)
            assert after_off != before_off
            assert all(after_off[sp] is not None for sp in staging_paths), after_off
        finally:
            _cleanup_run_scope_pids(sroot_off, run_off)


# 21. test_inscope_read_verbs_allowed
def test_inscope_read_verbs_allowed(tmp_path: Path) -> None:
    af_bin = harness.default_af_bin()
    ctx = _setup_pin_fixture_repo(tmp_path, binary=af_bin, name="pin-read")
    with harness.scope_root_ctx(
        home=ctx.home, state_root=ctx.state_root, binary=af_bin, repo=ctx
    ) as sroot:
        started = harness.start_run(ctx, composition="core-stage1", profile="fixture", binary=af_bin)
        assert started.result.returncode == 0, started.result.stdout + started.result.stderr
        run_id = started.run_id
        assert run_id is not None

        read_cmds: list[list[str]] = [
            ["skill", "list", "--json"],
            ["skill", "show", "house-rules"],
            ["skill", "check"],
            ["skill", "search", "house", "--json"],
            ["skill", "source", "list", "--json"],
            ["skill", "completion", "bash"],
            ["stack", "list", "--json"],
            ["stack", "check"],
            ["stack", "detect", "--json"],
            # B1 check: operand `"help"` on read verb stays a read command (not hijacked to help text).
            ["skill", "search", "help", "--json"],
        ]
        help_cmds: list[list[str]] = [
            ["help"],
            ["--help"],
            ["-h"],
            ["help", "skill"],
            ["help", "stack"],
            ["skill", "--help"],
            ["skill", "help"],
            ["skill", "apply", "--help"],
            ["skill", "attach", "-h"],
            ["skill", "source", "add", "--help"],
            ["stack", "--help"],
            ["stack", "help"],
            ["stack", "set", "--help"],
            ["stack", "confirm", "--help"],
            ["stack", "detect", "--help"],
        ]

        results_file = tmp_path / "pin_read_results.json"
        worker_script = (
            "import json, os, pathlib, subprocess\n"
            f"cmds = {read_cmds!r}\n"
            f"help_cmds = {help_cmds!r}\n"
            f"af_bin = {str(af_bin)!r}\n"
            f"cwd = {str(ctx.path)!r}\n"
            "env = os.environ.copy()\n"
            "read_rows = []\n"
            "for argv in cmds:\n"
            "    r = subprocess.run([af_bin, *argv], cwd=cwd, env=env, capture_output=True, text=True, timeout=15)\n"
            "    read_rows.append({'argv': argv, 'rc': r.returncode, 'stdout': r.stdout, 'stderr': r.stderr})\n"
            "help_rows = []\n"
            "for argv in help_cmds:\n"
            "    r = subprocess.run([af_bin, *argv], cwd=cwd, env=env, capture_output=True, text=True, timeout=15)\n"
            "    help_rows.append({'argv': argv, 'rc': r.returncode, 'stdout': r.stdout, 'stderr': r.stderr})\n"
            f"pathlib.Path({str(results_file)!r}).write_text(json.dumps({{'read_rows': read_rows, 'help_rows': help_rows}}), encoding='utf-8')\n"
        )
        try:
            res = harness.run_af_env(
                [
                    "scope",
                    "exec",
                    "--run",
                    run_id,
                    "--role",
                    "worker",
                    "--attempt",
                    "1",
                    "--stdio",
                    "pipe",
                    "--",
                    sys.executable,
                    "-c",
                    worker_script,
                ],
                cwd=ctx.path,
                home=ctx.home,
                state_root=ctx.state_root,
                binary=af_bin,
                env=_with_inherited_disable(),
            )
            assert res.returncode == 0, res.stdout + res.stderr
            payload = json.loads(results_file.read_text(encoding="utf-8"))
            rows = payload["read_rows"]
            assert len(rows) == 10
            for row in rows:
                assert row["rc"] == 0, f"read verb failed in worker leaf: {row}"
                assert "forbidden_in_leaf" not in row["stderr"]
                assert "forbidden_role" not in row["stderr"]
            search_help_doc = json.loads(rows[-1]["stdout"])
            assert search_help_doc.get("search") == "help" and "results" in search_help_doc, search_help_doc
            for hrow in payload["help_rows"]:
                assert hrow["rc"] == 0, f"help cmd failed in worker leaf: {hrow}"
                assert hrow["stdout"].startswith("usage:"), hrow
                assert hrow["stderr"] == "", hrow
        finally:
            _cleanup_run_scope_pids(sroot, run_id)

    # B1 pre-R2 kit relay safety: a repo installed with baseline AF_OLD_BIN (lacking `afdesk/1`
    # and `is_help_args`) must still render help in origin (`rc == 0`) without relaying or `kit_too_old`.
    ctx_old = harness.new_repo(
        tmp_path / "old-kit-repo",
        binary=harness.old_af_bin(),
        home=tmp_path / "old-kit-home",
        state_root=tmp_path / "old-kit-state",
    )
    for h_argv in (["skill", "apply", "--help"], ["stack", "set", "--help"]):
        h_res = harness.run_af_env(
            h_argv,
            cwd=ctx_old.path,
            home=ctx_old.home,
            state_root=ctx_old.state_root,
            binary=af_bin,
        )
        assert h_res.returncode == 0, f"old-kit help must run in origin: {h_argv} -> {h_res.stdout}{h_res.stderr}"
        assert h_res.stdout.startswith("usage:"), h_res.stdout
        assert h_res.stderr == "", h_res.stderr


# 22. test_scope_error_refuses_pin_verbs
def test_scope_error_refuses_pin_verbs(tmp_path: Path) -> None:
    af_bin = harness.seam_af_bin()
    ctx_a = _setup_pin_fixture_repo(tmp_path, binary=af_bin, name="scope-err-a")
    ctx_b = _setup_pin_fixture_repo(tmp_path, binary=af_bin, name="scope-err-b")
    empty_state = tmp_path / "empty-template-state"
    empty_state.mkdir(parents=True, exist_ok=True)
    # Under `harness.py` P6 AST rules, tests in `tests/afdesk/` cannot directly write or delete `"scope.json"`.
    # A non-directory `AGENT_FLOW_STATE_ROOT` triggers `Root::from_template` error (`ENOTDIR` -> `ScopeClass::Error`);
    # malformed JSON in `<run>/scope.json` and `<state>/scope.json` is verified directly in `principal::tests`.
    corrupt_state = tmp_path / "corrupt-template-state"
    corrupt_state.write_text("not-a-directory", encoding="utf-8")

    with harness.scope_root_ctx(
        home=ctx_a.home, state_root=ctx_a.state_root, binary=af_bin, repo=ctx_a
    ) as sroot_a:
        started_a = harness.start_run(ctx_a, composition="core-stage1", profile="fixture", binary=af_bin)
        assert started_a.result.returncode == 0, started_a.result.stdout + started_a.result.stderr
        run_a = started_a.run_id
        assert run_a is not None

        guarded_a = _guarded_repo_files(ctx_a, run_a)
        guarded_b = _guarded_repo_files(ctx_b)
        before_a = _snapshot_files(guarded_a)
        before_b = _snapshot_files(guarded_b)
        before_af_a = _af_run_digest(ctx_a, run_a, af_bin)

        results_file = tmp_path / "scope_err_results.json"
        inherited_disable = os.environ.get("AF_TEST_DISABLE", "").strip()
        disable_with_pin_absent = (
            f"{inherited_disable},run_scope_pin" if inherited_disable else "run_scope_pin"
        )
        worker_script = (
            "import json, os, pathlib, subprocess\n"
            f"af_bin = {str(af_bin)!r}\n"
            f"cwd_a = {str(ctx_a.path)!r}\n"
            f"cwd_b = {str(ctx_b.path)!r}\n"
            f"state_b = {str(ctx_b.state_root)!r}\n"
            f"home_b = {str(ctx_b.home)!r}\n"
            f"home_a = {str(ctx_a.home)!r}\n"
            f"empty_state = {str(empty_state)!r}\n"
            f"corrupt_state = {str(corrupt_state)!r}\n"
            f"disable_pin_absent = {disable_with_pin_absent!r}\n"
            "cg = pathlib.Path('/proc/self/cgroup').read_text(encoding='utf-8').strip()\n"
            "cmds = [['skill', 'attach', 'house-rules', '--node', 'work'], ['stack', 'set', 'default', '--profile', 'fixture', '--root', '.', '--gates-always']]\n"
            "scenarios = [\n"
            "    ('cross_repo_missing_pin_and_template', cwd_b, state_b, home_b, None),\n"
            "    ('corrupt_template_state_in_other_repo', cwd_b, corrupt_state, home_b, None),\n"
            "    ('same_repo_pin_disabled_and_empty_template', cwd_a, empty_state, home_a, disable_pin_absent),\n"
            "    ('same_repo_pin_disabled_and_corrupt_template', cwd_a, corrupt_state, home_a, disable_pin_absent),\n"
            "]\n"
            "rows = []\n"
            "for label, cwd, sr, hm, dis in scenarios:\n"
            "    env = os.environ.copy()\n"
            "    env['AGENT_FLOW_STATE_ROOT'] = sr\n"
            "    env['HOME'] = hm\n"
            "    env['AF_HUMAN_SURFACE'] = '1'\n"
            "    env['CLAUDECODE'] = '1'\n"
            "    if dis is not None:\n"
            "        env['AF_TEST_DISABLE'] = dis\n"
            "    for argv in cmds:\n"
            "        r = subprocess.run([af_bin, *argv], cwd=cwd, env=env, capture_output=True, text=True, timeout=15)\n"
            "        rows.append({'scenario': label, 'argv': argv, 'rc': r.returncode, 'stdout': r.stdout, 'stderr': r.stderr})\n"
            f"pathlib.Path({str(results_file)!r}).write_text(json.dumps({{'cg': cg, 'rows': rows}}), encoding='utf-8')\n"
        )
        try:
            res = harness.run_af_env(
                [
                    "scope",
                    "exec",
                    "--run",
                    run_a,
                    "--role",
                    "worker",
                    "--attempt",
                    "1",
                    "--stdio",
                    "pipe",
                    "--",
                    sys.executable,
                    "-c",
                    worker_script,
                ],
                cwd=ctx_a.path,
                home=ctx_a.home,
                state_root=ctx_a.state_root,
                binary=af_bin,
                env=_with_inherited_disable(),
            )
            assert res.returncode == 0, res.stdout + res.stderr
            payload = json.loads(results_file.read_text(encoding="utf-8"))
            assert f"/run-{run_a}/worker-1" in payload["cg"], payload
            assert len(payload["rows"]) == 8
            for row in payload["rows"]:
                assert row["rc"] == 2, f"ScopeClass::Error must fail-closed with rc=2: {row}"
                assert row["stdout"] == "", row
                first_line = _first_stderr_line(row["stderr"])
                assert first_line.startswith("af: forbidden_in_leaf:"), row
                assert "scope classification failed" in first_line.lower(), row
            assert _snapshot_files(guarded_a) == before_a
            assert _snapshot_files(guarded_b) == before_b
            assert _af_run_digest(ctx_a, run_a, af_bin) == before_af_a
        finally:
            _cleanup_run_scope_pids(sroot_a, run_a)


def _drive_run_done_and_stage(
    ctx: harness.RepoContext,
    af_bin: Path,
    run_id: str,
) -> None:
    driver_path = Path(__file__).resolve().parent / "session_driver.py"
    drv = subprocess.run(
        [sys.executable, str(driver_path), "--repo", str(ctx.path), "--run", run_id, "--mode", "done"],
        cwd=str(ctx.path),
        env=harness._build_env(None, home=ctx.home, state_root=ctx.state_root),
        capture_output=True,
        text=True,
        timeout=120,
        check=False,
    )
    assert drv.returncode == 0, drv.stdout + drv.stderr
    vd = harness.run_af_env(
        ["verify-done", "--run", run_id],
        cwd=ctx.path,
        home=ctx.home,
        state_root=ctx.state_root,
        binary=af_bin,
    )
    assert vd.returncode == 0, vd.stdout + vd.stderr
    st_sk = harness.run_af_env(
        ["skill", "attach", "house-rules", "--node", "work"],
        cwd=ctx.path,
        home=ctx.home,
        state_root=ctx.state_root,
        binary=af_bin,
    )
    assert st_sk.returncode == 0, st_sk.stdout + st_sk.stderr
    st_st = harness.run_af_env(
        ["stack", "set", "default", "--profile", "fixture", "--root", ".", "--gates-always"],
        cwd=ctx.path,
        home=ctx.home,
        state_root=ctx.state_root,
        binary=af_bin,
    )
    assert st_st.returncode == 0, st_st.stdout + st_st.stderr


# 23. test_apply_requires_human
def test_apply_requires_human(tmp_path: Path) -> None:
    af_bin = harness.seam_af_bin()

    # Fixture 1: `pin_verb_guard` disabled ONLY -> worker in finished run leaf reaches `apply` layer
    # and is refused by `principal != Principal::Human`; then outside-scope `Human` succeeds (rc=0).
    ctx = _setup_pin_fixture_repo(tmp_path, binary=af_bin, name="apply-human", with_reviewers=True)
    with harness.scope_root_ctx(
        home=ctx.home, state_root=ctx.state_root, binary=af_bin, repo=ctx
    ) as sroot:
        started = harness.start_run(
            ctx,
            composition="core-stage1",
            profile="fixture",
            spec_text=harness.DEFAULT_SPEC,
            binary=af_bin,
        )
        assert started.result.returncode == 0, started.result.stdout + started.result.stderr
        run_id = started.run_id
        assert run_id is not None

        ready_file = tmp_path / "apply_worker.ready"
        go_file = tmp_path / "apply_worker.go"
        out_file = tmp_path / "apply_worker.json"
        worker_script = (
            "import json, os, pathlib, subprocess, time\n"
            f"pathlib.Path({str(ready_file)!r}).write_text('READY', encoding='utf-8')\n"
            f"go = pathlib.Path({str(go_file)!r})\n"
            "deadline = time.monotonic() + 120.0\n"
            "while not go.exists() and time.monotonic() < deadline:\n"
            "    time.sleep(0.05)\n"
            "assert go.exists(), 'timed out waiting for go signal'\n"
            "env = os.environ.copy()\n"
            "env['AF_HUMAN_SURFACE'] = '1'\n"
            "env['CLAUDECODE'] = '1'\n"
            f"af_bin = {str(af_bin)!r}\n"
            f"cwd = {str(ctx.path)!r}\n"
            "rows = []\n"
            "for argv in (['skill', 'apply'], ['stack', 'apply']):\n"
            "    r = subprocess.run([af_bin, *argv], cwd=cwd, env=env, capture_output=True, text=True, timeout=30)\n"
            "    rows.append({'argv': argv, 'rc': r.returncode, 'stdout': r.stdout, 'stderr': r.stderr})\n"
            f"pathlib.Path({str(out_file)!r}).write_text(json.dumps(rows), encoding='utf-8')\n"
        )
        sup = None
        try:
            sup = harness.popen_af_env(
                [
                    "scope",
                    "exec",
                    "--run",
                    run_id,
                    "--role",
                    "worker",
                    "--attempt",
                    "1",
                    "--stdio",
                    "pipe",
                    "--",
                    sys.executable,
                    "-c",
                    worker_script,
                ],
                cwd=ctx.path,
                home=ctx.home,
                state_root=ctx.state_root,
                binary=af_bin,
                env=_with_inherited_disable({"AF_TEST_DISABLE": "pin_verb_guard"}),
            )
            _wait_file(ready_file, timeout_s=10.0)
            _drive_run_done_and_stage(ctx, af_bin, run_id)

            guarded = _guarded_repo_files(ctx, run_id)
            before_files = _snapshot_files(guarded)
            before_af = _af_run_digest(ctx, run_id, af_bin)

            go_file.write_text("GO", encoding="utf-8")
            out_s, err_s = sup.communicate(timeout=30.0)
            assert sup.returncode == 0, out_s + err_s
            rows = json.loads(out_file.read_text(encoding="utf-8"))
            assert len(rows) == 2
            for row in rows:
                assert row["rc"] == 2, f"apply layer must reject non-human worker principal: {row}"
                assert row["stdout"] == "", row
                first_line = _first_stderr_line(row["stderr"])
                assert first_line.startswith("af: forbidden_in_leaf:"), row
                assert "refused for non-human principal (worker)" in row["stderr"], row
            assert _snapshot_files(guarded) == before_files
            assert _af_run_digest(ctx, run_id, af_bin) == before_af
        finally:
            if sup is not None and sup.poll() is None:
                sup.kill()
                sup.wait(timeout=5)
            _cleanup_run_scope_pids(sroot, run_id)

    # Positive control: outside-scope Human apply succeeds (rc=0) and consumes staging.
    for argv in (["skill", "apply"], ["stack", "apply"]):
        hum = harness.run_af_env(
            argv,
            cwd=ctx.path,
            home=ctx.home,
            state_root=ctx.state_root,
            binary=af_bin,
            env={"CLAUDECODE": "1", "AF_HUMAN_SURFACE": "1"},
        )
        assert hum.returncode == 0, f"outside human {argv} failed: {hum.stdout}{hum.stderr}"
    assert "gates_always: true" in (ctx.path / ".agent-flow" / "team.yaml").read_text(encoding="utf-8")
    assert not (ctx.common / "agent-flow" / "skills-staging.json").exists()
    assert not (ctx.common / "agent-flow" / "stacks-staging.json").exists()

    # Fixture 2: disabling BOTH `pin_verb_guard,apply_human_only` lets the worker apply and consume staging.
    ctx2 = _setup_pin_fixture_repo(tmp_path, binary=af_bin, name="apply-both-off", with_reviewers=True)
    with harness.scope_root_ctx(
        home=ctx2.home, state_root=ctx2.state_root, binary=af_bin, repo=ctx2
    ) as sroot2:
        started2 = harness.start_run(
            ctx2,
            composition="core-stage1",
            profile="fixture",
            spec_text=harness.DEFAULT_SPEC,
            binary=af_bin,
        )
        assert started2.result.returncode == 0, started2.result.stdout + started2.result.stderr
        run2 = started2.run_id
        assert run2 is not None

        ready2 = tmp_path / "apply2_worker.ready"
        go2 = tmp_path / "apply2_worker.go"
        out2 = tmp_path / "apply2_worker.json"
        worker2_script = (
            "import json, os, pathlib, subprocess, time\n"
            f"pathlib.Path({str(ready2)!r}).write_text('READY', encoding='utf-8')\n"
            f"go = pathlib.Path({str(go2)!r})\n"
            "deadline = time.monotonic() + 120.0\n"
            "while not go.exists() and time.monotonic() < deadline:\n"
            "    time.sleep(0.05)\n"
            "assert go.exists(), 'timed out waiting for go signal'\n"
            "env = os.environ.copy()\n"
            "env['AF_HUMAN_SURFACE'] = '1'\n"
            "env['CLAUDECODE'] = '1'\n"
            f"af_bin = {str(af_bin)!r}\n"
            f"cwd = {str(ctx2.path)!r}\n"
            "rows = []\n"
            "for argv in (['skill', 'apply'], ['stack', 'apply']):\n"
            "    r = subprocess.run([af_bin, *argv], cwd=cwd, env=env, capture_output=True, text=True, timeout=30)\n"
            "    rows.append({'argv': argv, 'rc': r.returncode, 'stdout': r.stdout, 'stderr': r.stderr})\n"
            f"pathlib.Path({str(out2)!r}).write_text(json.dumps(rows), encoding='utf-8')\n"
        )
        sup2 = None
        try:
            sup2 = harness.popen_af_env(
                [
                    "scope",
                    "exec",
                    "--run",
                    run2,
                    "--role",
                    "worker",
                    "--attempt",
                    "1",
                    "--stdio",
                    "pipe",
                    "--",
                    sys.executable,
                    "-c",
                    worker2_script,
                ],
                cwd=ctx2.path,
                home=ctx2.home,
                state_root=ctx2.state_root,
                binary=af_bin,
                env=_with_inherited_disable({"AF_TEST_DISABLE": "pin_verb_guard,apply_human_only"}),
            )
            _wait_file(ready2, timeout_s=10.0)
            _drive_run_done_and_stage(ctx2, af_bin, run2)

            go2.write_text("GO", encoding="utf-8")
            out2_s, err2_s = sup2.communicate(timeout=30.0)
            assert sup2.returncode == 0, out2_s + err2_s
            rows2 = json.loads(out2.read_text(encoding="utf-8"))
            assert len(rows2) == 2
            for row in rows2:
                assert row["rc"] == 0, f"apply must pass when both seams disabled: {row}"
            assert "gates_always: true" in (ctx2.path / ".agent-flow" / "team.yaml").read_text(encoding="utf-8")
            assert not (ctx2.common / "agent-flow" / "skills-staging.json").exists()
            assert not (ctx2.common / "agent-flow" / "stacks-staging.json").exists()
        finally:
            if sup2 is not None and sup2.poll() is None:
                sup2.kill()
                sup2.wait(timeout=5)
            _cleanup_run_scope_pids(sroot2, run2)
