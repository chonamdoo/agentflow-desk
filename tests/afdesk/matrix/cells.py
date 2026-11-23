"""Shared P6-pure fault-injection cell implementations for M0 matrix Run & Origin columns (SPEC/M0.md §6.4)."""

from __future__ import annotations

from collections.abc import Callable
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import signal
import subprocess
import time
import uuid

from afdesk import harness
from afdesk.matrix import scenario as sc


def _proc_locks_entries_for(path: Path, *, waiting: bool = False) -> list[tuple[int, str]]:
    st = os.stat(path)
    target = f"{os.major(st.st_dev):02x}:{os.minor(st.st_dev):02x}:{st.st_ino}"
    out: list[tuple[int, str]] = []
    for line in Path("/proc/locks").read_text(encoding="utf-8", errors="replace").splitlines():
        parts = line.split()[1:]
        if (parts[:1] == ["->"]) != waiting:
            continue
        if waiting:
            parts = parts[1:]
        if len(parts) >= 5 and parts[0] == "FLOCK" and parts[3].isdigit() and parts[4] == target:
            out.append((int(parts[3]), parts[4]))
    return out


def _ppid(pid: int) -> int | None:
    try:
        stat_txt = Path(f"/proc/{pid}/stat").read_text(encoding="utf-8")
        return int(stat_txt.rsplit(")", 1)[1].split()[1])
    except (OSError, ValueError, IndexError):
        return None


def _descends_from(pid: int, ancestor: int) -> bool:
    seen = 0
    cur: int | None = pid
    while cur is not None and cur > 1 and seen < 64:
        if cur == ancestor:
            return True
        cur = _ppid(cur)
        seen += 1
    return False


def _proc_start_time(pid: int) -> int | None:
    try:
        stat_txt = Path(f"/proc/{pid}/stat").read_text(encoding="utf-8")
        return int(stat_txt.rsplit(")", 1)[1].split()[19])
    except (OSError, ValueError, IndexError):
        return None


def _safe_kill_pid(pid: int, start_time: int | None) -> None:
    if start_time is None or _proc_start_time(pid) != start_time:
        return
    try:
        os.kill(pid, signal.SIGKILL)
    except OSError:
        pass


def _start_worker_and_wait(
    cell: sc.MatrixCell,
    run_id: str,
    worker_args: list[str],
    *,
    tag: str,
    attempt: int = 1,
    env: dict[str, str] | None = None,
    cwd: Path | None = None,
    binary: Path | None = None,
) -> tuple[subprocess.Popen[str], dict]:
    rep = cell.root_dir / f"worker-report-{tag}-{uuid.uuid4().hex[:6]}.json"
    proc = cell.spawn_worker(
        run_id,
        worker_args,
        attempt=attempt,
        report_path=rep,
        env=env,
        cwd=cwd,
        binary=binary,
    )
    report = sc.wait_report(rep, timeout_s=30.0)
    return proc, report


def _wait_worker_leaf_live(cell: sc.MatrixCell, run_id: str, timeout_s: float = 15.0) -> None:
    def _pred() -> tuple[bool, str]:
        b = cell.board(run_id=run_id)
        leaves = b["runs"][0]["scope"]["leaves"]
        if any(l["members"] > 0 for l in leaves):
            return True, "ok"
        return False, f"no populated leaf yet: {leaves}"

    harness.wait_until(_pred, timeout_s=timeout_s, interval_s=0.05)


def run_x01(base_dir: Path, *, column: str, grade: str = "A") -> None:
    """X1: abort.start:kill & abort.guard:kill -> no change -> second abort -> P1–P3."""
    for fault in ("abort.start:kill", "abort.guard:kill"):
        tag = fault.split(":")[0].replace(".", "_")
        with sc.open_cell(base_dir / tag, grade=grade) as cell:
            origin = f"card:x1-{column}-{tag}"
            run = cell.start_run(origin=origin)
            assert run.run_id is not None
            wproc, rep = _start_worker_and_wait(cell, run.run_id, ["--setsid-children", "2"], tag=tag)
            try:
                _wait_worker_leaf_live(cell, run.run_id)
                ab1 = cell.abort(
                    column=column,
                    run_id=run.run_id,
                    origin=origin,
                    env={"AF_TEST_FAULT": fault},
                )
                assert ab1.returncode != 0, f"expected kill at {fault}"
                b = cell.board(run_id=run.run_id)
                row = b["runs"][0]
                assert row["desired"] == "live", row
                assert row["intent_pending"] is False, row
                assert row["card_state"] == "WORKING", row
                assert harness._proc_state(rep["pid"]) not in (None, "Z"), rep

                ab2 = cell.abort(column=column, run_id=run.run_id, origin=origin)
                assert ab2.returncode == 0, ab2.stdout + ab2.stderr
                sc.wait_p1_to_p3(cell, run.run_id, rep["all_pids"], run.ws_path)
            finally:
                sc.cleanup_proc(wproc)


def run_x02(base_dir: Path, *, column: str, grade: str = "A") -> None:
    """X2: abort.intent_written:kill -> P1–P3 (converges via supervisor/guard)."""
    with sc.open_cell(base_dir, grade=grade) as cell:
        origin = f"card:x2-{column}"
        run = cell.start_run(origin=origin)
        assert run.run_id is not None
        wproc, rep = _start_worker_and_wait(cell, run.run_id, ["--setsid-children", "2"], tag="x2")
        try:
            _wait_worker_leaf_live(cell, run.run_id)
            ab = cell.abort(
                column=column,
                run_id=run.run_id,
                origin=origin,
                env={"AF_TEST_FAULT": "abort.intent_written:kill"},
            )
            assert ab.returncode != 0
            sc.wait_p1_to_p3(cell, run.run_id, rep["all_pids"], run.ws_path)
        finally:
            sc.cleanup_proc(wproc)


def run_x03(base_dir: Path, *, column: str, grade: str = "A") -> None:
    """X3: abort.frozen:kill / abort.killed:kill / abort.locked:kill -> each P1–P3."""
    for fault in ("abort.frozen:kill", "abort.killed:kill", "abort.locked:kill"):
        tag = fault.split(":")[0].replace(".", "_")
        with sc.open_cell(base_dir / tag, grade=grade) as cell:
            origin = f"card:x3-{column}-{tag}"
            run = cell.start_run(origin=origin)
            assert run.run_id is not None
            wproc, rep = _start_worker_and_wait(cell, run.run_id, ["--setsid-children", "2"], tag=tag)
            try:
                _wait_worker_leaf_live(cell, run.run_id)
                ab = cell.abort(
                    column=column,
                    run_id=run.run_id,
                    origin=origin,
                    env={"AF_TEST_FAULT": fault},
                )
                assert ab.returncode != 0
                sc.wait_p1_to_p3(cell, run.run_id, rep["all_pids"], run.ws_path)
            finally:
                sc.cleanup_proc(wproc)


def run_x04(
    base_dir: Path,
    *,
    column: str,
    extra_disable: str | None = None,
    grade: str = "A",
) -> tuple[Path, Path]:
    """X4: abort.recorded:kill + AF_TEST_DISABLE=pre_record_kill + --fork-loop -> P1–P3, P7."""
    with sc.open_cell(base_dir, grade=grade) as cell:
        origin = f"card:x4-{column}"
        run = cell.start_run(origin=origin)
        assert run.run_id is not None
        fork_log = cell.root_dir / "fork.log"
        fault_log = cell.root_dir / "fault.log"
        wproc, rep = _start_worker_and_wait(
            cell,
            run.run_id,
            ["--fork-loop", "--fork-log", str(fork_log)],
            tag="x4",
        )
        try:
            harness.wait_until(
                lambda: (
                    fork_log.is_file() and bool(fork_log.read_text(encoding="utf-8").strip()),
                    "waiting for first fork entry",
                ),
                timeout_s=15.0,
            )
            disable = "pre_record_kill" if not extra_disable else f"pre_record_kill,{extra_disable}"
            ab = cell.abort(
                column=column,
                run_id=run.run_id,
                origin=origin,
                env={
                    "AF_TEST_FAULT": "abort.recorded:kill",
                    "AF_TEST_FAULT_LOG": str(fault_log),
                    "AF_TEST_DISABLE": disable,
                },
            )
            assert ab.returncode != 0
            sc.wait_p1_to_p3(cell, run.run_id, rep["all_pids"], run.ws_path)
            if extra_disable is None:
                flines = [ln.split()[0] for ln in fault_log.read_text(encoding="utf-8").splitlines() if ln.strip()]
                assert "freeze.confirmed" in flines and "abort.recorded" in flines, flines
                assert flines.index("freeze.confirmed") < flines.index("abort.recorded"), flines
                sc.assert_p7(fork_log, fault_log)
            return fork_log, fault_log
        finally:
            sc.cleanup_proc(wproc)


