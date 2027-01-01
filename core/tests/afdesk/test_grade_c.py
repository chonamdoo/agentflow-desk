from __future__ import annotations

import fcntl
from functools import partial
import json
import os
from pathlib import Path
import pty
import select
import shutil
import signal
import subprocess
import sys
import termios
import threading
import time

import pytest

from afdesk import harness
from afdesk.matrix import cells
from afdesk.matrix import scenario as sc
from afdesk.matrix.test_matrix_origin import run_x14_origin, run_x25_origin
from afdesk.matrix.test_matrix_run import run_x47


def _proc_stat_fields(pid: int) -> list[str] | None:
    try:
        txt = Path(f"/proc/{pid}/stat").read_bytes()
        rparen = txt.rfind(b")")
        if rparen < 0:
            return None
        return txt[rparen + 2 :].decode("ascii").split()
    except OSError:
        return None


def _proc_pgid(pid: int) -> int | None:
    fields = _proc_stat_fields(pid)
    if not fields or len(fields) < 3:
        return None
    try:
        return int(fields[2])
    except ValueError:
        return None


def _proc_sid(pid: int) -> int | None:
    fields = _proc_stat_fields(pid)
    if not fields or len(fields) < 4:
        return None
    try:
        return int(fields[3])
    except ValueError:
        return None


def _proc_start_time(pid: int) -> int | None:
    fields = _proc_stat_fields(pid)
    if not fields or len(fields) < 20:
        return None
    try:
        return int(fields[19])
    except ValueError:
        return None


def _safe_kill_pid(pid: int, start_time: int | None) -> None:
    if start_time is None or _proc_start_time(pid) != start_time:
        return
    try:
        os.kill(pid, signal.SIGKILL)
    except OSError:
        pass


def _wait_worker_leaf_live(cell: sc.MatrixCell, run_id: str, timeout_s: float = 15.0) -> dict:
    found: dict = {}

    def _pred() -> tuple[bool, str]:
        b = cell.board(run_id=run_id)
        leaves = b["runs"][0]["scope"]["leaves"]
        if any(l["members"] > 0 for l in leaves):
            found["board"] = b
            return True, "ok"
        return False, f"no populated leaf yet: {leaves}"

    harness.wait_until(_pred, timeout_s=timeout_s, interval_s=0.05)
    return found["board"]


def _spawn_pty_shell(shell_script: str, cwd: Path, env: dict[str, str]):
    m_fd, s_fd = pty.openpty()
    output_chunks: list[bytes] = []
    stop_drain = threading.Event()

    def _drain() -> None:
        while not stop_drain.is_set():
            try:
                rlist, _, _ = select.select([m_fd], [], [], 0.05)
            except (OSError, ValueError):
                break
            if not rlist:
                continue
            try:
                chunk = os.read(m_fd, 4096)
            except OSError:
                break
            if not chunk:
                break
            output_chunks.append(chunk)

    drain_t = threading.Thread(target=_drain, daemon=True)
    drain_t.start()

    def _attach() -> None:
        os.setsid()
        fcntl.ioctl(0, termios.TIOCSCTTY, 0)

    proc = subprocess.Popen(
        [sys.executable, "-c", shell_script],
        cwd=str(cwd),
        env=env,
        stdin=s_fd,
        stdout=s_fd,
        stderr=s_fd,
        preexec_fn=_attach,
        close_fds=True,
    )
    os.close(s_fd)
    return proc, m_fd, stop_drain, drain_t, output_chunks


def _close_pty_shell(
    proc: subprocess.Popen,
    m_fd: int,
    stop_drain: threading.Event,
    drain_t: threading.Thread,
) -> None:
    sc.cleanup_proc(proc)
    stop_drain.set()
    try:
        os.close(m_fd)
    except OSError:
        pass
    drain_t.join(timeout=2.0)


def _with_denied_proc_paths(
    cell: sc.MatrixCell,
    args: list[str],
    denied: list[str],
    *,
    errno: str = "EACCES",
    env: dict[str, str] | None = None,
) -> subprocess.CompletedProcess[str]:
    strace_bin = shutil.which("strace")
    assert strace_bin is not None, "strace required to deny /proc reads"
    result = subprocess.run(
        [
            strace_bin,
            "-f",
            *(arg for path in denied for arg in ("-P", path)),
            "-e",
            "trace=?open,openat",
            "-e",
            f"inject=?open,openat:error={errno}",
            str(cell.seam_bin),
            *args,
        ],
        cwd=cell.repo.path,
        env=cell.env(env),
        capture_output=True,
        text=True,
        timeout=30,
    )
    for path in denied:
        assert any(
            f'"{path}"' in line and errno in line and "(INJECTED)" in line
            for line in result.stderr.splitlines()
        ), result.stderr
    return result


def _with_unreadable_proc_locks(
    cell: sc.MatrixCell,
    args: list[str],
    *,
    env: dict[str, str] | None = None,
    guard_pid: int | None = None,
    deny_fdinfo: bool = False,
) -> subprocess.CompletedProcess[str]:
    denied = ["/proc/locks"]
    if deny_fdinfo:
        assert guard_pid is not None
        denied.append(f"/proc/{guard_pid}/fdinfo")
    return _with_denied_proc_paths(cell, args, denied, env=env)


@pytest.mark.parametrize("syscall", ["pidfd_open", "pidfd_send_signal"])
def test_grade_c_init_refuses_unavailable_pidfd(tmp_path: Path, syscall: str):
    with sc.open_cell(tmp_path, grade="C") as cell:
        strace_bin = shutil.which("strace")
        assert strace_bin is not None, f"strace required to deny {syscall}"
        xdg_state = cell.root_dir / "probe-state"
        result = subprocess.run(
            [
                strace_bin, "-e", f"trace={syscall}", "-e", f"inject={syscall}:error=ENOSYS",
                str(cell.default_bin), "scope", "init", "--grade", "C",
            ],
            cwd=cell.repo.path,
            env=cell.env({"XDG_STATE_HOME": str(xdg_state)}),
            capture_output=True,
            text=True,
            timeout=15,
        )
        assert any(
            line.startswith(f"{syscall}(") and "ENOSYS" in line and "(INJECTED)" in line
            for line in result.stderr.splitlines()
        ), result.stderr
        assert result.returncode == 78, result.stdout + result.stderr
        assert f"no_scope: Grade C requires {syscall}" in result.stderr
        assert not result.stdout and not list(xdg_state.rglob("scope.json"))


def test_group_kill_ends_known_processes(tmp_path: Path):
    with sc.open_cell(tmp_path / "k17_1", grade="C") as cell:
        init_again = cell.run_af(["scope", "init", "--grade", "C"])
        assert init_again.returncode == 0, init_again.stdout + init_again.stderr
        init_doc = json.loads(init_again.stdout.splitlines()[-1])
        assert init_doc["grade"] == "C", init_doc
        assert init_doc["guarantee"] == "best_effort", init_doc

        config = cell.state_root / "scope.json"
        config_before = config.read_bytes()
        for args in (
            ["--grade", "C", "--root", "relative-root"],
            ["--grade", "C", "--root", str(cell.root_dir / ".." / "invalid-root")],
            ["--grade", "D"],
        ):
            rejected = cell.run_af(["scope", "init", *args])
            assert rejected.returncode == 78 and "no_scope:" in rejected.stderr, rejected
            assert config.read_bytes() == config_before

        doc = cell.doctor()
        assert doc["scope"]["grade"] == "C", doc
        assert "grade_c_d" in doc.get("limits", []), doc

        run = cell.start_run(origin="card:k17-1")
        assert run.run_id is not None and run.ws_path is not None

        rep_path = cell.root_dir / "k17-grp.json"
        w_script = (
            "import json, os, signal, subprocess, time\n"
            "signal.signal(signal.SIGTERM, signal.SIG_IGN)\n"
            "child = subprocess.Popen(['/bin/sleep', '60'], stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)\n"
            "payload = {'pid': os.getpid(), 'child_pid': child.pid, 'pgid': os.getpgrp()}\n"
            f"with open({str(rep_path)!r} + '.tmp', 'w', encoding='utf-8') as f:\n"
            "    json.dump(payload, f)\n"
            f"os.replace({str(rep_path)!r} + '.tmp', {str(rep_path)!r})\n"
            "while True:\n"
            "    time.sleep(0.5)\n"
        )
        sup = cell.popen_af(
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
                "--",
                sys.executable,
                "-c",
                w_script,
            ],
            cwd=run.ws_path,
            env={"AF_RUN": run.run_id},
        )
        try:
            rep = sc.wait_report(rep_path, timeout_s=30.0)
            board_before = _wait_worker_leaf_live(cell, run.run_id)
            run_row = board_before["runs"][0]
            assert board_before["scope"]["grade"] == "C", board_before
            assert run_row["scope"]["guarantee"] == "best_effort", run_row
            assert any(l["members"] >= 2 for l in run_row["scope"]["leaves"]), run_row
            assert _proc_pgid(rep["child_pid"]) == rep["pgid"], rep
            assert not harness.p1a_members_dead([], pgids={rep["pgid"]})[0], rep

            ab = cell.abort(column="run", run_id=run.run_id)
            assert ab.returncode == 0, ab.stdout + ab.stderr
            ab_doc = json.loads(ab.stdout.splitlines()[-1])
            assert ab_doc.get("guarantee") == "best_effort", ab_doc

            sc.wait_p1_to_p3(
                cell,
                run.run_id,
                [rep["pid"], rep["child_pid"], sup.pid],
                run.ws_path,
            )
        finally:
            sc.cleanup_proc(sup)


