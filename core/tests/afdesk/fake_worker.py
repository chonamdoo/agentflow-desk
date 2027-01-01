"""Fake worker executable for M0 fault-injection and scope tests (SPEC/M0.md §6.2)."""

from __future__ import annotations

import argparse
import fcntl
import json
import os
from pathlib import Path
import signal
import subprocess
import sys
import time

TESTS_ROOT = Path(__file__).resolve().parent.parent
if str(TESTS_ROOT) not in sys.path:
    sys.path.insert(0, str(TESTS_ROOT))

from afdesk import harness, session_driver  # noqa: E402


def _ignore_term_signals() -> None:
    for sig in (signal.SIGTERM, signal.SIGINT, signal.SIGHUP):
        signal.signal(sig, signal.SIG_IGN)


def _nohup_preexec() -> None:
    signal.signal(signal.SIGHUP, signal.SIG_IGN)


def _spawn_detached(cmd: list[str], *, cwd: str | None = None, ignore_hup: bool = False) -> int:
    proc = subprocess.Popen(
        cmd,
        cwd=cwd,
        stdin=subprocess.DEVNULL,
        stdout=subprocess.DEVNULL,
        stderr=subprocess.DEVNULL,
        start_new_session=True,
        preexec_fn=_nohup_preexec if ignore_hup else None,
        close_fds=True,
    )
    return proc.pid


def _cleanup_children(pids: list[int]) -> None:
    for pid in pids:
        try:
            os.kill(pid, signal.SIGKILL)
        except ProcessLookupError:
            pass
        except PermissionError:
            pass
    for pid in pids:
        try:
            os.waitpid(pid, os.WNOHANG)
        except ChildProcessError:
            pass


def _git_dir(cwd: Path) -> Path:
    res = subprocess.run(
        ["git", "-C", str(cwd), "rev-parse", "--absolute-git-dir"],
        capture_output=True,
        text=True,
        check=True,
    )
    return Path(res.stdout.strip())