def run_x05_x06_x07(
    base_dir: Path,
    *,
    column: str,
    fault: str,
    hold_index_lock: bool = False,
    grade: str = "A",
) -> None:
    """X5 (reconcile.killed:kill), X6 (reconcile.claim:kill), X7 (reconcile.residue:kill + index.lock)."""
    tag = fault.split(":")[0].replace(".", "_")
    pin_files = (
        {".agent-flow/team.yaml": "schema: 1\npolicy_envelope: {stale_lock_min_age_s: 5}\n"}
        if grade == "C" and hold_index_lock
        else None
    )
    with sc.open_cell(base_dir / tag, grade=grade, extra_files=pin_files) as cell:
        origin = f"card:{tag}-{column}"
        run = cell.start_run(origin=origin)
        assert run.run_id is not None
        if pin_files:
            policy = next(
                row["payload"]
                for row in harness.ledger_records(cell.repo.common, run.run_id)
                if row["type"] == "policy.pinned"
            )
            assert policy["stale_lock_min_age_s"] == 5, policy
        wargs = ["--hold-index-lock"] if hold_index_lock else ["--setsid-children", "2"]
        claim_fault = fault == "reconcile.claim:kill"
        fault_log = cell.root_dir / "claim-fault.log"
        wproc, rep = _start_worker_and_wait(
            cell, run.run_id, wargs, tag=tag, cwd=run.ws_path,
            env={"AF_TEST_DISABLE": "sup_watch"} if claim_fault else None,
        )
        try:
            idx_path = Path(rep["index_lock"]) if rep.get("index_lock") else None
            if hold_index_lock:
                assert idx_path is not None and idx_path.exists(), f"index.lock not created: {rep}"
            _wait_worker_leaf_live(cell, run.run_id)
            if claim_fault:
                cell.grade_c_pgids(run.run_id)
                selector = ["--run", run.run_id] if column == "run" else ["--origin", origin]
                abort = cell.popen_af(
                    ["abort", *selector],
                    env={
                        "AF_TEST_FAULT": fault,
                        "AF_TEST_FAULT_LOG": str(fault_log),
                        "AF_TEST_DISABLE": "guard_parallel_reconcile",
                    },
                )
                stdout, stderr = abort.communicate(timeout=20)
                assert abort.returncode == -signal.SIGKILL, stdout + stderr
                hit = harness.wait_fault(fault_log, "reconcile.claim", timeout=0)
                assert hit.pid == abort.pid, (hit, abort.pid)
            else:
                ab = cell.abort(
                    column=column,
                    run_id=run.run_id,
                    origin=origin,
                    env={"AF_TEST_FAULT": fault},
                )
                assert ab.returncode != 0
            sc.wait_p1_to_p3(cell, run.run_id, rep["all_pids"], run.ws_path, index_lock_path=idx_path)
        finally:
            sc.cleanup_proc(wproc)


def run_x08a(
    base_dir: Path,
    *,
    column: str,
    disable: str | None = None,
    grade: str = "A",
    extra_worker_args: tuple[str, ...] = (),
) -> tuple[bool, str]:
    """X8 (a): SIGKILL supervisor BEFORE abort -> af abort -> P1–P3."""
    with sc.open_cell(base_dir, grade=grade) as cell:
        origin = f"card:x8a-{column}"
        run = cell.start_run(origin=origin)
        assert run.run_id is not None
        wproc, rep = _start_worker_and_wait(
            cell,
            run.run_id,
            ["--ignore-term", "--setsid-children", "3", *extra_worker_args],
            tag="x8a",
        )
        pidfds = []
        try:
            runtime_name = rep.get("runtime_dir")
            assert runtime_name is not None
            runtime = Path(runtime_name)
            assert runtime.is_dir(), runtime
            owned_dir = runtime.resolve(strict=True)
            (runtime / "x08a-marker").touch()
            _wait_worker_leaf_live(cell, run.run_id)
            if cell.grade == "C":
                assert not sc.check_p1a(cell, run.run_id, rep["all_pids"])[0]
                for pid in rep["all_pids"]:
                    pidfds.append(os.pidfd_open(pid))
            else:
                leaf = cell.scope_root / f"run-{run.run_id}" / "worker-1"
                for pid in rep["all_pids"]:
                    assert pid in {int(p) for p in (leaf / "cgroup.procs").read_text().split()}
                    fd = os.pidfd_open(pid)
                    if pid not in {int(p) for p in (leaf / "cgroup.procs").read_text().split()}:
                        os.close(fd)
                        raise AssertionError(f"worker {pid} left {leaf} during pidfd verification")
                    pidfds.append(fd)
            wproc.kill()
            wproc.wait(timeout=10)
            env = {"AF_TEST_DISABLE": disable} if disable else None
            ab = cell.abort(column=column, run_id=run.run_id, origin=origin, env=env)
            if disable:
                if disable == "cgroup_kill" and cell.grade != "C":
                    return harness.p1a_members_dead(rep["child_pids"], cell.scope_root / f"run-{run.run_id}")
                return sc.check_p1a(cell, run.run_id, rep["child_pids"])
            assert ab.returncode == 0, ab.stdout + ab.stderr
            sc.wait_p1_to_p3(cell, run.run_id, rep["all_pids"], run.ws_path)
            assert not os.path.lexists(runtime), runtime
            assert not owned_dir.exists(), owned_dir
            return True, "ok"
        finally:
            sc.cleanup_proc(wproc)
            for fd in pidfds:
                try:
                    signal.pidfd_send_signal(fd, signal.SIGKILL)
                except ProcessLookupError:
                    pass
                finally:
                    os.close(fd)


def run_x08b(base_dir: Path, *, column: str, grade: str = "A") -> None:
    """X8 (b): SIGKILL supervisor during abort.frozen:hang, then SIGCONT -> P1–P3."""
    with sc.open_cell(base_dir, grade=grade) as cell:
        origin = f"card:x8b-{column}"
        run = cell.start_run(origin=origin)
        assert run.run_id is not None
        wproc, rep = _start_worker_and_wait(
            cell,
            run.run_id,
            ["--ignore-term", "--setsid-children", "3"],
            tag="x8b",
            env={"AF_TEST_DISABLE": "sup_watch"} if grade == "C" else None,
        )
        flog = cell.root_dir / "x8b-fault.log"
        ab_args = ["abort", "--run", run.run_id] if column == "run" else ["abort", "--origin", origin]
        abort_env = {"AF_TEST_FAULT": "abort.frozen:hang", "AF_TEST_FAULT_LOG": str(flog)}
        if grade == "C":
            abort_env["AF_TEST_DISABLE"] = "guard,timer"
        ab_proc = cell.popen_af(ab_args, env=abort_env)
        try:
            harness.wait_fault(flog, "abort.frozen", timeout=30.0)
            if grade == "C":
                sc.wait_proc_state(rep["pid"], ("T", "t"))
                assert wproc.poll() is None, "supervisor exited before the fault"
            os.kill(wproc.pid, signal.SIGKILL)
            wproc.wait(timeout=10)
            os.kill(ab_proc.pid, signal.SIGCONT)
            out, err = ab_proc.communicate(timeout=30)
            assert ab_proc.returncode == 0, out + err
            sc.wait_p1_to_p3(cell, run.run_id, rep["all_pids"], run.ws_path)
        finally:
            sc.cleanup_proc(ab_proc)
            sc.cleanup_proc(wproc)


def run_x11(base_dir: Path, *, column: str, grade: str = "A") -> None:
    """X11: --ignore-term --setsid-children 3 --nohup-child --chdir-child /tmp -> af abort -> P1–P3."""
    with sc.open_cell(base_dir, grade=grade) as cell:
        origin = f"card:x11-{column}"
        run = cell.start_run(origin=origin)
        assert run.run_id is not None
        wproc, rep = _start_worker_and_wait(
            cell,
            run.run_id,
            ["--ignore-term", "--setsid-children", "3", "--nohup-child", "--chdir-child", "/tmp"],
            tag="x11",
        )
        try:
            _wait_worker_leaf_live(cell, run.run_id)
            ab = cell.abort(column=column, run_id=run.run_id, origin=origin)
            assert ab.returncode == 0, ab.stdout + ab.stderr
            sc.wait_p1_to_p3(cell, run.run_id, rep["all_pids"], run.ws_path)
        finally:
            sc.cleanup_proc(wproc)


def run_x15a(base_dir: Path, *, column: str, grade: str = "A") -> None:
    """X15 (a): outside continue.locked:hang -> af abort evicts stuck holder (rc 0, P1–P3, P5)."""
    with sc.open_cell(base_dir, grade=grade) as cell:
        origin = f"card:x15a-{column}"
        run = cell.start_run(origin=origin)
        assert run.run_id is not None
        wproc, rep = _start_worker_and_wait(cell, run.run_id, ["--setsid-children", "2"], tag="x15a")
        flog = cell.root_dir / "x15a-fault.log"
        holder = cell.popen_af(
            ["continue", "--run", run.run_id],
            env={
                "AF_TEST_FAULT": "continue.locked:hang",
                "AF_TEST_FAULT_LOG": str(flog),
                "AF_TEST_LOCK_DEADLINE_S": "2",
            },
        )
        try:
            harness.wait_fault(flog, "continue.locked", timeout=30.0)
            ab_args = ["abort", "--run", run.run_id] if column == "run" else ["abort", "--origin", origin]
            len_before = len(harness.ledger_records(cell.repo.common, run.run_id))
            ab_proc = cell.popen_af(ab_args, env={"AF_TEST_LOCK_DEADLINE_S": "2"})
            probes = 0
            while ab_proc.poll() is None or probes == 0:
                st_file = cell.root_dir / f"x15a-probe-{probes}.status"
                probe = cell.run_af(
                    [
                        "scope",
                        "exec",
                        "--run",
                        run.run_id,
                        "--role",
                        "worker",
                        "--attempt",
                        "1",
                        "--stdio",
                        "pipe",
                        "--status-file",
                        str(st_file),
                        "--",
                        "/bin/true",
                    ],
                    env={"AF_TEST_LOCK_DEADLINE_S": "2"},
                )
                ok_p5, why_p5 = harness.p5_no_failure_record_on_refusal(
                    probe.returncode,
                    probe.stdout,
                    probe.stderr,
                    cell.repo.common,
                    run.run_id,
                    verb="scope exec",
                    expected_ledger_len=len_before,
                    expected_codes=("busy", "run_not_live"),
                    status_file=st_file,
                    allow_promotion=True,
                )
                assert ok_p5, (f"X15a P5 failed: {why_p5}", probe.returncode, probe.stdout, probe.stderr)
                probes += 1
                if ab_proc.poll() is not None:
                    break
                time.sleep(0.5)
            out, err = ab_proc.communicate(timeout=30)
            assert ab_proc.returncode == 0, out + err
            sc.wait_p1_to_p3(cell, run.run_id, rep["all_pids"], run.ws_path)
        finally:
            sc.cleanup_proc(holder)
            sc.cleanup_proc(wproc)