def test_reaped_worker_group_keeps_verified_members(tmp_path: Path):
    for supervisor_alive in (True, False):
        with sc.open_cell(tmp_path / str(supervisor_alive), grade="C") as cell:
            run = cell.start_run(origin="card:k17-reaped")
            assert run.run_id is not None and run.ws_path is not None
            report_path = cell.root_dir / "worker.json"
            exit_file = cell.root_dir / "exit-worker"
            fault_log = cell.root_dir / "supervisor.log"
            script = (
                "import json, os, pathlib, subprocess, time\n"
                "child = subprocess.Popen(['/bin/sleep', '60'], env={}, "
                "stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)\n"
                f"pathlib.Path({str(report_path)!r}).write_text(json.dumps(dict(pid=os.getpid(), child=child.pid)))\n"
                f"while not pathlib.Path({str(exit_file)!r}).exists(): time.sleep(.02)\n"
            )
            sup = cell.popen_af(
                [
                    "scope", "exec", "--run", run.run_id, "--role", "worker",
                    "--attempt", "1", "--stdio", "pipe", "--", sys.executable, "-c", script,
                ],
                cwd=run.ws_path,
                env={
                    "AF_TEST_FAULT": "sup.child_exited:hang",
                    "AF_TEST_FAULT_LOG": str(fault_log),
                    "AF_TEST_DISABLE": "sup_watch",
                },
            )
            child_pid = child_start = None
            try:
                rep = sc.wait_report(report_path)
                child_pid = rep["child"]
                child_start = _proc_start_time(child_pid)
                assert child_start is not None
                assert _proc_pgid(child_pid) == rep["pid"], rep
                assert b"AF_SCOPE_ORIGIN=" not in Path(f"/proc/{child_pid}/environ").read_bytes()
                assert _wait_worker_leaf_live(cell, run.run_id)["scope"]["grade"] == "C"
                assert cell.grade_c_pgids(run.run_id) == {rep["pid"]}
                exit_file.touch()
                hit = harness.wait_fault(fault_log, "sup.child_exited", timeout=15)
                assert hit.pid == sup.pid
                sc.wait_proc_state(sup.pid, ("T", "t"))
                assert not Path(f"/proc/{rep['pid']}/stat").exists(), rep
                assert cells._ppid(child_pid) == sup.pid, rep
                if supervisor_alive:
                    refused = cell.run_af(
                        ["scope", "exec", "--run", run.run_id, "--role", "worker", "--attempt", "1", "--", "true"],
                        env={"AF_TEST_DISABLE": "gate_live_sup"},
                    )
                    assert refused.returncode == 2, refused.stdout + refused.stderr
                    assert "already_running:" in refused.stderr
                    assert _proc_start_time(child_pid) == child_start
                    assert harness._proc_state(child_pid) not in (None, "Z")
                if not supervisor_alive:
                    sup.kill()
                    sup.wait(timeout=10)
                result = cell.abort(
                    column="run",
                    run_id=run.run_id,
                    env={"AF_TEST_DISABLE": "sup_watch,guard,timer"},
                )
                response = harness.parse_report(result)
                assert response["guarantee"] == "best_effort", response
                assert result.returncode == 0, result.stdout + result.stderr
                sc.assert_p1a(cell, run.run_id, [rep["pid"], child_pid])
                if supervisor_alive:
                    os.kill(sup.pid, signal.SIGCONT)
                    sup.wait(timeout=15)
                sc.wait_p1_to_p3(cell, run.run_id, [rep["pid"], child_pid, sup.pid], run.ws_path)
            finally:
                if child_pid is not None:
                    _safe_kill_pid(child_pid, child_start)
                sc.cleanup_proc(sup)