def _write_report(path: Path | None, payload: dict) -> None:
    if path is None:
        return
    path.parent.mkdir(parents=True, exist_ok=True)
    tmp = path.with_name(f".{path.name}.tmp-{os.getpid()}")
    tmp.write_text(json.dumps(payload), encoding="utf-8")
    os.replace(tmp, path)


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="M0 fake worker (SPEC/M0.md §6.2).")
    parser.add_argument("--ignore-term", action="store_true")
    parser.add_argument("--term-completed", type=Path)
    parser.add_argument("--setsid-children", type=int, default=0)
    parser.add_argument("--nohup-child", action="store_true")
    parser.add_argument("--chdir-child", action="append", default=[])
    parser.add_argument("--hold-index-lock", action="store_true")
    parser.add_argument("--fork-loop", action="store_true")
    parser.add_argument("--fork-log", default=None)
    parser.add_argument("--call", action="append", default=[])
    parser.add_argument("--drive", choices=("done", "first-continue"), default=None)
    parser.add_argument("--silent", action="store_true")
    parser.add_argument("--report", default=None)
    parser.add_argument("--exit-after", type=float, default=None)
    parser.add_argument("--keep-children-on-exit", action="store_true")
    parser.add_argument("--run", default=None)
    parser.add_argument("--af-bin", default=None)
    parser.add_argument("--check-req-exists", default=None)
    parser.add_argument("--call-ready-file", type=Path)
    args = parser.parse_args(argv)

    start_mono = time.monotonic()

    if args.silent:
        devnull_r = os.open(os.devnull, os.O_RDONLY)
        os.dup2(devnull_r, 0)
        os.close(devnull_r)
        devnull_w = os.open(os.devnull, os.O_WRONLY)
        os.dup2(devnull_w, 1)
        os.dup2(devnull_w, 2)
        os.close(devnull_w)

    if args.ignore_term:
        _ignore_term_signals()
    if args.term_completed is not None:
        def settle_on_term(_signum, _frame):
            signal.signal(signal.SIGTERM, signal.SIG_IGN)
            time.sleep(1.6)
            args.term_completed.touch()
            os._exit(0)

        signal.signal(signal.SIGTERM, settle_on_term)

    report_path = Path(args.report) if args.report else None
    child_pids: list[int] = []
    files_created: list[str] = []
    held_lock_fd: int | None = None
    index_lock_path: str | None = None
    exited_with_error = False

    try:
        for _ in range(args.setsid_children):
            child_pids.append(_spawn_detached(["/bin/sleep", "600"]))

        if args.nohup_child:
            child_pids.append(_spawn_detached(["/bin/sleep", "600"], ignore_hup=True))

        for cwd in args.chdir_child:
            child_pids.append(_spawn_detached(["/bin/sleep", "600"], cwd=cwd))

        if args.hold_index_lock:
            lock_file = _git_dir(Path.cwd()) / "index.lock"
            held_lock_fd = os.open(lock_file, os.O_CREAT | os.O_EXCL | os.O_WRONLY, 0o644)
            fcntl.flock(held_lock_fd, fcntl.LOCK_EX)
            os.write(held_lock_fd, f"{os.getpid()}\n".encode("ascii"))
            index_lock_path = str(lock_file)
            files_created.append(index_lock_path)

        if args.fork_log:
            files_created.append(args.fork_log)

        report: dict = {
            "pid": os.getpid(),
            "child_pids": child_pids,
            "all_pids": [os.getpid(), *child_pids],
            "files": files_created,
            "index_lock": index_lock_path,
            "runtime_dir": os.environ.get("XDG_RUNTIME_DIR"),
            "calls": [],
            "call_exit_code": None,
            "drive_result": None,
        }
        _write_report(report_path, report)

        call_env = dict(os.environ)
        if args.run and "AF_RUN" not in call_env:
            call_env["AF_RUN"] = args.run
        if args.call_ready_file:
            harness.wait_until(
                lambda: (args.call_ready_file.is_file(), "waiting for call readiness"),
                timeout_s=15.0,
            )
        for cmd in args.call:
            res = subprocess.run(
                cmd,
                shell=True,
                env=call_env,
                check=False,
                capture_output=True,
                text=True,
            )
            report["calls"].append({
                "cmd": cmd,
                "exit_code": res.returncode,
                "stdout": res.stdout,
                "stderr": res.stderr,
            })
            report["call_stdout"] = res.stdout
            report["call_stderr"] = res.stderr
            if args.check_req_exists:
                report["req_file_existed"] = Path(args.check_req_exists).is_file()
            report["call_exit_code"] = res.returncode
            _write_report(report_path, report)

        if args.drive is not None:
            drive_out = session_driver.drive_session(
                Path.cwd(),
                run_id=args.run,
                af_bin=args.af_bin,
                mode=args.drive,
                env=harness.inherited_test_env(),
            )
            report["drive_result"] = drive_out
            _write_report(report_path, report)

        deadline = (start_mono + args.exit_after) if args.exit_after is not None else None

        if args.fork_loop:
            if not args.fork_log:
                raise SystemExit("--fork-loop requires --fork-log")
            log_path = Path(args.fork_log)
            log_path.parent.mkdir(parents=True, exist_ok=True)
            log_fd = os.open(log_path, os.O_CREAT | os.O_WRONLY | os.O_APPEND, 0o644)
            try:
                while deadline is None or time.monotonic() < deadline:
                    pid = os.fork()
                    if pid == 0:
                        os._exit(0)
                    # Log immediately upon fork() return in parent so timestamp reflects
                    # actual fork completion without child scheduling skew (M0.md §6.2/P7).
                    ns = time.clock_gettime_ns(time.CLOCK_MONOTONIC)
                    os.write(log_fd, f"{pid} {ns}\n".encode("ascii"))
                    _, status = os.waitpid(pid, 0)
                    if not (os.WIFEXITED(status) and os.WEXITSTATUS(status) == 0):
                        raise RuntimeError(f"fork-loop child {pid} exited abnormally: status={status}")
                    time.sleep(0.001)
            finally:
                os.close(log_fd)
        elif deadline is not None:
            while True:
                remaining = deadline - time.monotonic()
                if remaining <= 0:
                    break
                time.sleep(min(remaining, 0.25))
        elif args.drive is None and (
            args.ignore_term
            or args.hold_index_lock
            or args.setsid_children > 0
            or args.nohup_child
            or args.chdir_child
        ):
            while True:
                time.sleep(1.0)
    except BaseException:
        exited_with_error = True
        raise
    finally:
        if held_lock_fd is not None:
            os.close(held_lock_fd)
        if child_pids and (exited_with_error or (args.exit_after is not None and not args.keep_children_on_exit)):
            _cleanup_children(child_pids)

    return 0


if __name__ == "__main__":
    raise SystemExit(main())