def run_x15b(
    base_dir: Path,
    *,
    column: str,
    disable: str = "lock_evidence",
    grade: str = "A",
) -> tuple[int, bool, str]:
    """X15 (b): continue.locked:hang + AF_TEST_DISABLE=lock_evidence -> rc 4 + P1a + P5(busy) -> SIGCONT -> P1b..P3."""
    with sc.open_cell(base_dir, grade=grade) as cell:
        origin = f"card:x15b-{column}"
        run = cell.start_run(origin=origin)
        assert run.run_id is not None
        wproc, rep = _start_worker_and_wait(
            cell,
            run.run_id,
            ["--setsid-children", "2"],
            tag="x15b",
            env={"AF_TEST_DISABLE": disable},
        )
        flog = cell.root_dir / "x15b-fault.log"
        holder = cell.popen_af(
            ["continue", "--run", run.run_id],
            env={
                "AF_TEST_FAULT": "continue.locked:hang",
                "AF_TEST_FAULT_LOG": str(flog),
                "AF_TEST_LOCK_DEADLINE_S": "2",
            },
        )
        try:
            harness.wait_fault(flog, "continue.locked", timeout=30.0)
            len_before = len(harness.ledger_records(cell.repo.common, run.run_id))
            ab = cell.abort(
                column=column,
                run_id=run.run_id,
                origin=origin,
                env={"AF_TEST_DISABLE": disable, "AF_TEST_LOCK_DEADLINE_S": "2"},
            )
            p1a_ok, p1a_why = sc.check_p1a(cell, run.run_id, rep["all_pids"])
            if disable != "lock_evidence":
                return ab.returncode, p1a_ok, p1a_why
            assert ab.returncode == 4, f"X15b expected rc=4, got {ab.returncode}: {ab.stdout}{ab.stderr}"
            assert p1a_ok, f"X15b P1a immediately after rc=4 failed: {p1a_why}"
            if cell.grade == "A":
                assert (cell.scope_root / f"run-{run.run_id}").is_dir(), "X15b scope should still exist before promotion"
            else:
                assert cell.board(run_id=run.run_id)["runs"][0]["intent_pending"] is True
            st_file = cell.root_dir / "x15b-probe.status"
            probe = cell.run_af(
                [
                    "scope",
                    "exec",
                    "--run",
                    run.run_id,
                    "--role",
                    "worker",
                    "--attempt",
                    "1",
                    "--stdio",
                    "pipe",
                    "--status-file",
                    str(st_file),
                    "--",
                    "/bin/true",
                ],
                env={"AF_TEST_LOCK_DEADLINE_S": "2"},
            )
            ok_p5, why_p5 = harness.p5_no_failure_record_on_refusal(
                probe.returncode,
                probe.stdout,
                probe.stderr,
                cell.repo.common,
                run.run_id,
                verb="scope exec",
                expected_ledger_len=len_before,
                expected_codes=("busy",),
                status_file=st_file,
            )
            assert ok_p5, f"X15b P5 failed: {why_p5}"
            os.kill(holder.pid, signal.SIGCONT)
            holder.wait(timeout=15)
            sc.wait_p1_to_p3(cell, run.run_id, rep["all_pids"], run.ws_path)
            return ab.returncode, True, "ok"
        finally:
            sc.cleanup_proc(holder)
            sc.cleanup_proc(wproc)


def run_x18(base_dir: Path, *, column: str, grade: str = "A") -> None:
    """X18: --silent --ignore-term -> af abort -> P1–P3."""
    with sc.open_cell(base_dir, grade=grade) as cell:
        origin = f"card:x18-{column}"
        run = cell.start_run(origin=origin)
        assert run.run_id is not None
        wproc, rep = _start_worker_and_wait(cell, run.run_id, ["--silent", "--ignore-term"], tag="x18")
        try:
            _wait_worker_leaf_live(cell, run.run_id)
            ab = cell.abort(column=column, run_id=run.run_id, origin=origin)
            assert ab.returncode == 0, ab.stdout + ab.stderr
            sc.wait_p1_to_p3(cell, run.run_id, rep["all_pids"], run.ws_path)
        finally:
            sc.cleanup_proc(wproc)


def run_x19(base_dir: Path, *, column: str, p4_duration_s: float = 60.0, grade: str = "A") -> None:
    """X19: Live-run stimuli (already_running/stale_attempt, members unchanged) + post-abort 60s P4+P5."""
    with sc.open_cell(base_dir, grade=grade) as cell:
        origin = f"card:x19-{column}"
        run = cell.start_run(origin=origin)
        assert run.run_id is not None
        wproc, rep = _start_worker_and_wait(cell, run.run_id, ["--setsid-children", "1"], tag="x19")
        try:
            _wait_worker_leaf_live(cell, run.run_id)
            b_before = cell.board(run_id=run.run_id)
            members_before = b_before["runs"][0]["scope"]["leaves"][0]["members"]
            assert members_before >= 2, b_before

            for att, expected_codes in (
                (1, ("already_running",)),
                (2, ("stale_attempt",)),
                (0, ("stale_attempt",)),
            ):
                sf = cell.root_dir / f"x19-live-{att}.status"
                r = cell.run_af(
                    [
                        "scope",
                        "exec",
                        "--run",
                        run.run_id,
                        "--role",
                        "worker",
                        "--attempt",
                        str(att),
                        "--stdio",
                        "pipe",
                        "--status-file",
                        str(sf),
                        "--",
                        "/bin/true",
                    ]
                )
                assert r.returncode != 0, f"live stimulus att={att} unexpectedly succeeded"
                st_text = sf.read_text(encoding="utf-8") if sf.is_file() else r.stderr
                assert any(code in st_text for code in expected_codes), f"expected {expected_codes}, got {st_text}"

            conc = [
                cell.popen_af(
                    [
                        "scope",
                        "exec",
                        "--run",
                        run.run_id,
                        "--role",
                        "worker",
                        "--attempt",
                        "1",
                        "--stdio",
                        "pipe",
                        "--status-file",
                        str(cell.root_dir / f"x19-live-c{i}.status"),
                        "--",
                        "/bin/true",
                    ]
                )
                for i in range(4)
            ]
            conc_statuses = []
            for i, p in enumerate(conc):
                co, ce = p.communicate(timeout=30)
                assert p.returncode != 0, f"live concurrent {i} unexpectedly succeeded"
                sf_c = cell.root_dir / f"x19-live-c{i}.status"
                st_c = sf_c.read_text(encoding="utf-8") if sf_c.is_file() else ce
                assert any(code in st_c for code in ("already_running", "stale_attempt")), (
                    f"live concurrent {i} expected already_running or stale_attempt, got {co}{st_c}"
                )
                conc_statuses.append(st_c)
            assert any("already_running" in st_c for st_c in conc_statuses), (
                f"at least one concurrent attempt expected already_running, got {conc_statuses}"
            )

            work_live = cell.run_af(["work", "--run", run.run_id, "--", "/bin/true"], cwd=run.ws_path)
            assert work_live.returncode != 0 and "already_running" in (work_live.stdout + work_live.stderr), (
                f"live af work unexpected result: rc={work_live.returncode} {work_live.stdout}{work_live.stderr}"
            )

            cont_live = cell.run_af(["continue", "--run", run.run_id], cwd=run.ws_path)
            assert cont_live.returncode == 0, (
                f"live out-of-leaf af continue unexpected result: rc={cont_live.returncode} {cont_live.stdout}{cont_live.stderr}"
            )

            b_after = cell.board(run_id=run.run_id)
            assert b_after["runs"][0]["scope"]["leaves"][0]["members"] == members_before

            ab = cell.abort(column=column, run_id=run.run_id, origin=origin)
            assert ab.returncode == 0, ab.stdout + ab.stderr
            sc.wait_p1_to_p3(cell, run.run_id, rep["all_pids"], run.ws_path)
            sc.assert_p4_x19_post_abort(cell, run.run_id, duration_s=p4_duration_s)
        finally:
            sc.cleanup_proc(wproc)


def run_x23(base_dir: Path, *, column: str, rounds: int = 10, grade: str = "A") -> None:
    """X23: 10x concurrent pair of `af abort` -> P1–P3 and exactly 1 `run.aborted`."""
    for idx in range(rounds):
        with sc.open_cell(base_dir / f"r{idx}", grade=grade) as cell:
            origin = f"card:x23-{column}-{idx}"
            run = cell.start_run(origin=origin)
            assert run.run_id is not None
            wproc, rep = _start_worker_and_wait(cell, run.run_id, ["--setsid-children", "2"], tag=f"x23-{idx}")
            try:
                _wait_worker_leaf_live(cell, run.run_id)
                ab_args = ["abort", "--run", run.run_id] if column == "run" else ["abort", "--origin", origin]
                p1 = cell.popen_af(ab_args)
                p2 = cell.popen_af(ab_args)
                o1, e1 = p1.communicate(timeout=30)
                o2, e2 = p2.communicate(timeout=30)
                assert p1.returncode == 0 or p2.returncode == 0, f"both concurrent aborts failed: {o1}{e1} / {o2}{e2}"
                sc.wait_p1_to_p3(cell, run.run_id, rep["all_pids"], run.ws_path)
            finally:
                sc.cleanup_proc(wproc)