@pytest.mark.parametrize("stdio", ["pipe", "inherit"])
@pytest.mark.parametrize(
    "ending", ["early_death", "keeper_death", "witnessed_death", "completed", "launch_failed", "no_close_range"],
)
def test_group_keeper_admission_and_cleanup(tmp_path: Path, stdio: str, ending: str):
    with sc.open_cell(tmp_path / "keeper", grade="C") as cell:
        run = cell.start_run(origin="card:k17-keeper")
        assert run.run_id is not None and run.ws_path is not None
        report_path = cell.root_dir / "worker.json"
        release_path = cell.root_dir / "release"
        rename_path = cell.root_dir / "rename"
        fault_log = cell.root_dir / "fault.log"
        scope_dir = cell.repo.common / "agent-flow" / "runs" / run.run_id / "scope"
        if ending == "witnessed_death":
            member_script = (
                "import ctypes, pathlib, time\n"
                + f"while not pathlib.Path({str(rename_path)!r}).exists(): time.sleep(.02)\n"
                + "assert ctypes.CDLL(None).prctl(15, b'af ) Caf\\xe9', 0, 0, 0) == 0\n"
                + "time.sleep(60)\n"
            )
            child = (
                f"child = subprocess.Popen([{sys.executable!r}, '-c', {member_script!r}], cwd='/', env={{}}, "
                "stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)\n"
            )
        elif ending in ("early_death", "keeper_death"):
            child = (
                "child = subprocess.Popen(['/bin/sleep', '60'], cwd='/', env={}, "
                "stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)\n"
            )
        else:
            child = "child = None\n"
        script = (
            "import json, os, pathlib, subprocess, time\n"
            + child
            + f"report = pathlib.Path({str(report_path)!r})\n"
            + "tmp = report.with_suffix('.tmp')\n"
            + "tmp.write_text(json.dumps(dict(pid=os.getpid(), child=child.pid if child else None)))\n"
            + "tmp.replace(report)\n"
            + f"while not pathlib.Path({str(release_path)!r}).exists(): time.sleep(.02)\n"
        )
        args = [
            "scope", "exec", "--run", run.run_id, "--role", "worker",
            "--attempt", "1", "--stdio", stdio, "--", sys.executable, "-c", script,
        ]
        binary = cell.seam_bin
        if ending in ("early_death", "witnessed_death"):
            reaper = (
                "import ctypes, os, subprocess, sys\n"
                "libc = ctypes.CDLL(None, use_errno=True)\n"
                "if libc.prctl(36, 1, 0, 0, 0) != 0:\n"
                "    raise OSError(ctypes.get_errno(), 'PR_SET_CHILD_SUBREAPER')\n"
                "supervisor = subprocess.Popen(sys.argv[1:])\n"
                "while True:\n"
                "    try:\n"
                "        pid, status = os.waitpid(-1, 0)\n"
                "    except ChildProcessError:\n"
                "        break\n"
                "    if pid == supervisor.pid:\n"
                "        supervisor.returncode = os.waitstatus_to_exitcode(status)\n"
            )
            args = ["-c", reaper, str(binary), *args]
            binary = Path(sys.executable)
        elif ending == "no_close_range":
            wrapper = """
import ctypes, errno, os, sys
class Filter(ctypes.Structure):
    _fields_ = [('code', ctypes.c_ushort), ('jt', ctypes.c_ubyte),
                ('jf', ctypes.c_ubyte), ('k', ctypes.c_uint)]
class Program(ctypes.Structure):
    _fields_ = [('len', ctypes.c_ushort), ('filter', ctypes.POINTER(Filter))]
rules = (Filter * 4)((0x20, 0, 0, 0), (0x15, 0, 1, 436),
                     (0x06, 0, 0, 0x00050000 | errno.ENOSYS), (0x06, 0, 0, 0x7fff0000))
program = Program(len(rules), rules)
libc = ctypes.CDLL(None, use_errno=True)
assert libc.prctl(38, 1, 0, 0, 0) == 0, ctypes.get_errno()
assert libc.prctl(22, 2, ctypes.byref(program), 0, 0) == 0, ctypes.get_errno()
assert libc.syscall(436, 1000, 1000, 0) == -1 and ctypes.get_errno() == errno.ENOSYS
fd = os.open('/dev/null', os.O_RDONLY)
os.dup2(fd, 105, inheritable=True)
os.execv(sys.argv[1], sys.argv[1:])
"""
            args = ["-c", wrapper, str(binary), *args]
            binary = Path(sys.executable)
        launch = cell.popen_af(
            args,
            binary=binary,
            cwd=run.ws_path,
            env={
                "AF_TEST_FAULT": (
                    "scope.admitted:hang,sup.child_exited:hang"
                    if ending == "witnessed_death" else "scope.admitted:hang"
                ),
                "AF_TEST_FAULT_LOG": str(fault_log),
                "AF_TEST_DISABLE": "sup_watch,guard,timer",
            },
        )
        supervisor_fd = keeper_fd = child_fd = None
        try:
            hit = harness.wait_fault(fault_log, "scope.admitted", timeout=15)
            supervisor_pid = hit.pid
            if ending in ("early_death", "witnessed_death"):
                assert cells._ppid(supervisor_pid) == launch.pid
            else:
                assert supervisor_pid == launch.pid
            supervisor_fd = os.pidfd_open(supervisor_pid)
            sc.wait_proc_state(supervisor_pid, ("T", "t"))
            [receipt_path] = scope_dir.glob("worker-*.json")
            receipt = json.loads(receipt_path.read_text(encoding="utf-8"))
            keeper = receipt["group_keeper"]
            keeper_pid = keeper["pid"]
            leader_pid = receipt["child"]["pid"]
            assert keeper_pid not in (supervisor_pid, leader_pid)
            keeper_fd = os.pidfd_open(keeper_pid)
            assert _proc_start_time(keeper_pid) == keeper["start_time"]
            assert cells._ppid(keeper_pid) == supervisor_pid
            assert _proc_pgid(keeper_pid) == receipt["pgid"] == leader_pid
            assert _proc_sid(keeper_pid) == receipt["sid"]
            assert not report_path.exists()
            assert not receipt.get("witnessed_members")
            if ending == "no_close_range":
                assert Path(f"/proc/{supervisor_pid}/fd/105").is_symlink()
                assert {fd.name for fd in Path(f"/proc/{keeper_pid}/fd").iterdir()} == {"3"}

            if ending == "launch_failed":
                signal.pidfd_send_signal(supervisor_fd, signal.SIGKILL)
                launch.wait(timeout=10)
                sc.assert_p1a(cell, run.run_id, [leader_pid, keeper_pid])
                assert not report_path.exists()
                return

            signal.pidfd_send_signal(supervisor_fd, signal.SIGCONT)
            report = sc.wait_report(report_path)
            assert report["pid"] == leader_pid
            if ending in ("completed", "no_close_range"):
                release_path.touch()
                _, stderr = launch.communicate(timeout=15)
                assert launch.returncode == 0, stderr
                sc.assert_p1a(cell, run.run_id, [leader_pid, keeper_pid])
                assert _proc_stat_fields(keeper_pid) is None
                assert not receipt_path.exists()
                return

            child_pid = report["child"]
            child_fd = os.pidfd_open(child_pid)
            assert _proc_pgid(child_pid) == leader_pid
            assert Path(f"/proc/{child_pid}/environ").read_bytes() == b""
            assert Path(f"/proc/{child_pid}/cwd").resolve() == Path("/")
            if ending == "witnessed_death":
                child_start = _proc_start_time(child_pid)
                assert child_start is not None
                release_path.touch()
                assert harness.wait_fault(fault_log, "sup.child_exited", timeout=15).pid == supervisor_pid
                sc.wait_proc_state(supervisor_pid, ("T", "t"))
                assert _proc_stat_fields(leader_pid) is None
                checkpoint = receipt_path.read_bytes()
                witnessed = json.loads(checkpoint)
                assert witnessed["supervisor"] == receipt["supervisor"]
                assert witnessed["group_keeper"] == keeper
                assert witnessed["pgid"] == leader_pid and witnessed["sid"] == _proc_sid(child_pid)
                assert [child_pid, child_start] in witnessed["witnessed_members"]
                assert _proc_start_time(keeper_pid) == keeper["start_time"]

                with subprocess.Popen(["/bin/sleep", "60"], process_group=0) as unrelated:
                    try:
                        assert _proc_sid(unrelated.pid) == witnessed["sid"]
                        assert _proc_pgid(unrelated.pid) == unrelated.pid != witnessed["pgid"]
                        signal.pidfd_send_signal(keeper_fd, signal.SIGKILL)
                        signal.pidfd_send_signal(supervisor_fd, signal.SIGKILL)
                        harness.wait_until(
                            lambda: (
                                all(_proc_stat_fields(pid) is None for pid in (leader_pid, supervisor_pid, keeper_pid))
                                and cells._ppid(child_pid) == launch.pid,
                                "waiting for the fixture to reap the leader, supervisor and keeper",
                            ),
                            timeout_s=10,
                        )
                        assert receipt_path.read_bytes() == checkpoint
                        assert _proc_start_time(child_pid) == child_start
                        assert _proc_pgid(child_pid) == witnessed["pgid"]
                        assert _proc_sid(child_pid) == witnessed["sid"]
                        assert harness._proc_state(child_pid) not in (None, "Z")
                        intent = cell.abort(
                            column="run", run_id=run.run_id,
                            env={
                                "AF_TEST_DISABLE": "sup_watch,guard,timer",
                                "AF_TEST_FAULT": "abort.intent_written:fail",
                            },
                        )
                        assert intent.returncode == 4, intent.stdout + intent.stderr
                        assert harness.parse_report(intent)["accepted"]
                        assert receipt_path.read_bytes() == checkpoint
                        for errno in ("EACCES", "ENOENT"):
                            pending = _with_denied_proc_paths(
                                cell, ["reconcile", "--run", run.run_id, "--timeout", "1"],
                                [f"/proc/{child_pid}/stat"], errno=errno,
                                env={"AF_TEST_DISABLE": "guard,timer"},
                            )
                            assert pending.returncode == 4, pending.stdout + pending.stderr
                            assert harness.parse_report(pending)["pending"]
                            assert receipt_path.read_bytes() == checkpoint
                            assert _proc_start_time(child_pid) == child_start
                            assert unrelated.poll() is None

                        rename_path.touch()
                        harness.wait_until(
                            lambda: (
                                Path(f"/proc/{child_pid}/comm").read_bytes() == b"af ) Caf\xe9\n",
                                "waiting for the owned group's member to change comm",
                            ),
                            timeout_s=5,
                        )
                        assert _proc_start_time(child_pid) == child_start
                        result = cell.run_af(["reconcile", "--run", run.run_id])
                        assert result.returncode == 0, result.stdout + result.stderr
                        sc.wait_p1_to_p3(
                            cell, run.run_id, [leader_pid, child_pid, keeper_pid, supervisor_pid], run.ws_path,
                        )
                        assert unrelated.poll() is None
                        assert harness._proc_state(unrelated.pid) not in (None, "T", "t", "Z")
                        assert os.waitid(
                            os.P_PID, unrelated.pid, os.WSTOPPED | os.WCONTINUED | os.WNOHANG,
                        ) is None
                        assert launch.wait(timeout=10) == 0
                    finally:
                        sc.cleanup_proc(unrelated)
                return
            if ending == "keeper_death":
                signal.pidfd_send_signal(keeper_fd, signal.SIGKILL)
                harness.wait_until(
                    lambda: (harness._proc_state(keeper_pid) in (None, "Z"), "keeper still live"),
                    timeout_s=5,
                )
                assert _proc_start_time(leader_pid) == receipt["child"]["start_time"]
                assert _proc_pgid(leader_pid) == receipt["pgid"]
                assert _proc_sid(leader_pid) == receipt["sid"]
                assert not json.loads(receipt_path.read_text(encoding="utf-8")).get("witnessed_members")
                with subprocess.Popen(["/bin/sleep", "60"], process_group=0) as unrelated:
                    try:
                        assert _proc_sid(unrelated.pid) == receipt["sid"]
                        result = cell.abort(column="run", run_id=run.run_id)
                        assert result.returncode in (0, 4), result.stdout + result.stderr
                        sc.wait_p1_to_p3(cell, run.run_id, [leader_pid, child_pid, keeper_pid], run.ws_path)
                        assert unrelated.poll() is None
                    finally:
                        unrelated.terminate()
                return
            with subprocess.Popen(["/bin/sleep", "60"], start_new_session=True) as unrelated:
                try:
                    signal.pidfd_send_signal(supervisor_fd, signal.SIGSTOP)
                    sc.wait_proc_state(supervisor_pid, ("T", "t"))
                    leader_fd = os.pidfd_open(leader_pid)
                    try:
                        signal.pidfd_send_signal(leader_fd, signal.SIGKILL)
                    finally:
                        os.close(leader_fd)
                    signal.pidfd_send_signal(supervisor_fd, signal.SIGKILL)
                    harness.wait_until(
                        lambda: (
                            _proc_stat_fields(leader_pid) is None
                            and _proc_stat_fields(supervisor_pid) is None,
                            "waiting for the fixture to reap the worker leader and supervisor",
                        ),
                        timeout_s=10,
                    )
                    assert json.loads(receipt_path.read_text(encoding="utf-8")) == receipt
                    assert harness._proc_state(keeper_pid) not in (None, "Z"), keeper
                    assert harness._proc_state(child_pid) not in (None, "Z"), report
                    assert cells._ppid(child_pid) == launch.pid
                    result = cell.abort(
                        column="run", run_id=run.run_id, env={"AF_TEST_DISABLE": "sup_watch,guard,timer"},
                    )
                    assert result.returncode == 0, result.stdout + result.stderr
                    sc.wait_p1_to_p3(cell, run.run_id, [leader_pid, child_pid, keeper_pid], run.ws_path)
                    assert unrelated.poll() is None
                    assert launch.wait(timeout=10) == 0
                finally:
                    unrelated.terminate()
        finally:
            for fd in (supervisor_fd, child_fd, keeper_fd):
                if fd is not None:
                    try:
                        signal.pidfd_send_signal(fd, signal.SIGKILL)
                    except ProcessLookupError:
                        pass
                    finally:
                        os.close(fd)
            sc.cleanup_proc(launch)


def test_healthy_guard_reported_from_record_without_proc_lock_evidence(tmp_path: Path):
    with sc.open_cell(tmp_path, grade="C") as cell:
        run = cell.start_run(origin="card:k17-guard-report")
        assert run.run_id is not None
        fault_log = cell.root_dir / "guard.log"
        spawner_start = _proc_start_time(os.getpid())
        assert spawner_start is not None
        guard = cell.popen_af(
            [
                "reconcile", "--internal-run-guard", "--run", run.run_id,
                "--internal-guard-spawner", f"{os.getpid()}:{spawner_start}",
            ],
            env={
                "AF_TEST_DISABLE": "timer",
                "AF_TEST_FAULT": "reconcile.killed:fail",
                "AF_TEST_FAULT_LOG": str(fault_log),
            },
        )
        try:
            assert harness.wait_fault(fault_log, "guard.started").pid == guard.pid
            result = _with_unreadable_proc_locks(
                cell,
                ["abort", "--run", run.run_id],
                env={"AF_TEST_DISABLE": "guard,timer", "AF_TEST_FAULT": "abort.intent_written:fail"},
                guard_pid=guard.pid,
                deny_fdinfo=True,
            )
            assert result.returncode == 4, result.stdout + result.stderr
            response = harness.parse_report(result)
            assert response["accepted"] and "guard" in response["recovery"], response

            result = _with_unreadable_proc_locks(
                cell,
                ["status", "--board", "--run", run.run_id],
                guard_pid=guard.pid,
                deny_fdinfo=True,
            )
            assert result.returncode == 0, result.stdout + result.stderr
            row = harness.parse_report(result)["runs"][0]
            assert row["cleanup"]["pending"] and "guard" in row["cleanup"]["recovery"], row
        finally:
            sc.cleanup_proc(guard)

        recover = cell.run_af(["reconcile", "--run", run.run_id])
        assert recover.returncode == 0, recover.stdout + recover.stderr


def test_setsid_child_with_cwd_in_worktree_is_found(tmp_path: Path):
    with sc.open_cell(tmp_path / "k17_2", grade="C") as cell:
        run = cell.start_run(origin="card:k17-2")
        assert run.run_id is not None and run.ws_path is not None
        rep_path = cell.root_dir / "k17-setsid-wt.json"
        wproc = cell.spawn_worker(
            run.run_id,
            ["--ignore-term", "--setsid-children", "2"],
            report_path=rep_path,
            cwd=run.ws_path,
        )
        try:
            rep = sc.wait_report(rep_path, timeout_s=30.0)
            _wait_worker_leaf_live(cell, run.run_id)
            w_pgid = _proc_pgid(rep["pid"])
            w_sid = _proc_sid(rep["pid"])
            assert len(rep["child_pids"]) == 2, rep
            for cpid in rep["child_pids"]:
                assert _proc_pgid(cpid) != w_pgid, (cpid, w_pgid)
                assert _proc_sid(cpid) != w_sid, (cpid, w_sid)

            ab = cell.abort(column="run", run_id=run.run_id)
            assert ab.returncode == 0, ab.stdout + ab.stderr
            ab_doc = json.loads(ab.stdout.splitlines()[-1])
            assert ab_doc.get("guarantee") == "best_effort", ab_doc
            sc.wait_p1_to_p3(cell, run.run_id, rep["all_pids"], run.ws_path)
        finally:
            sc.cleanup_proc(wproc)


