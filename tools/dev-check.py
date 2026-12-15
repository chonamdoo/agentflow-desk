import argparse
import fcntl
import json
import os
from pathlib import Path
import signal
import stat
import subprocess
import sys
import time
from contextlib import ExitStack

ROOT = Path(__file__).resolve().parents[1]
TASKS = {
    "server": ("rust", "server-rs", ["cargo", "test", "--locked"]),
    "gpui": ("rust", "experiments/desk-gpui", ["cargo", "test", "--locked"]),
    "build": ("rust", None, ["cargo", "build"]),
    "android": ("client", "mobile/android", ["./gradlew", "--no-daemon", "--max-workers=4"]),
    "ios": ("client", "mobile/ios/Packages/AgentFlowKit", ["swift", "test", "--jobs", "4"]),
    "web": ("client", "app/apps/web", ["pnpm", "exec", "vitest", "run", "--maxWorkers=4"]),
}


def pressure():
    if sys.platform != "darwin":
        return None
    try:
        return int(subprocess.check_output(
            ["/usr/sbin/sysctl", "-n", "kern.memorystatus_vm_pressure_level"],
            timeout=2, stderr=subprocess.DEVNULL,
        ))
    except (OSError, ValueError, subprocess.SubprocessError):
        return None


def lock_file(path):
    fd = os.open(path, os.O_RDWR | os.O_CREAT | os.O_NOFOLLOW | os.O_NONBLOCK, 0o600)
    handle = os.fdopen(fd, "r+b", buffering=0)
    info = os.fstat(fd)
    if not stat.S_ISREG(info.st_mode) or info.st_uid != os.getuid() or info.st_nlink != 1:
        handle.close()
        raise PermissionError(f"unsafe lock file: {path}")
    return handle


def admit(stack, folder, lane, parallel, deadline):
    lane_file = stack.enter_context(lock_file(folder / f"af-desk-{os.getuid()}-{lane}.lock"))
    legacy = stack.enter_context(lock_file(folder / "af-heavy.lock"))
    reason = None
    while True:
        if reason is not None:
            delay = deadline - time.monotonic()
            if delay <= 0:
                raise TimeoutError(reason)
            time.sleep(min(delay, 0.25))
            if time.monotonic() >= deadline:
                raise TimeoutError(reason)
        try:
            fcntl.flock(lane_file, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            reason = lane
            continue
        level = pressure()
        if level not in (None, 1):
            reason = "memory"
        else:
            shared = parallel and level == 1
            mode = fcntl.LOCK_SH if shared else fcntl.LOCK_EX
            try:
                fcntl.flock(legacy, mode | fcntl.LOCK_NB)
                return level, shared
            except BlockingIOError:
                reason = "af-heavy"
        fcntl.flock(lane_file, fcntl.LOCK_UN)


def execute(command, cwd, env):
    watched = (signal.SIGINT, signal.SIGTERM, signal.SIGHUP)
    previous = {}
    pending = []
    process = None

    def forward(number, frame):
        if process is None:
            pending.append(number)
        else:
            try:
                os.killpg(process.pid, number)
            except ProcessLookupError:
                pass

    try:
        for sig in watched:
            previous[sig] = signal.signal(sig, forward)
        process = subprocess.Popen(command, cwd=cwd, env=env, start_new_session=True)
        for sig in pending:
            forward(sig, None)
        _, status, usage = os.wait4(process.pid, 0)
        process.returncode = os.waitstatus_to_exitcode(status)
        code = process.returncode
        rss = usage.ru_maxrss if sys.platform == "darwin" else usage.ru_maxrss * 1024
        return (128 - code if code < 0 else code), rss
    finally:
        for sig, handler in previous.items():
            signal.signal(sig, handler)


def report(**fields):
    print(json.dumps({"event": "af-dev-check", "timestamp": int(time.time()), **fields}),
          file=sys.stderr, flush=True)


def run(task, args, wait, parallel, folder=Path("/tmp")):
    if os.environ.get("AF_DESK_CHECK_ACTIVE"):
        raise ValueError("nested dev-check is not supported")
    lane, directory, command = TASKS[task]
    env = dict(os.environ, AF_DESK_CHECK_ACTIVE=lane)
    if lane == "rust":
        env.setdefault("CARGO_BUILD_JOBS", "6")
    start = time.monotonic()
    with ExitStack() as stack:
        try:
            level, shared = admit(stack, folder, lane, parallel, start + wait)
        except TimeoutError as exc:
            report(task=task, waiting_for=str(exc), wait_s=round(time.monotonic() - start, 3), exit=75)
            return 75
        admitted = time.monotonic()
        code, rss = execute(command + args, ROOT / directory if directory else None, env)
    report(task=task, lane=lane, shared=shared, pressure=level, exit=code,
           wait_s=round(admitted - start, 3), run_s=round(time.monotonic() - admitted, 3),
           max_rss_bytes=rss)
    return code


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--wait", type=int, default=1800)
    parser.add_argument("--parallel", action="store_true")
    parser.add_argument("task", choices=TASKS)
    parser.add_argument("args", nargs=argparse.REMAINDER)
    opts = parser.parse_args()
    if opts.wait < 0:
        parser.error("--wait must not be negative")
    try:
        return run(opts.task, opts.args, opts.wait, opts.parallel)
    except (OSError, ValueError) as exc:
        print(f"dev-check: {exc}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    sys.exit(main())