def run_x26(base_dir: Path, *, grade: str = "A") -> None:
    with sc.open_cell(base_dir, grade=grade) as cell:
        run = cell.start_run(origin="card:x26")
        assert run.run_id is not None
        wproc, rep = _start_worker_and_wait(cell, run.run_id, ["--setsid-children", "2"], tag="x26")
        try:
            _wait_worker_leaf_live(cell, run.run_id)
            os.kill(wproc.pid, signal.SIGSTOP)
            for victim in (rep["pid"], wproc.pid):
                try:
                    os.kill(victim, signal.SIGKILL)
                except ProcessLookupError:
                    pass
            wproc.wait(timeout=10)
            assert not harness.p1a_members_dead(rep["child_pids"])[0], rep
            st_file = cell.root_dir / "x26-new.status"
            rep2_path = cell.root_dir / "x26-new-report.json"
            wproc2 = cell.spawn_worker(
                run.run_id,
                ["--silent", "--exit-after", "10"],
                report_path=rep2_path,
                status_file=st_file,
            )
            try:
                sc.wait_report(rep2_path, timeout_s=30.0)
                assert "admitted" in st_file.read_text(encoding="utf-8")
                ok, why = harness.p1a_members_dead(
                    rep["child_pids"], pgids={rep["pid"]} if grade == "C" else None
                )
                assert ok, f"old setsid children survived re-exec: {why}"
                b = cell.board(run_id=run.run_id)
                worker_leaves = [l for l in b["runs"][0]["scope"]["leaves"] if l["leaf"].startswith("worker-")]
                assert len(worker_leaves) == 1, worker_leaves
            finally:
                sc.cleanup_proc(wproc2)
        finally:
            sc.cleanup_proc(wproc)


def run_x28a(base_dir: Path, *, column: str, grade: str = "A") -> None:
    """X28 (a): guard-only (sup_watch disabled) AND supervisor-only (guard disabled) -> each P1–P3."""
    for mode, w_dis, a_dis in (
        ("guard_only", "sup_watch,timer", "sup_watch,timer"),
        ("sup_only", "guard,timer", "guard,timer"),
    ):
        with sc.open_cell(base_dir / mode, grade=grade) as cell:
            origin = f"card:x28a-{column}-{mode}"
            run = cell.start_run(origin=origin)
            assert run.run_id is not None
            wproc, rep = _start_worker_and_wait(
                cell,
                run.run_id,
                ["--setsid-children", "2"],
                tag=mode,
                env={"AF_TEST_DISABLE": w_dis},
            )
            try:
                _wait_worker_leaf_live(cell, run.run_id)
                ab = cell.abort(
                    column=column,
                    run_id=run.run_id,
                    origin=origin,
                    env={"AF_TEST_FAULT": "abort.intent_written:kill", "AF_TEST_DISABLE": a_dis},
                )
                assert ab.returncode != 0
                sc.wait_p1_to_p3(cell, run.run_id, rep["all_pids"], run.ws_path)
            finally:
                sc.cleanup_proc(wproc)


def run_x28b(
    base_dir: Path,
    *,
    column: str,
    disable_sweep: bool = False,
    grade: str = "A",
) -> tuple[bool, str]:
    """X28 (b): kill guard, disable sup_watch & timer, 1x `af continue` on sibling run -> P1–P3."""
    with sc.open_cell(base_dir, grade=grade) as cell:
        origin = f"card:x28b-{column}"
        run = cell.start_run(origin=origin)
        sib = cell.start_run(origin=f"card:x28b-sib-{column}")
        assert run.run_id is not None and sib.run_id is not None
        dis = "guard,sup_watch,timer,sweep" if disable_sweep else "guard,sup_watch,timer"
        followup_dis = dis
        term_completed = cell.root_dir / "worker-term-completed"
        worker_args = ["--setsid-children", "2"]
        check_grace = grade == "C" and not disable_sweep
        if check_grace:
            followup_dis = "sup_watch,timer"
            worker_args.extend(["--term-completed", str(term_completed)])
        wproc, rep = _start_worker_and_wait(
            cell,
            run.run_id,
            worker_args,
            tag="x28b",
            env={"AF_TEST_DISABLE": dis},
        )
        try:
            _wait_worker_leaf_live(cell, run.run_id)
            ab = cell.abort(
                column=column,
                run_id=run.run_id,
                origin=origin,
                env={"AF_TEST_FAULT": "abort.intent_written:kill", "AF_TEST_DISABLE": dis},
            )
            assert ab.returncode != 0
            cell.run_af(["continue", "--run", sib.run_id], env={"AF_TEST_DISABLE": followup_dis})
            if disable_sweep:
                time.sleep(2.0)
                p1a_ok, p1a_why = sc.check_p1a(cell, run.run_id, rep["all_pids"])
                p2_ok, p2_why = harness.p2_no_residue(
                    cell.repo.common,
                    cell.state_root,
                    run.run_id,
                    leader=cell.repo.path,
                )
                return p1a_ok and p2_ok, f"P1a={p1a_ok}:{p1a_why} P2={p2_ok}:{p2_why}"
            sc.wait_p1_to_p3(cell, run.run_id, rep["all_pids"], run.ws_path)
            if check_grace:
                assert term_completed.is_file(), "the worker did not finish its TERM handler"
            return True, "ok"
        finally:
            sc.cleanup_proc(wproc)


def run_x28b_prime(
    base_dir: Path,
    *,
    column: str,
    disable_handover: bool = False,
    grade: str = "A",
) -> tuple[bool, str]:
    """X28 (b'): like X28 (b) + aborted run lock held by stopped outside af -> sweep hands over to guard -> P1–P3."""
    with sc.open_cell(base_dir, grade=grade) as cell:
        origin = f"card:x28bp-{column}"
        run = cell.start_run(origin=origin)
        sib = cell.start_run(origin=f"card:x28bp-sib-{column}")
        assert run.run_id is not None and sib.run_id is not None
        dis_w = "sup_watch,timer"
        dis_c = "sup_watch,timer,sweep_handover" if disable_handover else "sup_watch,timer"
        wproc, rep = _start_worker_and_wait(
            cell,
            run.run_id,
            ["--setsid-children", "2"],
            tag="x28bp",
            env={"AF_TEST_DISABLE": dis_w},
        )
        flog = cell.root_dir / "x28bp-lock.log"
        holder = cell.popen_af(
            ["continue", "--run", run.run_id],
            env={
                "AF_TEST_FAULT": "continue.locked:hang",
                "AF_TEST_FAULT_LOG": str(flog),
                "AF_TEST_LOCK_DEADLINE_S": "2",
            },
        )
        try:
            harness.wait_fault(flog, "continue.locked", timeout=30.0)
            ab = cell.abort(
                column=column,
                run_id=run.run_id,
                origin=origin,
                env={"AF_TEST_FAULT": "abort.intent_written:kill", "AF_TEST_DISABLE": "guard,sup_watch,timer"},
            )
            assert ab.returncode != 0
            cell.run_af(
                ["continue", "--run", sib.run_id],
                env={"AF_TEST_DISABLE": dis_c, "AF_TEST_LOCK_DEADLINE_S": "2"},
            )
            if disable_handover:
                time.sleep(4.0)
                return harness.p3_ledger_aborted(
                    cell.seam_bin,
                    cell.repo.path,
                    cell.repo.common,
                    run.run_id,
                    state_root=cell.state_root,
                    home=cell.home,
                )
            sc.wait_p1_to_p3(cell, run.run_id, rep["all_pids"], run.ws_path)
            return True, "ok"
        finally:
            sc.cleanup_proc(holder)
            sc.cleanup_proc(wproc)


_EXPECTED_M0_LIMITS = {
    "no_outside_call",
    "run_without_scope_template",
    "grade_c_d",
    "managed_task",
}


def run_x28c(base_dir: Path, *, column: str, grade: str = "A") -> None:
    """X28 (c) & M0-9: kill guard & supervisor, NO follow-up for 30s -> S19 timer P1–P3 AND explicit outside-fault-model ABORTING + pending_cleanup + limits + 1x reconcile --all."""
    with sc.open_cell(base_dir / "natural", grade=grade) as cell:
        origin = f"card:x28c-nat-{column}"
        run = cell.start_run(origin=origin)
        assert run.run_id is not None
        wproc, rep = _start_worker_and_wait(
            cell,
            run.run_id,
            ["--setsid-children", "2"],
            tag="x28c-nat",
            env={"AF_TEST_DISABLE": "sup_watch"},
        )
        try:
            _wait_worker_leaf_live(cell, run.run_id)
            ab = cell.abort(
                column=column,
                run_id=run.run_id,
                origin=origin,
                env={"AF_TEST_FAULT": "abort.intent_written:kill", "AF_TEST_DISABLE": "guard,sup_watch"},
            )
            assert ab.returncode != 0
            os.kill(wproc.pid, signal.SIGKILL)
            wproc.wait(timeout=10)

            doc_init = cell.doctor()
            assert _EXPECTED_M0_LIMITS.issubset(set(doc_init.get("limits", []))), doc_init.get("limits")
            s19_timer = bool(doc_init.get("recovery", {}).get("timer"))
            if s19_timer:
                timer_file = cell.repo.common / "agent-flow" / "runs" / run.run_id / "timer.unit"
                if timer_file.is_file():
                    unit_name = timer_file.read_text(encoding="utf-8").strip()
                    assert unit_name == f"afdesk-reconcile-{run.run_id}", unit_name
                sc.wait_p1_to_p3(cell, run.run_id, rep["all_pids"], run.ws_path, timeout_s=30.0)
            else:
                time.sleep(30.0)
                doc = cell.doctor()
                b = cell.board(run_id=run.run_id)
                row = b["runs"][0]
                assert row["card_state"] == "ABORTING", row
                assert len(row["cleanup"]["pending"]) > 0, row
                assert row["cleanup"]["recovery"] == [], row
                assert any(item.get("run") == run.run_id for item in doc["pending_cleanup"]), doc["pending_cleanup"]
                rec = cell.run_af(["reconcile", "--all"])
                assert rec.returncode == 0, rec.stdout + rec.stderr
                sc.wait_p1_to_p3(cell, run.run_id, rep["all_pids"], run.ws_path)
        finally:
            sc.cleanup_proc(wproc)

    with sc.open_cell(base_dir / "no_followup", grade=grade) as cell:
        origin = f"card:x28c-m09-{column}"
        run = cell.start_run(origin=origin)
        assert run.run_id is not None
        wproc, rep = _start_worker_and_wait(
            cell,
            run.run_id,
            ["--setsid-children", "2"],
            tag="x28c-m09",
            env={"AF_TEST_DISABLE": "sup_watch,timer"},
        )
        try:
            _wait_worker_leaf_live(cell, run.run_id)
            ab = cell.abort(
                column=column,
                run_id=run.run_id,
                origin=origin,
                env={"AF_TEST_FAULT": "abort.intent_written:kill", "AF_TEST_DISABLE": "guard,sup_watch,timer"},
            )
            assert ab.returncode != 0
            os.kill(wproc.pid, signal.SIGKILL)
            wproc.wait(timeout=10)

            time.sleep(30.0)
            doc = cell.doctor()
            assert _EXPECTED_M0_LIMITS.issubset(set(doc.get("limits", []))), doc.get("limits")
            b = cell.board(run_id=run.run_id)
            row = b["runs"][0]
            assert row["card_state"] == "ABORTING", row
            assert len(row["cleanup"]["pending"]) > 0, row
            assert row["cleanup"]["recovery"] == [], row
            assert any(item.get("run") == run.run_id for item in doc["pending_cleanup"]), doc["pending_cleanup"]

            rec = cell.run_af(["reconcile", "--all"])
            assert rec.returncode == 0, rec.stdout + rec.stderr
            sc.wait_p1_to_p3(cell, run.run_id, rep["all_pids"], run.ws_path)
            doc_after = cell.doctor()
            assert not any(item.get("run") == run.run_id for item in doc_after["pending_cleanup"]), doc_after["pending_cleanup"]
        finally:
            sc.cleanup_proc(wproc)