def test_setsid_child_moved_out_is_limit(tmp_path: Path):
    with sc.open_cell(tmp_path / "k17_3", grade="C") as cell:
        run = cell.start_run(origin="card:k17-3")
        assert run.run_id is not None and run.ws_path is not None
        rep_path = cell.root_dir / "k17-moved-out.json"
        wproc = cell.spawn_worker(
            run.run_id,
            ["--ignore-term", "--chdir-child", "/tmp", "--chdir-child", "/tmp"],
            report_path=rep_path,
            cwd=run.ws_path,
        )
        escaped: list[tuple[int, int | None]] = []
        try:
            rep = sc.wait_report(rep_path, timeout_s=30.0)
            _wait_worker_leaf_live(cell, run.run_id)
            escaped = [(cpid, _proc_start_time(cpid)) for cpid in rep["child_pids"]]
            assert len(escaped) == 2 and all(st is not None for _, st in escaped), rep
            for cpid, _ in escaped:
                assert _proc_sid(cpid) != _proc_sid(rep["pid"]), rep
                assert Path(f"/proc/{cpid}/cwd").resolve(strict=True) == Path("/tmp").resolve(), rep

            ab = cell.abort(column="run", run_id=run.run_id)
            assert ab.returncode == 0, ab.stdout + ab.stderr
            ab_doc = json.loads(ab.stdout.splitlines()[-1])
            assert ab_doc.get("guarantee") == "best_effort", ab_doc

            sc.assert_p1a(cell, run.run_id, [rep["pid"], wproc.pid])
            ok_p1b, why_p1b = harness.p1b_scope_and_cwd_clear(cell.scope_root, run.run_id, run.ws_path)
            assert ok_p1b, why_p1b
            ok_p2, why_p2 = harness.p2_no_residue(
                cell.repo.common,
                cell.state_root,
                run.run_id,
                leader=cell.repo.path,
            )
            assert ok_p2, why_p2
            ok_p3, why_p3 = harness.p3_ledger_aborted(
                cell.seam_bin,
                cell.repo.path,
                cell.repo.common,
                run.run_id,
                state_root=cell.state_root,
                home=cell.home,
            )
            assert ok_p3, why_p3

            for cpid, st in escaped:
                assert _proc_start_time(cpid) == st, (cpid, st)
                assert harness._proc_state(cpid) not in (None, "Z"), (
                    f"expected escaped setsid child {cpid} to survive outside worktree"
                )

            board = cell.board(run_id=run.run_id)
            row = board["runs"][0]
            assert board["scope"]["grade"] == "C", board
            assert row["scope"]["guarantee"] == "best_effort", row
        finally:
            for cpid, st in escaped:
                _safe_kill_pid(cpid, st)
            sc.cleanup_proc(wproc)


def test_human_shell_survives(tmp_path: Path):
    with sc.open_cell(tmp_path / "k17_4", grade="C") as cell:
        run = cell.start_run(origin="card:k17-4")
        assert run.run_id is not None and run.ws_path is not None

        human = subprocess.Popen(
            ["/bin/sleep", "60"],
            cwd=str(run.ws_path),
            start_new_session=True,
            stdin=subprocess.DEVNULL,
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
        )
        rep_path = cell.root_dir / "k17-human.json"
        wproc = cell.spawn_worker(
            run.run_id,
            ["--setsid-children", "1"],
            report_path=rep_path,
            cwd=run.ws_path,
        )
        try:
            rep = sc.wait_report(rep_path, timeout_s=30.0)
            _wait_worker_leaf_live(cell, run.run_id)

            ab = cell.abort(column="run", run_id=run.run_id)
            assert ab.returncode == 0, ab.stdout + ab.stderr
            sc.assert_p1a(cell, run.run_id, rep["all_pids"])
            ok_p2, why_p2 = harness.p2_no_residue(
                cell.repo.common,
                cell.state_root,
                run.run_id,
                leader=cell.repo.path,
            )
            assert ok_p2, why_p2
            ok_p3, why_p3 = harness.p3_ledger_aborted(
                cell.seam_bin,
                cell.repo.path,
                cell.repo.common,
                run.run_id,
                state_root=cell.state_root,
                home=cell.home,
            )
            assert ok_p3, why_p3

            assert human.poll() is None
            assert harness._proc_state(human.pid) not in (None, "Z"), (
                f"unrelated human process in worktree died: pid={human.pid}"
            )
        finally:
            sc.cleanup_proc(human)
            sc.cleanup_proc(wproc)