def run_x28d(
    base_dir: Path,
    *,
    column: str,
    disable_guard_validity: bool = False,
    grade: str = "A",
    followup: Callable[..., subprocess.CompletedProcess[str]] | None = None,
    vacate_guard: bool = False,
) -> tuple[bool, str]:
    """X28 (d): stopped guard replaced on 1 follow-up call -> P1–P3."""
    with sc.open_cell(base_dir, grade=grade) as cell:
        origin = f"card:x28d-{column}"
        run = cell.start_run(origin=origin)
        sib = cell.start_run(origin=f"card:x28d-sib-{column}")
        assert run.run_id is not None and sib.run_id is not None
        flog = cell.root_dir / "x28d-guard.log"
        wproc, rep = _start_worker_and_wait(
            cell,
            run.run_id,
            ["--setsid-children", "2"],
            tag="x28d",
            env={"AF_TEST_DISABLE": "sup_watch,timer"},
        )
        try:
            _wait_worker_leaf_live(cell, run.run_id)
            ab = cell.abort(
                column=column,
                run_id=run.run_id,
                origin=origin,
                env={
                    "AF_TEST_FAULT": "abort.intent_written:kill,guard.promoting:hang",
                    "AF_TEST_FAULT_LOG": str(flog),
                    "AF_TEST_DISABLE": "sup_watch,timer",
                },
            )
            assert ab.returncode != 0
            hit = harness.wait_fault(flog, "guard.promoting", timeout=15.0)
            gpid = hit.pid
            sc.wait_proc_state(gpid, ("T", "t"))
            if vacate_guard:
                os.kill(gpid, signal.SIGKILL)
                harness.wait_until(lambda: harness.p1a_members_dead([gpid]), timeout_s=5.0)

            dis = "sup_watch,timer,guard_validity" if disable_guard_validity else "sup_watch,timer"
            args = ["continue", "--run", sib.run_id]
            if followup is None:
                cell.run_af(args, env={"AF_TEST_DISABLE": dis})
            else:
                followup(cell, args, env={"AF_TEST_DISABLE": dis, "AF_TEST_FAULT": "reconcile.killed:fail"}, guard_pid=gpid)
            if disable_guard_validity:
                time.sleep(3.0)
                return harness.p3_ledger_aborted(
                    cell.seam_bin,
                    cell.repo.path,
                    cell.repo.common,
                    run.run_id,
                    state_root=cell.state_root,
                    home=cell.home,
                )
            sc.wait_p1_to_p3(cell, run.run_id, rep["all_pids"], run.ws_path)
            if grade == "C":
                assert harness.p1a_members_dead([gpid])[0], gpid
            return True, "ok"
        finally:
            sc.cleanup_proc(wproc)


def run_x30(base_dir: Path, *, column: str, grade: str = "A") -> None:
    """X30: DEFAULT build af holds run lock via strace flock SIGSTOP -> seam build `af abort` evicts holder -> rc 0, P1–P3."""
    strace_bin = shutil.which("strace")
    assert strace_bin is not None, "strace required for X30"
    with sc.open_cell(base_dir, use_default_for_init=True, grade=grade) as cell:
        default_sha = hashlib.sha256(cell.default_bin.read_bytes()).hexdigest()
        seam_sha = hashlib.sha256(cell.seam_bin.read_bytes()).hexdigest()
        assert default_sha != seam_sha, "default and seam binaries must be distinct builds"
        origin = f"card:x30-{column}"
        run = cell.start_run(origin=origin, binary=cell.default_bin)
        assert run.run_id is not None and run.ws_path is not None
        wproc, rep = _start_worker_and_wait(
            cell,
            run.run_id,
            ["--setsid-children", "2"],
            tag="x30",
            binary=cell.default_bin,
        )
        lock_path = cell.repo.common / "agent-flow" / "runs" / run.run_id / "ledger.lock"
        holder = subprocess.Popen(
            [
                strace_bin,
                "-f",
                "-P",
                str(lock_path),
                "-e",
                "trace=flock",
                "-e",
                "inject=flock:signal=SIGSTOP:when=1",
                str(cell.default_bin),
                "decision",
                "answer",
                "d1",
                "--worktree",
                f"int-{run.run_id}",
                "--text",
                "hi",
            ],
            cwd=str(run.ws_path),
            env=cell.env({"AF_HUMAN_SURFACE": "1"}),
            stdin=subprocess.DEVNULL,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
        )
        af_pid: int | None = None
        af_st: int | None = None
        try:
            _wait_worker_leaf_live(cell, run.run_id)

            def _lock_held() -> tuple[bool, str]:
                entries = [e for e in _proc_locks_entries_for(lock_path) if _descends_from(e[0], holder.pid)]
                if entries:
                    return True, "ok"
                if holder.poll() is not None:
                    out_h, err_h = holder.communicate()
                    return False, f"default af holder exited early rc={holder.returncode}: {out_h}{err_h}"
                return False, "waiting for default af to hold ledger.lock"

            harness.wait_until(_lock_held, timeout_s=10.0, interval_s=0.02)
            af_pid = next(pid for pid, _ in _proc_locks_entries_for(lock_path) if _descends_from(pid, holder.pid))
            af_st = _proc_start_time(af_pid)
            sc.wait_proc_state(af_pid, ("T", "t"))
            holder_exe = Path(os.readlink(f"/proc/{af_pid}/exe"))
            assert hashlib.sha256(holder_exe.read_bytes()).hexdigest() == default_sha, (
                f"actual FLOCK holder {holder_exe} must match default_bin, not seam_bin"
            )

            ab = cell.abort(
                column=column,
                run_id=run.run_id,
                origin=origin,
                env={"AF_TEST_LOCK_DEADLINE_S": "2"},
                binary=cell.seam_bin,
            )
            assert ab.returncode == 0, ab.stdout + ab.stderr
            sc.wait_p1_to_p3(cell, run.run_id, [*rep["all_pids"], af_pid], run.ws_path)
        finally:
            if af_pid is not None:
                _safe_kill_pid(af_pid, af_st)
            sc.cleanup_proc(holder)
            sc.cleanup_proc(wproc)


def _write_slow_reviewers(directory: Path) -> dict[str, Path]:
    directory.mkdir(parents=True, exist_ok=True)
    script = (
        "#!/usr/bin/python3 -I\n"
        "import json, os, subprocess, sys, time\n"
        "if sys.argv[1:] == ['--version']:\n"
        "    print('k9-fixture-reviewer 1.0.0')\n"
        "    raise SystemExit(0)\n"
        "cg = ''\n"
        "for line in open('/proc/self/cgroup', encoding='utf-8'):\n"
        "    if line.startswith('0::'):\n"
        "        cg = line[3:].strip()\n"
        "orphan = subprocess.Popen(\n"
        "    ['/bin/sleep', '60'],\n"
        "    start_new_session=True,\n"
        "    stdin=subprocess.DEVNULL,\n"
        "    stdout=subprocess.DEVNULL,\n"
        "    stderr=subprocess.DEVNULL,\n"
        ")\n"
        "home = os.environ.get('HOME', '.')\n"
        "tmp = os.path.join(home, 'reviewer-info.tmp')\n"
        "dst = os.path.join(home, 'reviewer-info.json')\n"
        "with open(tmp, 'w', encoding='utf-8') as f:\n"
        "    json.dump({'pid': os.getpid(), 'orphan_pid': orphan.pid, 'cgroup': cg, 'scope_leaf': os.environ.get('AF_SCOPE_LEAF', '')}, f)\n"
        "os.replace(tmp, dst)\n"
        "time.sleep(60)\n"
    )
    paths: dict[str, Path] = {}
    for name in ("claude", "codex"):
        exe = directory / name
        exe.write_text(script + f"# reviewer: {name}\n", encoding="utf-8")
        exe.chmod(0o755)
        paths[name] = exe
    return paths


def _write_slow_uv(path: Path) -> Path:
    path.parent.mkdir(parents=True, exist_ok=True)
    script = (
        "#!/usr/bin/python3 -I\n"
        "import json, os, subprocess, sys, time\n"
        "if sys.argv[1:] == ['--version']:\n"
        "    print('uv 0.99.0-fixture')\n"
        "    raise SystemExit(0)\n"
        "cg = ''\n"
        "for line in open('/proc/self/cgroup', encoding='utf-8'):\n"
        "    if line.startswith('0::'):\n"
        "        cg = line[3:].strip()\n"
        "orphan = subprocess.Popen(\n"
        "    ['/bin/sleep', '60'],\n"
        "    start_new_session=True,\n"
        "    stdin=subprocess.DEVNULL,\n"
        "    stdout=subprocess.DEVNULL,\n"
        "    stderr=subprocess.DEVNULL,\n"
        ")\n"
        "home = os.environ.get('HOME', '.')\n"
        "tmp = os.path.join(home, 'prov-info.tmp')\n"
        "dst = os.path.join(home, 'prov-info.json')\n"
        "with open(tmp, 'w', encoding='utf-8') as f:\n"
        "    json.dump({'pid': os.getpid(), 'orphan_pid': orphan.pid, 'cgroup': cg, 'scope_leaf': os.environ.get('AF_SCOPE_LEAF', '')}, f)\n"
        "os.replace(tmp, dst)\n"
        "time.sleep(60)\n"
    )
    path.write_text(script, encoding="utf-8")
    path.chmod(0o755)
    return path


def _find_ancestor_af_continue_pid(child_pid: int) -> int | None:
    cur = child_pid
    for _ in range(8):
        try:
            stat_txt = Path(f"/proc/{cur}/stat").read_text(encoding="utf-8", errors="replace")
            rparen = stat_txt.rfind(")")
            if rparen < 0:
                return None
            ppid = int(stat_txt[rparen + 2 :].split()[1])
        except (OSError, ValueError, IndexError):
            return None
        if ppid <= 1:
            return None
        try:
            cmdline = Path(f"/proc/{ppid}/cmdline").read_bytes().split(b"\x00")
            args = [a.decode("utf-8", errors="replace") for a in cmdline if a]
            if args and Path(args[0]).name.startswith("af") and "continue" in args[1:]:
                return ppid
        except OSError:
            pass
        cur = ppid
    return None


def _wait_verify_info(cell: sc.MatrixCell, run_id: str, filename: str, proc: subprocess.Popen, timeout_s: float = 60.0) -> dict:
    found: dict = {}

    def _pred() -> tuple[bool, str]:
        info = sc.find_verify_json(cell, run_id, filename)
        if info is not None:
            found.update(info)
            return True, "ok"
        if proc.poll() is not None:
            out, err = proc.communicate()
            return False, f"process exited early rc={proc.returncode}: {out}{err}"
        return False, f"waiting for {filename}"

    harness.wait_until(_pred, timeout_s=timeout_s, interval_s=0.05)
    return found


def run_x12(base_dir: Path, *, column: str, grade: str = "A") -> None:
    """X12: SIGKILL verify owner during verify (`in_leaf` `--drive first-continue` & `out_of_leaf`) -> `af abort` -> P1–P3."""
    slow_gate = (
        "import json, os, subprocess, time\n"
        "cg = ''\n"
        "for line in open('/proc/self/cgroup', encoding='utf-8'):\n"
        "    if line.startswith('0::'):\n"
        "        cg = line[3:].strip()\n"
        "orphan = subprocess.Popen(\n"
        "    ['/bin/sleep', '60'],\n"
        "    start_new_session=True,\n"
        "    stdin=subprocess.DEVNULL,\n"
        "    stdout=subprocess.DEVNULL,\n"
        "    stderr=subprocess.DEVNULL,\n"
        ")\n"
        "home = os.environ['HOME']\n"
        "tmp = os.path.join(home, 'gate-info.tmp')\n"
        "dst = os.path.join(home, 'gate-info.json')\n"
        "with open(tmp, 'w', encoding='utf-8') as f:\n"
        "    json.dump({'gate_pid': os.getpid(), 'orphan_pid': orphan.pid, 'cgroup': cg, 'scope_leaf': os.environ.get('AF_SCOPE_LEAF', ''), 'scope_run': os.environ.get('AF_RUN'), 'has_secret': 'AF_TEST_K17_PRIVATE' in os.environ}, f)\n"
        "os.replace(tmp, dst)\n"
        "time.sleep(60)\n"
    )

    with sc.open_cell(base_dir / "in_leaf", done_capable=True, extra_files={"gate.py": slow_gate}, grade=grade) as cell:
        origin = f"card:x12-in-{column}"
        run = cell.start_run(origin=origin)
        assert run.run_id is not None and run.ws_path is not None
        rep_path = cell.root_dir / "x12-in-worker.json"
        wproc = cell.spawn_worker(
            run.run_id,
            ["--drive", "first-continue", "--exit-after", "90"],
            report_path=rep_path,
            cwd=run.ws_path,
            env={"AF_TEST_K17_PRIVATE": "fixture-secret"},
        )
        try:
            rep = sc.wait_report(rep_path, timeout_s=30.0)
            info = _wait_verify_info(cell, run.run_id, "gate-info.json", wproc, timeout_s=60.0)
            gate_pid = int(info["gate_pid"])
            orphan_pid = int(info["orphan_pid"])
            assert not info["has_secret"], info
            if grade == "A":
                assert info["cgroup"].endswith(f"/run-{run.run_id}/worker-1"), info
            else:
                assert info["scope_leaf"] == "worker-1", info
                assert info["scope_run"] == run.run_id, info
            cont_pid = _find_ancestor_af_continue_pid(gate_pid)
            assert cont_pid is not None, f"could not locate in-leaf af continue parent for gate {gate_pid}"
            os.kill(cont_pid, signal.SIGKILL)
            harness.wait_until(lambda: harness.p1a_members_dead([cont_pid]), timeout_s=10.0, interval_s=0.05)
            assert harness._proc_state(orphan_pid) not in (None, "Z"), "setsid orphan died before abort"

            ab = cell.abort(column=column, run_id=run.run_id, origin=origin)
            assert ab.returncode == 0, ab.stdout + ab.stderr
            sc.wait_p1_to_p3(cell, run.run_id, [orphan_pid, gate_pid, rep["pid"], wproc.pid], run.ws_path)
        finally:
            sc.cleanup_proc(wproc)

    with sc.open_cell(base_dir / "out_of_leaf", done_capable=True, extra_files={"gate.py": slow_gate}, grade=grade) as cell:
        origin = f"card:x12-out-{column}"
        run = cell.start_run(origin=origin)
        assert run.run_id is not None and run.ws_path is not None
        sc.prepare_work_handoff(cell, run.run_id, run.ws_path)
        cont = cell.popen_af(["continue", "--run", run.run_id], cwd=run.ws_path)
        try:
            info = _wait_verify_info(cell, run.run_id, "gate-info.json", cont, timeout_s=60.0)
            gate_pid = int(info["gate_pid"])
            orphan_pid = int(info["orphan_pid"])
            if grade == "A":
                assert f"/run-{run.run_id}/verify-" in info["cgroup"], info
            else:
                assert info["scope_leaf"].startswith("verify-"), info
            os.kill(cont.pid, signal.SIGKILL)
            cont.wait(timeout=10)
            assert harness._proc_state(orphan_pid) not in (None, "Z"), "setsid orphan died before abort"

            ab = cell.abort(column=column, run_id=run.run_id, origin=origin)
            assert ab.returncode == 0, ab.stdout + ab.stderr
            sc.wait_p1_to_p3(cell, run.run_id, [orphan_pid, gate_pid, cont.pid], run.ws_path)
        finally:
            sc.cleanup_proc(cont)


def run_x13(base_dir: Path, *, column: str, grade: str = "A") -> None:
    """X13: abort during reviewer & provision, plus owner SIGKILL + abort -> P1–P3, no reviewer/provision pids."""
    for kill_owner in (False, True):
        tag = "rev_kill" if kill_owner else "rev_abort"
        revs = _write_slow_reviewers(base_dir / f"{tag}-revs")
        with sc.open_cell(base_dir / tag, done_capable=True, custom_reviewers=revs, grade=grade) as cell:
            origin = f"card:x13-{tag}-{column}"
            run = cell.start_run(origin=origin)
            assert run.run_id is not None and run.ws_path is not None
            sc.prepare_work_handoff(cell, run.run_id, run.ws_path)
            cont = cell.popen_af(["continue", "--run", run.run_id], cwd=run.ws_path)
            try:
                rinfo = _wait_verify_info(cell, run.run_id, "reviewer-info.json", cont, timeout_s=30.0)
                rpid = int(rinfo["pid"])
                rorphan = int(rinfo["orphan_pid"])
                if grade == "A":
                    assert f"/run-{run.run_id}/review-" in rinfo["cgroup"], rinfo
                else:
                    assert rinfo["scope_leaf"].startswith("review-"), rinfo
                if kill_owner:
                    os.kill(cont.pid, signal.SIGKILL)
                    cont.wait(timeout=10)
                    assert harness._proc_state(rorphan) not in (None, "Z")
                ab = cell.abort(column=column, run_id=run.run_id, origin=origin)
                assert ab.returncode == 0, ab.stdout + ab.stderr
                sc.wait_p1_to_p3(cell, run.run_id, [rpid, rorphan, cont.pid], run.ws_path)
            finally:
                sc.cleanup_proc(cont)

    for kill_owner in (False, True):
        tag = "prov_kill" if kill_owner else "prov_abort"
        uv_bin = _write_slow_uv(base_dir / f"{tag}-tools" / "uv")
        prov_files = {
            "pyproject.toml": '[project]\nname = "k9-prov"\nversion = "0.0.0"\n',
            "uv.lock": "version = 1\nrevision = 3\n",
        }
        with sc.open_cell(
            base_dir / tag,
            done_capable=True,
            extra_files=prov_files,
            extra_install_args=("--toolchain", f"uv={uv_bin}"),
            grade=grade,
        ) as cell:
            origin = f"card:x13-{tag}-{column}"
            run = cell.start_run(origin=origin)
            assert run.run_id is not None and run.ws_path is not None
            sc.prepare_work_handoff(cell, run.run_id, run.ws_path)
            cont = cell.popen_af(["continue", "--run", run.run_id], cwd=run.ws_path)
            try:
                pinfo = _wait_verify_info(cell, run.run_id, "prov-info.json", cont, timeout_s=30.0)
                ppid = int(pinfo["pid"])
                porphan = int(pinfo["orphan_pid"])
                if grade == "A":
                    assert f"/run-{run.run_id}/provision-" in pinfo["cgroup"], pinfo
                else:
                    assert pinfo["scope_leaf"].startswith("provision-"), pinfo
                if kill_owner:
                    os.kill(cont.pid, signal.SIGKILL)
                    cont.wait(timeout=10)
                    assert harness._proc_state(porphan) not in (None, "Z")
                ab = cell.abort(column=column, run_id=run.run_id, origin=origin)
                assert ab.returncode == 0, ab.stdout + ab.stderr
                sc.wait_p1_to_p3(cell, run.run_id, [ppid, porphan, cont.pid], run.ws_path)
            finally:
                sc.cleanup_proc(cont)