def test_gate_and_intent_work_without_cgroup(tmp_path: Path):
    with sc.open_cell(tmp_path / "k17_5", grade="C") as cell:
        run = cell.start_run(origin="card:k17-5")
        assert run.run_id is not None and run.ws_path is not None
        assert not cell.scope_root.exists()

        rep_path = cell.root_dir / "k17-gate.json"
        wproc = cell.spawn_worker(
            run.run_id,
            ["--ignore-term", "--setsid-children", "1"],
            report_path=rep_path,
            cwd=run.ws_path,
            env={"AF_TEST_DISABLE": "sup_watch"},
        )
        try:
            rep = sc.wait_report(rep_path, timeout_s=30.0)
            _wait_worker_leaf_live(cell, run.run_id)
            len_before = len(harness.ledger_records(cell.repo.common, run.run_id))

            for att, expected in ((1, ("already_running",)), (2, ("stale_attempt",))):
                sf = cell.root_dir / f"k17-live-{att}.txt"
                res = cell.run_af(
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
                ok_p5, why_p5 = harness.p5_no_failure_record_on_refusal(
                    res.returncode,
                    res.stdout,
                    res.stderr,
                    cell.repo.common,
                    run.run_id,
                    verb="scope exec",
                    expected_ledger_len=len_before,
                    expected_codes=expected,
                    status_file=sf,
                )
                assert ok_p5, why_p5

            ab = cell.abort(
                column="run",
                run_id=run.run_id,
                env={
                    "AF_TEST_FAULT": "abort.intent_written:kill",
                    "AF_TEST_DISABLE": "guard,sup_watch,timer",
                },
            )
            assert ab.returncode != 0
            assert not cell.scope_root.exists()
            assert cell.board(run_id=run.run_id)["runs"][0]["intent_pending"] is True

            sf_intent = cell.root_dir / "k17-intent-refuse.txt"
            ref = cell.run_af(
                [
                    "scope",
                    "exec",
                    "--run",
                    run.run_id,
                    "--role",
                    "worker",
                    "--attempt",
                    "2",
                    "--stdio",
                    "pipe",
                    "--status-file",
                    str(sf_intent),
                    "--",
                    "/bin/true",
                ]
            )
            ok_ref, why_ref = harness.p5_no_failure_record_on_refusal(
                ref.returncode,
                ref.stdout,
                ref.stderr,
                cell.repo.common,
                run.run_id,
                verb="scope exec",
                expected_ledger_len=len_before,
                expected_codes=("run_not_live",),
                status_file=sf_intent,
                allow_promotion=True,
            )
            assert ok_ref, why_ref

            rec = cell.run_af(["reconcile", "--run", run.run_id])
            assert rec.returncode == 0, rec.stdout + rec.stderr
            sc.wait_p1_to_p3(cell, run.run_id, rep["all_pids"], run.ws_path)
            len_aborted = len(harness.ledger_records(cell.repo.common, run.run_id))

            w_after = cell.run_af(["work", "--run", run.run_id, "--", "/bin/true"])
            ok_wa, why_wa = harness.p5_no_failure_record_on_refusal(
                w_after.returncode,
                w_after.stdout,
                w_after.stderr,
                cell.repo.common,
                run.run_id,
                verb="work",
                expected_ledger_len=len_aborted,
                expected_codes=("run_not_live",),
            )
            assert ok_wa, why_wa
        finally:
            sc.cleanup_proc(wproc)


    with sc.open_cell(tmp_path / "k17_5_owner", grade="C") as cell:
        run = cell.start_run(origin="card:k17-5-owner")
        assert run.run_id is not None
        fault_log = cell.root_dir / "holder.log"
        holder = cell.popen_af(
            ["continue", "--run", run.run_id],
            env={"AF_TEST_FAULT": "continue.locked:hang", "AF_TEST_FAULT_LOG": str(fault_log)},
        )
        try:
            harness.wait_fault(fault_log, "continue.locked", timeout=20.0)
            sc.wait_proc_state(holder.pid, ("T", "t"))
            aborted = cell.abort(
                column="run",
                run_id=run.run_id,
                env={"AF_TEST_FAULT": "abort.intent_written:kill", "AF_TEST_DISABLE": "guard,timer"},
            )
            assert aborted.returncode != 0
            assert cell.board(run_id=run.run_id)["runs"][0]["intent_pending"]

            other_root = cell.root_dir / "caller-without-template"
            other_root.mkdir()
            rec = _with_unreadable_proc_locks(
                cell,
                ["reconcile", "--run", run.run_id],
                env={
                    "AGENT_FLOW_STATE_ROOT": str(other_root),
                    "AF_TEST_DISABLE": "guard,timer",
                    "AF_TEST_LOCK_DEADLINE_S": "1",
                },
            )
            assert rec.returncode == 0, rec.stdout + rec.stderr
            holder.wait(timeout=5)
            assert holder.returncode == -signal.SIGKILL
            sc.wait_p1_to_p3(cell, run.run_id, [holder.pid], run.ws_path)

            doc = _with_unreadable_proc_locks(cell, ["doctor"])
            assert harness.parse_report(doc)["doctor"]["scope"]["lock_evidence"] is False
        finally:
            sc.cleanup_proc(holder)


    with sc.open_cell(tmp_path / "k17_5_control", done_capable=True, grade="C") as cell:
        run = cell.start_run(origin="card:k17-5-control")
        assert run.run_id is not None and run.ws_path is not None
        sc.prepare_work_handoff(cell, run.run_id, run.ws_path)
        fault_log = cell.root_dir / "control-joined.log"
        control = cell.popen_af(
            ["continue", "--run", run.run_id],
            cwd=run.ws_path,
            env={"AF_TEST_FAULT": "verify.joined:hang", "AF_TEST_FAULT_LOG": str(fault_log)},
        )
        try:
            harness.wait_fault(fault_log, "verify.joined", timeout=30.0)
            sc.wait_proc_state(control.pid, ("T", "t"))
            run_dir = cell.repo.common / "agent-flow" / "runs" / run.run_id
            receipt = run_dir / "scope" / f"control-{control.pid}.json"
            assert receipt.is_file()
            assert not list((cell.state_root / "verify").glob(f"*/{run.run_id}"))

            aborted = cell.abort(
                column="run",
                run_id=run.run_id,
                env={"AF_TEST_FAULT": "abort.intent_written:kill", "AF_TEST_DISABLE": "guard,timer"},
            )
            assert aborted.returncode != 0
            assert (run_dir / "abort.intent").is_file()
            os.kill(control.pid, signal.SIGCONT)
            out, err = control.communicate(timeout=20)
            assert control.returncode == 2 and "run_not_live" in out + err, out + err
            assert not receipt.exists()
            assert not list((cell.state_root / "verify").glob(f"*/{run.run_id}"))
        finally:
            sc.cleanup_proc(control)


def _run_x42_grade_c(base_dir: Path, *, disable_identity: bool = False) -> None:
    with sc.open_cell(base_dir, grade="C") as cell:
        run = cell.start_run(origin="card:k17-x42")
        assert run.run_id is not None and run.ws_path is not None
        receipt_path = cell.repo.common / "agent-flow" / "runs" / run.run_id / "scope" / "worker-1.json"
        flog = cell.root_dir / "k17-x42-old.log"
        old_env = {"AF_TEST_FAULT": "sup.child_exited:hang", "AF_TEST_FAULT_LOG": str(flog)}
        if disable_identity:
            old_env["AF_TEST_DISABLE"] = "sup_identity"
        old_sup = cell.spawn_worker(
            run.run_id,
            ["--exit-after", "1"],
            cwd=run.ws_path,
            env=old_env,
        )
        keeper_fds = []
        new_sup = None

        def pin_keeper(receipt: dict, supervisor_pid: int) -> int:
            keeper = receipt["group_keeper"]
            pid = keeper["pid"]
            assert pid not in (supervisor_pid, receipt["child"]["pid"])
            fd = os.pidfd_open(pid)
            try:
                assert _proc_start_time(pid) == keeper["start_time"]
                assert _proc_pgid(pid) == receipt["pgid"] == receipt["child"]["pid"]
                assert _proc_sid(pid) == receipt["sid"]
                assert cells._ppid(pid) == supervisor_pid
                assert not select.select([fd], [], [], 0)[0]
            except BaseException:
                os.close(fd)
                raise
            keeper_fds.append(fd)
            return fd

        try:
            old_hit = harness.wait_fault(flog, "sup.child_exited", timeout=30.0)
            assert old_hit.pid == old_sup.pid
            sc.wait_proc_state(old_hit.pid, ("T", "t"))
            old_receipt = json.loads(receipt_path.read_text(encoding="utf-8"))
            old_fd = pin_keeper(old_receipt, old_sup.pid)
            assert _proc_start_time(old_receipt["child"]["pid"]) != old_receipt["child"]["start_time"]

            r_refuse = cell.run_af(
                ["scope", "exec", "--run", run.run_id, "--role", "worker", "--attempt", "1", "--", "true"],
            )
            assert r_refuse.returncode == 2, r_refuse.stdout + r_refuse.stderr
            assert "already_running:" in r_refuse.stderr.splitlines()[0], r_refuse.stderr
            assert not select.select([old_fd], [], [], 0)[0]
            assert json.loads(receipt_path.read_text(encoding="utf-8")) == old_receipt

            rep2_path = cell.root_dir / "k17-x42-new.json"
            new_sup = cell.spawn_worker(
                run.run_id,
                ["--silent", "--exit-after", "15"],
                report_path=rep2_path,
                cwd=run.ws_path,
                env={"AF_TEST_DISABLE": "gate_live_sup"},
            )
            rep2 = sc.wait_report(rep2_path, timeout_s=30.0)
            assert harness._proc_state(old_hit.pid) in ("T", "t")
            assert select.select([old_fd], [], [], 0)[0] == [old_fd]
            new_receipt = json.loads(receipt_path.read_text(encoding="utf-8"))
            new_keeper = new_receipt["group_keeper"]
            new_fd = pin_keeper(new_receipt, new_sup.pid)
            assert new_receipt["supervisor"]["pid"] == new_sup.pid
            assert new_receipt["child"]["pid"] == rep2["pid"]
            assert new_keeper != old_receipt["group_keeper"]

            os.kill(old_hit.pid, signal.SIGCONT)
            old_sup.wait(timeout=15)
            assert old_sup.returncode == 0
            if disable_identity:
                assert harness._proc_state(rep2["pid"]) in (None, "Z"), rep2
                assert select.select([new_fd], [], [], 0)[0] == [new_fd], new_keeper
            else:
                assert harness._proc_state(rep2["pid"]) not in (None, "T", "t", "Z"), rep2
                assert harness._proc_state(new_keeper["pid"]) not in (None, "T", "t", "Z"), new_keeper
                assert json.loads(receipt_path.read_text(encoding="utf-8")) == new_receipt
                assert new_sup.poll() is None
        finally:
            sc.cleanup_proc(old_sup)
            sc.cleanup_proc(new_sup)
            for fd in keeper_fds:
                try:
                    signal.pidfd_send_signal(fd, signal.SIGKILL)
                except ProcessLookupError:
                    pass
                finally:
                    os.close(fd)


def test_x42_grade_c_detects_missing_supervisor_identity(tmp_path: Path):
    _run_x42_grade_c(tmp_path, disable_identity=True)


def _run_moved_limit_row(base_dir: Path, *, column: str, case: str) -> str | None:
    with sc.open_cell(base_dir, grade="C") as cell:
        origin = f"card:k17-lim-{column}-{case}"
        run = cell.start_run(origin=origin)
        assert run.run_id is not None and run.ws_path is not None
        rep_path = cell.root_dir / "k17-lim-rep.json"
        wproc = cell.spawn_worker(
            run.run_id,
            ["--ignore-term", "--setsid-children", "3", "--nohup-child", "--chdir-child", "/tmp"],
            report_path=rep_path,
            cwd=run.ws_path,
            env={"AF_TEST_DISABLE": "sup_watch"} if case == "X08b_moved" else None,
        )
        abort_proc = None
        escaped: list[tuple[int, int | None]] = []
        try:
            rep = sc.wait_report(rep_path, timeout_s=30.0)
            _wait_worker_leaf_live(cell, run.run_id)
            escaped = [(cpid, _proc_start_time(cpid)) for cpid in rep["child_pids"]]
            assert len(escaped) == 5 and all(st is not None for _, st in escaped), rep
            outside, inside = [], []
            for pid, start_time in escaped:
                assert _proc_sid(pid) != _proc_sid(rep["pid"]), rep
                cwd = Path(f"/proc/{pid}/cwd").resolve(strict=True)
                if cwd == Path("/tmp").resolve():
                    outside.append((pid, start_time))
                else:
                    assert cwd == run.ws_path.resolve(), (pid, cwd)
                    inside.append(pid)
            assert len(outside) == 1, rep
            assert cell.grade_c_pgids(run.run_id) == {rep["pid"]}
            if case == "X08b_moved":
                fault_log = cell.root_dir / "abort-frozen.log"
                selector = ["--run", run.run_id] if column == "run" else ["--origin", origin]
                abort_proc = cell.popen_af(
                    ["abort", *selector],
                    env={
                        "AF_TEST_FAULT": "abort.frozen:hang",
                        "AF_TEST_FAULT_LOG": str(fault_log),
                        "AF_TEST_DISABLE": "guard,timer",
                    },
                )
                harness.wait_fault(fault_log, "abort.frozen", timeout=15)
                sc.wait_proc_state(rep["pid"], ("T", "t"))
            if case != "X11":
                os.kill(wproc.pid, signal.SIGKILL)
                wproc.wait(timeout=10)
            if abort_proc is None:
                result = cell.abort(column=column, run_id=run.run_id, origin=origin)
                result.check_returncode()
                stdout = result.stdout
            else:
                os.kill(abort_proc.pid, signal.SIGCONT)
                stdout, stderr = abort_proc.communicate(timeout=30)
                assert abort_proc.returncode == 0, (stdout, stderr)
            ab_doc = json.loads(stdout.splitlines()[-1])
            guarantee = ab_doc.get("guarantee")
            assert guarantee == "best_effort", ab_doc
            sc.wait_p1_to_p3(cell, run.run_id, [rep["pid"], wproc.pid, *inside], run.ws_path)
            for pid, start_time in outside:
                assert _proc_start_time(pid) == start_time
                assert harness._proc_state(pid) not in (None, "Z")
            row = cell.board(run_id=run.run_id)["runs"][0]
            assert row["scope"]["guarantee"] == "best_effort", row
            return guarantee
        finally:
            sc.cleanup_proc(abort_proc)
            for cpid, st in escaped:
                _safe_kill_pid(cpid, st)
            sc.cleanup_proc(wproc)


def _run_x14b_grade_c(base_dir: Path) -> str:
    with sc.open_cell(base_dir, hook_git_wrapper=True, grade="C") as cell:
        pid_file = cell.root_dir / "hook.pid"
        release = cell.root_dir / "release-hook"
        marker = cell.root_dir / "hook-ran-after-cancel"
        script = cell.root_dir / "hook-child.py"
        script.write_text(
            "import os, pathlib, time\n"
            f"pathlib.Path({str(pid_file)!r}).write_text(str(os.getpid()))\n"
            f"while not pathlib.Path({str(release)!r}).exists(): time.sleep(.02)\n"
            f"pathlib.Path({str(marker)!r}).touch()\n",
            encoding="utf-8",
        )
        hook_path = cell.repo.common / "hooks" / "post-checkout"
        hook_path.parent.mkdir(parents=True, exist_ok=True)
        hook_path.write_text(
            "#!/bin/sh\n"
            f'setsid "{sys.executable}" "{script}" </dev/null >/dev/null 2>&1 &\n',
            encoding="utf-8",
        )
        hook_path.chmod(0o755)
        req_id = sc.fresh_uuid()
        origin = "card:k17-x14b"
        fault_log = cell.root_dir / "starter.log"
        starter = cell.popen_af(
            [
                "start", "--composition", harness.DEFAULT_COMPOSITION, "--spec", str(cell.spec_file),
                "--request-id", req_id, "--origin", origin,
            ],
            env={"AF_TEST_FAULT": "start.worktree:hang", "AF_TEST_FAULT_LOG": str(fault_log)},
        )
        child_pid = child_start = None
        try:
            sc.wait_requested_line(starter, timeout_s=30)
            harness.wait_fault(fault_log, "start.worktree", timeout=30)
            sc.wait_proc_state(starter.pid, ("T", "t"))
            harness.wait_until(
                lambda: (pid_file.is_file() and bool(pid_file.read_text().strip()), "waiting for hook child"),
                timeout_s=10,
            )
            child_pid = int(pid_file.read_text())
            child_start = _proc_start_time(child_pid)
            assert child_start is not None
            assert not (cell.scope_root / f"start-{req_id}").exists()
            result = cell.abort(column="origin", origin=origin)
            assert result.returncode == 0, result.stdout + result.stderr
            body = harness.parse_report(result)
            assert body["tombstoned"] and body["converged"] and body["guarantee"] == "best_effort", body
            assert not marker.exists()
            assert _proc_start_time(child_pid) == child_start
            assert harness._proc_state(child_pid) not in (None, "Z")
            release.touch()
            harness.wait_until(lambda: (marker.is_file(), "hook did not survive cancellation"), timeout_s=10)
            starter.wait(timeout=15)
            assert starter.returncode != 0
            board = cell.board()
            assert not any(row.get("request_id") == req_id for row in board["runs"]), board
            request = next(row for row in board["requests"] if row["request_id"] == req_id)
            assert request["state"] == "cancelled" and request["cleanup"]["pending"] == [], request
            return body["guarantee"]
        finally:
            if child_pid is not None:
                _safe_kill_pid(child_pid, child_start)
            sc.cleanup_proc(starter)


def test_matrix_run_column_grade_c(tmp_path: Path):
    _run_grade_c_matrix(tmp_path, column="run")


def test_matrix_origin_column_grade_c(tmp_path: Path):
    _run_grade_c_matrix(tmp_path, column="origin")


def _run_grade_c_matrix(tmp_path: Path, *, column: str):
    pass_rows = [
        ("X01", lambda d: cells.run_x01(d, column=column, grade="C")),
        ("X02", lambda d: cells.run_x02(d, column=column, grade="C")),
        ("X03", lambda d: cells.run_x03(d, column=column, grade="C")),
        ("X04", lambda d: cells.run_x04(d, column=column, grade="C")),
        ("X05", lambda d: cells.run_x05_x06_x07(d, column=column, fault="reconcile.killed:kill", grade="C")),
        ("X06", lambda d: cells.run_x05_x06_x07(d, column=column, fault="reconcile.claim:kill", grade="C")),
        ("X07", lambda d: cells.run_x05_x06_x07(d, column=column, fault="reconcile.residue:kill", hold_index_lock=True, grade="C")),
        ("X08a", lambda d: cells.run_x08a(d, column=column, grade="C")),
        ("X08b", lambda d: cells.run_x08b(d, column=column, grade="C")),
        ("X12", lambda d: cells.run_x12(d, column=column, grade="C")),
        ("X13", lambda d: cells.run_x13(d, column=column, grade="C")),
        ("X15a", lambda d: cells.run_x15a(d, column=column, grade="C")),
        ("X15b", lambda d: cells.run_x15b(d, column=column, grade="C")),
        ("X16a", lambda d: cells.run_x16a(d, column=column, grade="C")),
        ("X16b", lambda d: cells.run_x16b(d, column=column, grade="C")),
        ("X17", lambda d: cells.run_x17(d, column=column, grade="C")),
        ("X18", lambda d: cells.run_x18(d, column=column, grade="C")),
        ("X19", lambda d: cells.run_x19(d, column=column, grade="C")),
        ("X23", lambda d: cells.run_x23(d, column=column, grade="C")),
        ("X24", lambda d: cells.run_x24(d, column=column, grade="C")),
        ("X27", lambda d: cells.run_x27(d, column=column, grade="C")),
        ("X27b", lambda d: cells.run_x27b(d, column=column, grade="C")),
        ("X28a", lambda d: cells.run_x28a(d, column=column, grade="C")),
        ("X28b", lambda d: cells.run_x28b(d, column=column, grade="C")),
        ("X28b_prime", lambda d: cells.run_x28b_prime(d, column=column, grade="C")),
        ("X28c", lambda d: cells.run_x28c(d, column=column, grade="C")),
        ("X28d", lambda d: cells.run_x28d(d, column=column, grade="C")),
        ("X28d_no_proc_locks", lambda d: cells.run_x28d(d, column=column, grade="C", followup=_with_unreadable_proc_locks)),
        ("X28d_records", lambda d: cells.run_x28d(
            d, column=column, grade="C", followup=partial(_with_unreadable_proc_locks, deny_fdinfo=True)
        )),
        ("X28d_vacant_no_proc_locks", lambda d: cells.run_x28d(d, column=column, grade="C", followup=_with_unreadable_proc_locks, vacate_guard=True)),
        ("X30", lambda d: cells.run_x30(d, column=column, grade="C")),
        ("X43", lambda d: cells.run_x43(d, column=column, grade="C")),
    ]

    if column == "run":
        pass_rows += [
            ("X26", lambda d: cells.run_x26(d, grade="C")),
            ("X42", _run_x42_grade_c),
            ("X47", lambda d: run_x47(d, grade="C")),
        ]
    else:
        pass_rows += [
            ("X14", lambda d: run_x14_origin(d, grade="C")),
            ("X25", lambda d: run_x25_origin(d, grade="C")),
        ]

    results: list[tuple[str, str, str | None]] = []
    for name, fn in pass_rows:
        out = fn(tmp_path / name)
        if isinstance(out, tuple) and len(out) == 2 and isinstance(out[0], bool):
            assert out[0], f"{name} failed: {out[1]}"
        elif isinstance(out, tuple) and len(out) == 3 and isinstance(out[1], bool):
            assert out[1], f"{name} failed: {out}"
        results.append((name, "통과", None))

    allowed_limits = {"X08a_moved", "X08b_moved", "X11"}
    for case in sorted(allowed_limits):
        guarantee = _run_moved_limit_row(tmp_path / case, column=column, case=case)
        results.append((case, "한계", guarantee))
    if column == "origin":
        allowed_limits.add("X14b")
        results.append(("X14b", "한계", _run_x14b_grade_c(tmp_path / "X14b")))
    for name, status, guarantee in results:
        assert status in ("통과", "한계"), (name, status)
        if status == "한계":
            assert name in allowed_limits, (name, status)
            assert guarantee == "best_effort", (name, status, guarantee)

    if column == "origin":
        return

    pins = {".agent-flow/team.yaml": "schema: 1\npolicy_envelope: {stale_lock_min_age_s: 600}\n"}
    with sc.open_cell(tmp_path / "young_index_lock", grade="C", extra_files=pins) as cell:
        run = cell.start_run(origin="card:k17-young-index")
        assert run.run_id is not None and run.ws_path is not None
        report_path = cell.root_dir / "index-worker.json"
        wproc = cell.spawn_worker(
            run.run_id,
            ["--hold-index-lock", "--exit-after", "0.5"],
            report_path=report_path,
            cwd=run.ws_path,
        )
        rep = sc.wait_report(report_path)
        wproc.wait(timeout=15)
        assert wproc.returncode == 0, wproc.communicate()
        index_lock = Path(rep["index_lock"])
        assert index_lock.is_file()
        ab = cell.abort(column="run", run_id=run.run_id, env={"AF_TEST_DISABLE": "guard,timer"})
        assert ab.returncode == 4, ab.stdout + ab.stderr
        report = json.loads(ab.stdout.splitlines()[-1])
        assert report["accepted"] and report["guarantee"] == "best_effort", report
        assert {"what": "index_lock", "why": "lock_too_young_unscoped"} in report["pending"], report
        assert index_lock.is_file()


def test_inherit_mode_group_kill_spares_supervisor_and_shell(tmp_path: Path):
    with sc.open_cell(tmp_path / "k17_7", grade="C") as cell:
        run = cell.start_run(origin="card:k17-7")
        assert run.run_id is not None and run.ws_path is not None

        shell_info_path = cell.root_dir / "k17-pty-shell.json"
        work_done_path = cell.root_dir / "k17-pty-work-done.json"
        rep_path = cell.root_dir / "k17-pty-worker.json"
        shell_script = (
            "import json, os, subprocess, sys, time\n"
            "companion = subprocess.Popen(['/bin/sleep', '60'], stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)\n"
            "info = {'shell_pid': os.getpid(), 'shell_pgid': os.getpgrp(), 'companion_pid': companion.pid}\n"
            f"with open({str(shell_info_path)!r} + '.tmp', 'w', encoding='utf-8') as f:\n"
            "    json.dump(info, f)\n"
            f"os.replace({str(shell_info_path)!r} + '.tmp', {str(shell_info_path)!r})\n"
            f"res = subprocess.run({[str(cell.seam_bin), 'work', '--run', run.run_id, '--', sys.executable, str(sc.FAKE_WORKER), '--ignore-term', '--report', str(rep_path), '--run', run.run_id, '--af-bin', str(cell.seam_bin)]!r})\n"
            f"with open({str(work_done_path)!r} + '.tmp', 'w', encoding='utf-8') as f:\n"
            "    json.dump({'rc': res.returncode}, f)\n"
            f"os.replace({str(work_done_path)!r} + '.tmp', {str(work_done_path)!r})\n"
            "time.sleep(30)\n"
        )
        shell_proc, m_fd, stop_drain, drain_t, _ = _spawn_pty_shell(
            shell_script,
            run.ws_path,
            cell.env(),
        )
        comp_pid = None
        try:
            harness.wait_until(
                lambda: (shell_info_path.is_file(), "waiting for pty shell info"),
                timeout_s=15.0,
            )
            s_info = json.loads(shell_info_path.read_text(encoding="utf-8"))
            comp_pid = int(s_info["companion_pid"])
            rep = sc.wait_report(rep_path, timeout_s=30.0)
            _wait_worker_leaf_live(cell, run.run_id)

            supervisor_pid = cells._ppid(rep["pid"])
            worker_pgid = _proc_pgid(rep["pid"])
            assert worker_pgid is not None and worker_pgid != s_info["shell_pgid"], (worker_pgid, s_info)

            ab = cell.abort(column="run", run_id=run.run_id)
            assert ab.returncode == 0, ab.stdout + ab.stderr
            ab_doc = json.loads(ab.stdout.splitlines()[-1])
            assert ab_doc.get("guarantee") == "best_effort", ab_doc

            sc.assert_p1a(cell, run.run_id, rep["all_pids"])
            ok_p2, why_p2 = harness.p2_no_residue(
                cell.repo.common,
                cell.state_root,
                run.run_id,
                leader=cell.repo.path,
            )
            lock = cell.repo.common / "agent-flow" / "runs" / run.run_id / "ledger.lock"
            assert ok_p2, {
                "reason": why_p2,
                "lock_holders": cells._proc_locks_entries_for(lock),
                "supervisor_pid": supervisor_pid,
                "worker_pid": rep["pid"],
                **s_info,
            }
            ok_p3, why_p3 = harness.p3_ledger_aborted(
                cell.seam_bin,
                cell.repo.path,
                cell.repo.common,
                run.run_id,
                state_root=cell.state_root,
                home=cell.home,
            )
            assert ok_p3, why_p3

            harness.wait_until(
                lambda: (work_done_path.is_file(), "waiting for inherit af work supervisor to finish"),
                timeout_s=15.0,
            )
            assert shell_proc.poll() is None, "PTY shell was killed by group termination"
            assert harness._proc_state(s_info["shell_pid"]) not in (None, "Z"), s_info
            assert harness._proc_state(comp_pid) not in (None, "Z"), (
                f"companion process in shell pgrp died: {comp_pid}"
            )
        finally:
            if comp_pid is not None:
                try:
                    os.kill(comp_pid, signal.SIGKILL)
                except OSError:
                    pass
            _close_pty_shell(shell_proc, m_fd, stop_drain, drain_t)


def test_tty_foreground_is_returned(tmp_path: Path):
    for mode in ("foreground", "background", "reassigned"):
        with sc.open_cell(tmp_path / f"k17_8_{mode}", grade="C") as cell_norm:
            run_norm = cell_norm.start_run(origin=f"card:k17-8-{mode}")
            assert run_norm.run_id is not None and run_norm.ws_path is not None
            obs_norm_path = cell_norm.root_dir / "k17-tty-norm.json"
            inner_path = cell_norm.root_dir / "k17-tty-inner.json"
            release_path = cell_norm.root_dir / "k17-tty-release"
            worker_norm_code = (
                "import json, os, time\n"
                "from pathlib import Path\n"
                f"out = Path({str(inner_path)!r})\n"
                "tmp = out.with_suffix('.tmp')\n"
                "tmp.write_text(json.dumps({'worker_pgid': os.getpgrp(), 'worker_fg': os.tcgetpgrp(0)}))\n"
                "tmp.replace(out)\n"
                f"if {mode == 'reassigned'}:\n"
                f"    release = Path({str(release_path)!r})\n"
                "    end = time.monotonic() + 15\n"
                "    while not release.exists() and time.monotonic() < end:\n"
                "        time.sleep(0.01)\n"
                "    assert release.exists()\n"
            )
            argv = [
                str(cell_norm.seam_bin), "work", "--run", run_norm.run_id, "--",
                sys.executable, "-c", worker_norm_code,
            ]
            shell_norm_code = (
                "import json, os, signal, subprocess, time\n"
                "from pathlib import Path\n"
                "shell_pgid = os.getpgrp()\n"
                "replacement = None\n"
                f"worker = subprocess.Popen({argv!r}, process_group={0 if mode == 'background' else None!r})\n"
                "try:\n"
                f"    if {mode == 'reassigned'}:\n"
                f"        ready = Path({str(inner_path)!r})\n"
                "        end = time.monotonic() + 15\n"
                "        while not ready.exists() and time.monotonic() < end:\n"
                "            time.sleep(0.01)\n"
                "        assert ready.exists()\n"
                "        replacement = subprocess.Popen(['/bin/sleep', '30'], process_group=0)\n"
                "        signal.signal(signal.SIGTTOU, signal.SIG_IGN)\n"
                "        os.tcsetpgrp(0, replacement.pid)\n"
                f"        Path({str(release_path)!r}).touch()\n"
                "    rc = worker.wait(timeout=20)\n"
                "    expected_fg = replacement.pid if replacement else shell_pgid\n"
                "    obs = {'rc': rc, 'shell_pgid': shell_pgid, 'fg_after': os.tcgetpgrp(0), 'expected_fg': expected_fg}\n"
                f"    out = Path({str(obs_norm_path)!r})\n"
                "    tmp = out.with_suffix('.tmp')\n"
                "    tmp.write_text(json.dumps(obs))\n"
                "    tmp.replace(out)\n"
                "finally:\n"
                "    if replacement:\n"
                "        replacement.terminate()\n"
                "        replacement.wait(timeout=5)\n"
            )
            p1, m1, s1, d1, _ = _spawn_pty_shell(shell_norm_code, run_norm.ws_path, cell_norm.env())
            try:
                harness.wait_until(lambda: (obs_norm_path.is_file(), "waiting normal tty exit"), timeout_s=30.0)
                obs_norm = json.loads(obs_norm_path.read_text(encoding="utf-8"))
                inner_norm = json.loads(inner_path.read_text(encoding="utf-8"))
                assert obs_norm["rc"] == 0, obs_norm
                assert inner_norm["worker_pgid"] != obs_norm["shell_pgid"], (inner_norm, obs_norm)
                expected_fg = obs_norm["shell_pgid"] if mode == "background" else inner_norm["worker_pgid"]
                assert inner_norm["worker_fg"] == expected_fg, (inner_norm, obs_norm)
                assert obs_norm["fg_after"] == obs_norm["expected_fg"], obs_norm
            finally:
                _close_pty_shell(p1, m1, s1, d1)

    with sc.open_cell(tmp_path / "k17_8_abort", grade="C") as cell_ab:
        run_ab = cell_ab.start_run(origin="card:k17-8-abort")
        assert run_ab.run_id is not None and run_ab.ws_path is not None

        ready_path = cell_ab.root_dir / "k17-tty-ready.json"
        obs_ab_path = cell_ab.root_dir / "k17-tty-abort.json"
        worker_ab_code = (
            "import json, os, signal, time\n"
            "signal.signal(signal.SIGTERM, signal.SIG_IGN)\n"
            f"dst = {str(ready_path)!r}\n"
            "with open(dst + '.tmp', 'w', encoding='utf-8') as f:\n"
            "    json.dump({'worker_pid': os.getpid(), 'worker_pgid': os.getpgrp(), 'worker_fg': os.tcgetpgrp(0)}, f)\n"
            "os.replace(dst + '.tmp', dst)\n"
            "time.sleep(60)\n"
        )
        shell_ab_code = (
            "import json, os, subprocess, sys\n"
            "shell_pgid = os.getpgrp()\n"
            f"res = subprocess.run({[str(cell_ab.seam_bin), 'work', '--run', run_ab.run_id, '--', sys.executable, '-c', worker_ab_code]!r})\n"
            "fg_after = os.tcgetpgrp(0)\n"
            f"with open({str(obs_ab_path)!r} + '.tmp', 'w', encoding='utf-8') as f:\n"
            "    json.dump({'rc': res.returncode, 'shell_pgid': shell_pgid, 'fg_after': fg_after}, f)\n"
            f"os.replace({str(obs_ab_path)!r} + '.tmp', {str(obs_ab_path)!r})\n"
        )
        p2, m2, s2, d2, _ = _spawn_pty_shell(shell_ab_code, run_ab.ws_path, cell_ab.env())
        try:
            harness.wait_until(lambda: (ready_path.is_file(), "waiting abort tty worker ready"), timeout_s=30.0)
            inner_ab = json.loads(ready_path.read_text(encoding="utf-8"))
            _wait_worker_leaf_live(cell_ab, run_ab.run_id)
            assert inner_ab["worker_fg"] == inner_ab["worker_pgid"], inner_ab

            ab = cell_ab.abort(column="run", run_id=run_ab.run_id)
            assert ab.returncode == 0, ab.stdout + ab.stderr
            harness.wait_until(lambda: (obs_ab_path.is_file(), "waiting abort tty shell fg_after"), timeout_s=20.0)
            obs_ab = json.loads(obs_ab_path.read_text(encoding="utf-8"))
            assert inner_ab["worker_pgid"] != obs_ab["shell_pgid"], (inner_ab, obs_ab)
            assert obs_ab["fg_after"] == obs_ab["shell_pgid"], obs_ab
        finally:
            _close_pty_shell(p2, m2, s2, d2)


def test_gate_unavailable_is_not_accepted(tmp_path: Path):
    with sc.open_cell(tmp_path / "k17_9_enforced", done_capable=True, grade="C") as cell:
        run = cell.start_run(origin="card:k17-9-enforced")
        assert run.run_id is not None and run.ws_path is not None
        sc.prepare_work_handoff(cell, run.run_id, run.ws_path)

        flog = cell.root_dir / "k17-9-fault.log"
        cont = cell.popen_af(
            ["continue", "--run", run.run_id],
            cwd=run.ws_path,
            env={"AF_TEST_FAULT": "append.checked:hang", "AF_TEST_FAULT_LOG": str(flog)},
        )
        hit_pid = None
        try:
            occ = 0
            hit = None
            while True:
                occ += 1
                hit = harness.wait_fault(flog, "append.checked", timeout=60.0, occurrence=occ)
                hit_pid = hit.pid
                sc.wait_proc_state(hit_pid, ("T", "t"))
                recs_now = harness.ledger_records(cell.repo.common, run.run_id)
                done_edge_idx = next(
                    (
                        i
                        for i, r in enumerate(recs_now)
                        if r["type"] == "edge.taken" and r["payload"].get("to_path") == "done"
                    ),
                    None,
                )
                if done_edge_idx is not None and any(
                    r["type"] == "cost.call" for r in recs_now[done_edge_idx + 1 :]
                ):
                    break
                os.kill(hit_pid, signal.SIGCONT)
                hit_pid = None

            assert not any(r.get("type") == "run.done" for r in harness.ledger_records(cell.repo.common, run.run_id))

            ab = _with_unreadable_proc_locks(
                cell,
                ["abort", "--run", run.run_id],
                env={"AF_TEST_LOCK_DEADLINE_S": "1", "AF_TEST_DISABLE": "guard,timer"},
            )
            assert ab.returncode == 3, f"expected rc=3 when commit gate unavailable: rc={ab.returncode} {ab.stdout}{ab.stderr}"
            row_before = cell.board(run_id=run.run_id)["runs"][0]
            assert row_before["intent_pending"] is False, row_before

            os.kill(hit_pid, signal.SIGCONT)
            hit_pid = None
            out_c, err_c = cont.communicate(timeout=30)
            assert cont.returncode == 0, out_c + err_c

            recs = harness.ledger_records(cell.repo.common, run.run_id)
            assert recs[-1]["type"] == "run.done", recs[-1]
            assert not any(r.get("type") == "run.aborted" for r in recs), recs

            ab_done = cell.run_af(["abort", "--run", run.run_id])
            assert ab_done.returncode == 0, ab_done.stdout + ab_done.stderr
            assert json.loads(ab_done.stdout.splitlines()[-1]) == {"already": "done"}, ab_done.stdout
        finally:
            if hit_pid is not None:
                try:
                    os.kill(hit_pid, signal.SIGCONT)
                except OSError:
                    pass
            sc.cleanup_proc(cont)

    with sc.open_cell(tmp_path / "k17_9_disabled", done_capable=True, grade="C") as cell_dis:
        run_d = cell_dis.start_run(origin="card:k17-9-disabled")
        assert run_d.run_id is not None and run_d.ws_path is not None
        sc.prepare_work_handoff(cell_dis, run_d.run_id, run_d.ws_path)

        flog_d = cell_dis.root_dir / "k17-9-dis-fault.log"
        ab_log_d = cell_dis.root_dir / "k17-9-dis-abort.log"
        cont_d = cell_dis.popen_af(
            ["continue", "--run", run_d.run_id],
            cwd=run_d.ws_path,
            env={"AF_TEST_FAULT": "append.checked:hang", "AF_TEST_FAULT_LOG": str(flog_d)},
        )
        ab_proc = None
        hit_d_pid = None
        ab_hit_pid = None
        try:
            occ_d = 0
            hit_d = None
            while True:
                occ_d += 1
                hit_d = harness.wait_fault(flog_d, "append.checked", timeout=60.0, occurrence=occ_d)
                hit_d_pid = hit_d.pid
                sc.wait_proc_state(hit_d_pid, ("T", "t"))
                recs_d_now = harness.ledger_records(cell_dis.repo.common, run_d.run_id)
                done_edge_idx_d = next(
                    (
                        i
                        for i, r in enumerate(recs_d_now)
                        if r["type"] == "edge.taken" and r["payload"].get("to_path") == "done"
                    ),
                    None,
                )
                if done_edge_idx_d is not None and any(
                    r["type"] == "cost.call" for r in recs_d_now[done_edge_idx_d + 1 :]
                ):
                    break
                os.kill(hit_d_pid, signal.SIGCONT)
                hit_d_pid = None

            assert not any(r.get("type") == "run.done" for r in harness.ledger_records(cell_dis.repo.common, run_d.run_id))

            ab_proc = cell_dis.popen_af(
                ["abort", "--run", run_d.run_id],
                env={
                    "AF_TEST_DISABLE": "commit_gate,guard,timer",
                    "AF_TEST_FAULT": "abort.intent_written:hang",
                    "AF_TEST_FAULT_LOG": str(ab_log_d),
                },
            )
            ab_hit = harness.wait_fault(ab_log_d, "abort.intent_written", timeout=30.0)
            ab_hit_pid = ab_hit.pid
            sc.wait_proc_state(ab_hit_pid, ("T", "t"))
            assert cell_dis.board(run_id=run_d.run_id)["runs"][0]["intent_pending"] is True

            os.kill(hit_d_pid, signal.SIGCONT)
            hit_d_pid = None
            out_d, err_d = cont_d.communicate(timeout=30)
            assert cont_d.returncode == 0, out_d + err_d
            recs_d = harness.ledger_records(cell_dis.repo.common, run_d.run_id)
            assert any(r.get("type") == "run.done" for r in recs_d), recs_d

            os.kill(ab_hit_pid, signal.SIGCONT)
            ab_hit_pid = None
            ab_proc.communicate(timeout=30)
        finally:
            for pid in (hit_d_pid, ab_hit_pid):
                if pid is not None:
                    try:
                        os.kill(pid, signal.SIGCONT)
                    except OSError:
                        pass
            sc.cleanup_proc(ab_proc)
            sc.cleanup_proc(cont_d)


def test_grade_c_abort_catches_sigterm_after_freeze(tmp_path: Path):
    with sc.open_cell(tmp_path / "sigterm_after_freeze", grade="C") as cell:
        run = cell.start_run(origin="card:k17-sigterm")
        assert run.run_id is not None and run.ws_path is not None

        rep_path = cell.root_dir / "worker.json"
        marker_path = cell.root_dir / "term.marker"
        w_script = (
            "import json, os, pathlib, signal, time\n"
            "def on_term(_sig, _frame):\n"
            f"    tmp = pathlib.Path({str(marker_path)!r} + '.tmp')\n"
            "    tmp.write_text('sigterm_handled', encoding='utf-8')\n"
            f"    os.replace(tmp, {str(marker_path)!r})\n"
            "    os._exit(0)\n"
            "signal.signal(signal.SIGTERM, on_term)\n"
            f"tmp = pathlib.Path({str(rep_path)!r} + '.tmp')\n"
            "tmp.write_text(json.dumps({'pid': os.getpid(), 'pgid': os.getpgrp()}), encoding='utf-8')\n"
            f"os.replace(tmp, {str(rep_path)!r})\n"
            "while True:\n"
            "    time.sleep(0.2)\n"
        )
        sup = cell.popen_af(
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
                "--",
                sys.executable,
                "-c",
                w_script,
            ],
            cwd=run.ws_path,
            env={"AF_RUN": run.run_id},
        )
        try:
            rep = sc.wait_report(rep_path, timeout_s=30.0)
            _wait_worker_leaf_live(cell, run.run_id)
            t0 = time.monotonic()
            ab = cell.abort(column="run", run_id=run.run_id)
            elapsed = time.monotonic() - t0
            assert ab.returncode == 0, ab.stdout + ab.stderr
            assert elapsed < 2.0, f"abort took {elapsed:.3f}s; SIGTERM did not wake frozen worker"
            assert marker_path.read_text(encoding="utf-8") == "sigterm_handled"
            sc.wait_p1_to_p3(cell, run.run_id, [rep["pid"], sup.pid], run.ws_path)
        finally:
            sc.cleanup_proc(sup)