def run_x16a(base_dir: Path, *, column: str, grade: str = "A") -> None:
    """X16 (a): corrupt ledger (`ledger.corrupt_on_read:fail`) -> P1a, P1b, `aborted.json` & `af status` `abort_marker == True`."""
    with sc.open_cell(base_dir, grade=grade) as cell:
        origin = f"card:x16a-{column}"
        run = cell.start_run(origin=origin)
        assert run.run_id is not None
        wproc, rep = _start_worker_and_wait(cell, run.run_id, ["--setsid-children", "2"], tag="x16a")
        try:
            _wait_worker_leaf_live(cell, run.run_id)
            if column == "origin":
                strace_bin = shutil.which("strace")
                assert strace_bin is not None
                ledger = (cell.repo.common / "agent-flow" / "runs" / run.run_id / "ledger.jsonl").resolve()
                ab = subprocess.run(
                    [
                        strace_bin, "-f", "-y", "-P", str(ledger), "-e", "trace=read",
                        "-e", "inject=read:retval=0", str(cell.seam_bin), "abort", "--origin", origin,
                    ],
                    cwd=cell.repo.path,
                    env=cell.env({"AF_TEST_DISABLE": "guard,timer"}),
                    capture_output=True,
                    text=True,
                    timeout=25,
                )
                assert any(f"<{ledger}>" in line and "= 0 (INJECTED)" in line
                           for line in ab.stderr.splitlines()), ab.stderr
            else:
                ab = cell.abort(
                    column=column,
                    run_id=run.run_id,
                    origin=origin,
                    env={"AF_TEST_FAULT": "ledger.corrupt_on_read:fail"},
                )
            assert ab.returncode == 0, ab.stdout + ab.stderr
            sc.assert_p1a(cell, run.run_id, rep["all_pids"])
            wproc.wait(timeout=10)
            harness.wait_until(
                lambda: harness.p1b_scope_and_cwd_clear(cell.scope_root, run.run_id, run.ws_path),
                timeout_s=10.0,
            )
            assert (cell.repo.common / "agent-flow" / "runs" / run.run_id / "aborted.json").is_file()
            st = cell.run_af(["status", "--run", run.run_id])
            assert st.returncode == 0, st.stdout + st.stderr
            sdoc = json.loads(st.stdout.splitlines()[0])
            runs_list = sdoc.get("runs") or []
            assert any(r.get("run") == run.run_id and r.get("abort_marker") is True for r in runs_list), sdoc
            row = cell.board(run_id=run.run_id)["runs"][0]
            assert row["intent_pending"] is False, row
        finally:
            sc.cleanup_proc(wproc)


def run_x16b(base_dir: Path, *, column: str, grade: str = "A") -> None:
    """X16 (b): unreadable ledger (`strace` openat EACCES) -> rc 4 + P1a -> `af reconcile --run` -> P1–P3."""
    strace_bin = shutil.which("strace")
    assert strace_bin is not None, "strace required for X16b (SPEC/M0.md §6.4)"
    with sc.open_cell(base_dir, grade=grade) as cell:
        origin = f"card:x16b-{column}"
        run = cell.start_run(origin=origin)
        assert run.run_id is not None
        wproc, rep = _start_worker_and_wait(
            cell,
            run.run_id,
            ["--ignore-term", "--setsid-children", "2"],
            tag="x16b",
            env={"AF_TEST_DISABLE": "sup_watch"},
        )
        try:
            _wait_worker_leaf_live(cell, run.run_id)
            ledger_real = os.path.realpath(cell.repo.common / "agent-flow" / "runs" / run.run_id / "ledger.jsonl")
            ab_args = ["abort", "--run", run.run_id] if column == "run" else ["abort", "--origin", origin]
            ab = subprocess.run(
                [
                    strace_bin,
                    "-f",
                    "-P",
                    ledger_real,
                    "-P",
                    "ledger.jsonl",
                    "-e",
                    "trace=openat",
                    "-e",
                    "inject=openat:error=EACCES",
                    str(cell.seam_bin),
                    *ab_args,
                ],
                cwd=str(cell.repo.path),
                env=cell.env({"AF_TEST_DISABLE": "guard,timer"}),
                capture_output=True,
                text=True,
                timeout=25,
            )
            assert ab.returncode == 4, ab.stdout + ab.stderr
            doc = json.loads(ab.stdout.splitlines()[-1])
            assert doc.get("accepted") is True and any("ledger_unreadable" in str(x) for x in doc.get("pending", [])), doc
            sc.assert_p1a(cell, run.run_id, rep["all_pids"])
            rec = cell.run_af(["reconcile", "--run", run.run_id])
            assert rec.returncode == 0, rec.stdout + rec.stderr
            sc.wait_p1_to_p3(cell, run.run_id, rep["all_pids"], run.ws_path)
        finally:
            sc.cleanup_proc(wproc)


def run_x17(base_dir: Path, *, column: str, grade: str = "A") -> None:
    """X17: ledger append failure (`strace` renameat/renameat2 ENOSPC) -> rc 4 + P1a -> `af reconcile --run` -> P1–P3."""
    strace_bin = shutil.which("strace")
    assert strace_bin is not None, "strace required for X17 (SPEC/M0.md §6.4)"
    with sc.open_cell(base_dir, grade=grade) as cell:
        origin = f"card:x17-{column}"
        run = cell.start_run(origin=origin)
        assert run.run_id is not None
        wproc, rep = _start_worker_and_wait(
            cell,
            run.run_id,
            ["--ignore-term", "--setsid-children", "2"],
            tag="x17",
            env={"AF_TEST_DISABLE": "sup_watch"},
        )
        try:
            _wait_worker_leaf_live(cell, run.run_id)
            ledger_real = os.path.realpath(cell.repo.common / "agent-flow" / "runs" / run.run_id / "ledger.jsonl")
            ab_args = ["abort", "--run", run.run_id] if column == "run" else ["abort", "--origin", origin]
            ab = subprocess.run(
                [
                    strace_bin,
                    "-f",
                    "-P",
                    ledger_real,
                    "-P",
                    "ledger.jsonl",
                    "-e",
                    "trace=renameat,renameat2",
                    "-e",
                    "inject=renameat,renameat2:error=ENOSPC",
                    str(cell.seam_bin),
                    *ab_args,
                ],
                cwd=str(cell.repo.path),
                env=cell.env({"AF_TEST_DISABLE": "guard,timer"}),
                capture_output=True,
                text=True,
                timeout=25,
            )
            assert ab.returncode == 4, ab.stdout + ab.stderr
            sc.assert_p1a(cell, run.run_id, rep["all_pids"])
            assert cell.board(run_id=run.run_id)["runs"][0]["intent_pending"] is True
            rec = cell.run_af(["reconcile", "--run", run.run_id])
            assert rec.returncode == 0, rec.stdout + rec.stderr
            sc.wait_p1_to_p3(cell, run.run_id, rep["all_pids"], run.ws_path)
        finally:
            sc.cleanup_proc(wproc)


def run_x24(base_dir: Path, *, column: str, grade: str = "A") -> None:
    """X24: worker inside leaf calls `af abort` (`--run` or `--origin`) -> call rc == 4, supervisor promotes -> P1–P3."""
    with sc.open_cell(base_dir, grade=grade) as cell:
        origin = f"card:x24-{column}"
        run = cell.start_run(origin=origin)
        assert run.run_id is not None
        rep_path = cell.root_dir / "x24-report.json"
        bin_dir = cell.root_dir / "x24-bin"
        bin_dir.mkdir(parents=True, exist_ok=True)
        af_link = bin_dir / "af"
        if af_link.exists() or af_link.is_symlink():
            af_link.unlink()
        af_link.symlink_to(cell.seam_bin)
        call_cmd = "af abort --run $AF_RUN" if column == "run" else f"af abort --origin {origin}"
        wproc = cell.spawn_worker(
            run.run_id,
            ["--setsid-children", "2", "--call", call_cmd],
            report_path=rep_path,
            env={"PATH": f"{bin_dir}:{os.environ.get('PATH', '/usr/bin:/bin')}"},
        )
        try:
            rep = sc.wait_report(rep_path, timeout_s=30.0)
            harness.wait_until(
                lambda: (
                    json.loads(rep_path.read_text(encoding="utf-8")).get("call_exit_code") is not None,
                    "waiting for in-scope abort call exit code",
                ),
                timeout_s=30.0,
            )
            final_rep = json.loads(rep_path.read_text(encoding="utf-8"))
            assert final_rep["call_exit_code"] == 4, final_rep
            sc.wait_p1_to_p3(cell, run.run_id, rep["all_pids"], run.ws_path)
        finally:
            sc.cleanup_proc(wproc)


def run_x27(base_dir: Path, *, column: str, grade: str = "A") -> None:
    """X27: outside `af continue` stopped during provision (`verify.provisioned:hang`) -> `af abort` kills without wake -> P1–P3."""
    with sc.open_cell(base_dir, done_capable=True, grade=grade) as cell:
        origin = f"card:x27-{column}"
        run = cell.start_run(origin=origin)
        assert run.run_id is not None and run.ws_path is not None
        sc.prepare_work_handoff(cell, run.run_id, run.ws_path)
        flog = cell.root_dir / "x27.log"
        cont = cell.popen_af(
            ["continue", "--run", run.run_id],
            env={"AF_TEST_FAULT": "verify.provisioned:hang", "AF_TEST_FAULT_LOG": str(flog)},
            cwd=run.ws_path,
        )
        try:
            harness.wait_fault(flog, "verify.provisioned", timeout=30.0)
            sc.wait_proc_state(cont.pid, ("T", "t"))
            ab = cell.abort(column=column, run_id=run.run_id, origin=origin)
            assert ab.returncode == 0, ab.stdout + ab.stderr
            cont.wait(timeout=10)
            sc.wait_p1_to_p3(cell, run.run_id, [cont.pid], run.ws_path)
        finally:
            sc.cleanup_proc(cont)


def run_x27b(base_dir: Path, *, column: str, grade: str = "A") -> None:
    """X27 (b): outside `af continue` stopped at `control.checked:hang` (before join, holding run.lock) -> `af abort` without wake -> P1–P3."""
    with sc.open_cell(base_dir, done_capable=True, grade=grade) as cell:
        origin = f"card:x27b-{column}"
        run = cell.start_run(origin=origin)
        assert run.run_id is not None and run.ws_path is not None
        sc.prepare_work_handoff(cell, run.run_id, run.ws_path)
        flog = cell.root_dir / "x27b.log"
        cont = cell.popen_af(
            ["continue", "--run", run.run_id],
            env={"AF_TEST_FAULT": "control.checked:hang", "AF_TEST_FAULT_LOG": str(flog)},
            cwd=run.ws_path,
        )
        try:
            harness.wait_fault(flog, "control.checked", timeout=30.0)
            sc.wait_proc_state(cont.pid, ("T", "t"))
            ab = cell.abort(column=column, run_id=run.run_id, origin=origin)
            assert ab.returncode == 0, ab.stdout + ab.stderr
            cont.wait(timeout=10)
            sc.wait_p1_to_p3(cell, run.run_id, [cont.pid], run.ws_path)
        finally:
            sc.cleanup_proc(cont)


def run_x43(base_dir: Path, *, column: str, grade: str = "A") -> None:
    """X43: strace verifies dir fsync follows linkat inside commit.gate and precedes cgroup.kill; EIO -> rc 4 + intent_durability -> reconcile -> P1–P3."""
    strace_bin = shutil.which("strace")
    assert strace_bin is not None, "strace required for X43 (SPEC/M0.md §6.4)"

    with sc.open_cell(base_dir / "order", grade=grade) as cell:
        origin = f"card:x43a-{column}"
        run = cell.start_run(origin=origin)
        assert run.run_id is not None
        wproc, rep = _start_worker_and_wait(
            cell,
            run.run_id,
            ["--ignore-term", "--setsid-children", "2"],
            tag="x43a",
            env={"AF_TEST_DISABLE": "sup_watch"},
        )
        trace_file = cell.root_dir / "x43-trace.log"
        fault_log = cell.root_dir / "x43-fault.log"
        try:
            _wait_worker_leaf_live(cell, run.run_id)
            ab_args = ["abort", "--run", run.run_id] if column == "run" else ["abort", "--origin", origin]
            trace_syscalls = "trace=linkat,fsync,write,flock,close" if grade == "A" else "trace=linkat,fsync,write,flock,close,kill,pidfd_send_signal"
            res = subprocess.run(
                [
                    strace_bin,
                    "-y",
                    "-f",
                    "-ttt",
                    "-e",
                    trace_syscalls,
                    "-o",
                    str(trace_file),
                    str(cell.seam_bin),
                    *ab_args,
                ],
                cwd=str(cell.repo.path),
                env=cell.env({"AF_TEST_DISABLE": "guard,timer", "AF_TEST_FAULT_LOG": str(fault_log)}),
                capture_output=True,
                text=True,
                timeout=30,
            )
            assert res.returncode == 0, res.stdout + res.stderr
            sync_pid = next(
                ln.split()[1]
                for ln in fault_log.read_text(encoding="utf-8").splitlines()
                if ln.startswith("abort.intent_synced ")
            )
            lines = trace_file.read_text(encoding="utf-8", errors="replace").splitlines()
            run_dir_real = os.path.realpath(cell.repo.common / "agent-flow" / "runs" / run.run_id)
            gate_real = os.path.realpath(cell.repo.common / "agent-flow" / "runs" / run.run_id / "commit.gate")

            gate_lock_idx = None
            gate_fd_token = None
            link_idx = None
            fsync_idx = None
            gate_un_idx = None
            synced_write_idx = None
            frozen_write_idx = None
            cgroup_kill_idx = None
            signals = []
            for idx, line in enumerate(lines):
                sig = re.match(
                    r"\d+\s+(\d+\.\d+)\s+(?:kill|pidfd_send_signal)\(.*?, (SIG(?:TERM|KILL|STOP|CONT))\b",
                    line,
                )
                if sig:
                    signals.append((idx, float(sig[1]), sig[2]))
                if not line.startswith(f"{sync_pid} "):
                    continue
                if "flock(" in line and "LOCK_EX" in line and f"<{gate_real}>" in line and "= 0" in line:
                    m = re.search(r"flock\((\d+<[^>]+>)", line)
                    if m:
                        gate_lock_idx = idx
                        gate_fd_token = m.group(1)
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
                if (
                    gate_fd_token is not None
                    and link_idx is not None
                    and f"({gate_fd_token}" in line
                    and (("flock(" in line and "LOCK_UN" in line) or "close(" in line)
                    and gate_un_idx is None
                ):
                    gate_un_idx = idx
                if "write(" in line and "abort.intent_synced" in line and synced_write_idx is None:
                    synced_write_idx = idx
                if "write(" in line and "abort.frozen" in line and frozen_write_idx is None:
                    frozen_write_idx = idx
                if "write(" in line and "cgroup.kill>" in line and cgroup_kill_idx is None:
                    cgroup_kill_idx = idx
            assert gate_lock_idx is not None and link_idx is not None and fsync_idx is not None and gate_un_idx is not None, (
                gate_lock_idx,
                link_idx,
                fsync_idx,
                gate_un_idx,
            )
            assert gate_lock_idx < link_idx < fsync_idx < gate_un_idx
            assert synced_write_idx is not None and fsync_idx < synced_write_idx
            if grade == "A":
                assert cgroup_kill_idx is not None and fsync_idx < cgroup_kill_idx, (fsync_idx, cgroup_kill_idx)
            else:
                assert signals and all(fsync_idx < idx for idx, _, _ in signals), (fsync_idx, signals)
                stop_idx = next(idx for idx, _, sig in signals if sig == "SIGSTOP")
                term_idx = next(idx for idx, _, sig in signals if sig in ("SIGTERM", "SIGKILL"))
                assert frozen_write_idx is not None and stop_idx < frozen_write_idx < term_idx, (
                    stop_idx, frozen_write_idx, term_idx, signals
                )
                term = next(at for _, at, sig in signals if sig == "SIGTERM")
                kill = next(at for _, at, sig in signals if sig == "SIGKILL")
                assert kill - term >= 1.99, (term, kill, signals)
            sc.wait_p1_to_p3(cell, run.run_id, rep["all_pids"], run.ws_path)
        finally:
            sc.cleanup_proc(wproc)

    with sc.open_cell(base_dir / "eio", grade=grade) as cell:
        origin = f"card:x43b-{column}"
        run = cell.start_run(origin=origin)
        assert run.run_id is not None
        wproc, rep = _start_worker_and_wait(
            cell,
            run.run_id,
            ["--ignore-term", "--setsid-children", "2"],
            tag="x43b",
            env={"AF_TEST_DISABLE": "sup_watch"},
        )
        run_dir_real = os.path.realpath(cell.repo.common / "agent-flow" / "runs" / run.run_id)
        try:
            _wait_worker_leaf_live(cell, run.run_id)
            ab_args = ["abort", "--run", run.run_id] if column == "run" else ["abort", "--origin", origin]
            res = subprocess.run(
                [
                    strace_bin,
                    "-y",
                    "-f",
                    "-P",
                    run_dir_real,
                    "-e",
                    "trace=fsync",
                    "-e",
                    "inject=fsync:error=EIO",
                    str(cell.seam_bin),
                    *ab_args,
                ],
                cwd=str(cell.repo.path),
                env=cell.env({"AF_TEST_DISABLE": "guard,timer"}),
                capture_output=True,
                text=True,
                timeout=30,
            )
            assert res.returncode == 4, res.stdout + res.stderr
            doc = json.loads(res.stdout.splitlines()[-1])
            assert any("intent_durability" in str(x) for x in doc.get("pending", [])), doc
            sc.assert_p1a(cell, run.run_id, rep["all_pids"])
            rec = cell.run_af(["reconcile", "--run", run.run_id])
            assert rec.returncode == 0, rec.stdout + rec.stderr
            sc.wait_p1_to_p3(cell, run.run_id, rep["all_pids"], run.ws_path)
        finally:
            sc.cleanup_proc(wproc)