def test_grade_c_abort_retires_keeper_under_host_fork_load(tmp_path: Path):
    with sc.open_cell(tmp_path / "fork_load", grade="C") as cell:
        run = cell.start_run(origin="card:k17-fork-load")
        assert run.run_id is not None and run.ws_path is not None

        stop_fork = cell.root_dir / "stop-fork"
        fork_ready = cell.root_dir / "fork-ready"
        fork_script = (
            "import os, pathlib\n"
            f"pathlib.Path({str(fork_ready)!r}).write_text('ok', encoding='utf-8')\n"
            f"stop = pathlib.Path({str(stop_fork)!r})\n"
            "while not stop.exists():\n"
            "    pid = os.fork()\n"
            "    if pid == 0:\n"
            "        os._exit(0)\n"
            "    os.waitpid(pid, 0)\n"
        )
        fork_storm = subprocess.Popen(
            [sys.executable, "-c", fork_script],
            stdin=subprocess.DEVNULL,
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
            process_group=0,
        )
        rep_path = cell.root_dir / "worker.json"
        w_script = (
            "import json, os, pathlib, time\n"
            f"tmp = pathlib.Path({str(rep_path)!r} + '.tmp')\n"
            "tmp.write_text(json.dumps({'pid': os.getpid(), 'pgid': os.getpgrp()}), encoding='utf-8')\n"
            f"os.replace(tmp, {str(rep_path)!r})\n"
            "while True:\n"
            "    time.sleep(0.2)\n"
        )
        sup = cell.popen_af(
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
                "--",
                sys.executable,
                "-c",
                w_script,
            ],
            cwd=run.ws_path,
            env={"AF_RUN": run.run_id},
        )
        try:
            harness.wait_until(
                lambda: (fork_ready.is_file(), "waiting for fork storm"), timeout_s=10.0
            )
            rep = sc.wait_report(rep_path, timeout_s=30.0)
            _wait_worker_leaf_live(cell, run.run_id)
            ab = cell.abort(column="run", run_id=run.run_id)
            assert ab.returncode == 0, ab.stdout + ab.stderr
            ab_doc = json.loads(ab.stdout.splitlines()[-1])
            assert ab_doc.get("pending", []) == [], ab_doc
            sc.wait_p1_to_p3(cell, run.run_id, [rep["pid"], sup.pid], run.ws_path)
        finally:
            stop_fork.touch()
            try:
                fork_storm.wait(timeout=5)
            except subprocess.TimeoutExpired:
                fork_storm.kill()
                fork_storm.wait(timeout=5)
            sc.cleanup_proc(sup)
