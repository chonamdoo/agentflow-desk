import argparse
import fcntl
import hashlib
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

READS = {
    "web": ("app", "design", "docs"),
    "ios": ("mobile/ios", "design", "server-rs"),
    "android": ("mobile/android", "design", "docs", "server-rs"),
    "gpui": ("experiments/desk-gpui", "server-rs", "design", "tests"),
    "server": ("",),
}

LANE_SLOTS = {"rust": 2}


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


def acquire_blocking(handle, mode, reason, deadline):
    delay = deadline - time.monotonic()
    if delay <= 0:
        try:
            fcntl.flock(handle, mode | fcntl.LOCK_NB)
            return
        except BlockingIOError:
            raise TimeoutError(reason) from None

    def expire(number, frame):
        raise TimeoutError(reason)

    previous = signal.signal(signal.SIGALRM, expire)
    try:
        signal.setitimer(signal.ITIMER_REAL, delay)
        fcntl.flock(handle, mode)
    finally:
        signal.setitimer(signal.ITIMER_REAL, 0)
        signal.signal(signal.SIGALRM, previous)


def acquire_any(handles, reason, deadline):
    while True:
        for handle in handles:
            try:
                fcntl.flock(handle, fcntl.LOCK_EX | fcntl.LOCK_NB)
                return handle
            except BlockingIOError:
                continue
        delay = deadline - time.monotonic()
        if delay <= 0:
            raise TimeoutError(reason)
        time.sleep(min(delay, 0.25))


def admit(stack, folder, lane, parallel, deadline):
    prefix = folder / f"af-desk-{os.getuid()}"
    legacy = stack.enter_context(lock_file(folder / "af-heavy.lock"))
    slots = LANE_SLOTS.get(lane, 1) if parallel else 1
    names = [f"{prefix}-{lane}.lock"] + [f"{prefix}-{lane}-{n}.lock" for n in range(2, slots + 1)]
    lane_files = [stack.enter_context(lock_file(Path(name))) for name in names]
    acquire_any(lane_files, lane, deadline)
    with lock_file(Path(f"{prefix}-admission.lock")) as gate:
        acquire_blocking(gate, fcntl.LOCK_EX, "admission", deadline)
        acquire_blocking(legacy, fcntl.LOCK_SH if parallel else fcntl.LOCK_EX, "af-heavy", deadline)
        level = pressure() if parallel else None
        shared = parallel and level == 1
        if parallel and not shared:
            fcntl.flock(legacy, fcntl.LOCK_UN)
            acquire_blocking(legacy, fcntl.LOCK_EX, "af-heavy", deadline)
    return level, shared


def git(*args, feed=b""):
    try:
        done = subprocess.run(["git", "-C", str(ROOT), "--no-optional-locks", "-c", "core.quotepath=off", *args],
                              input=feed, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL)
    except OSError:
        return 127, b""
    return done.returncode, done.stdout


def covers(prefix, path):
    return not prefix or path == prefix or path.startswith(prefix + "/")


def select(files):
    return [task for task, prefixes in READS.items()
            if any(covers(prefix, path) for prefix in prefixes for path in files)]


def changed_files(base):
    code, merge_base = git("merge-base", base, "HEAD")
    if code:
        raise ValueError("cannot find the merge base of the changes")
    listed = set()
    for args in (["diff", "--no-renames", "--name-only", "-z", merge_base.decode().strip(), "--"],
                 ["ls-files", "-z", "--others", "--exclude-standard"]):
        code, out = git(*args)
        if code:
            raise ValueError("cannot list changed files")
        listed.update(name for name in out.decode(errors="surrogateescape").split("\0") if name)
    return sorted(listed)


def split(out):
    return [name for name in out.split(b"\0") if name]


def blobs(names):
    found, regular = {}, []
    for name in names:
        path = ROOT / os.fsdecode(name)
        if path.is_symlink():
            target = os.fsencode(os.readlink(path))
            found[name] = "120000", hashlib.sha1(b"blob %d\0" % len(target) + target).hexdigest().encode()
        elif path.is_file():
            regular.append(name)
    if any(b"\n" in name for name in regular):
        raise OSError("cannot hash a file name with a line break")
    code, out = git("hash-object", "--stdin-paths", feed=b"".join(name + b"\n" for name in regular))
    oids = out.split()
    if code or len(oids) != len(regular):
        raise OSError("cannot hash changed files")
    for name, oid in zip(regular, oids):
        found[name] = ("100755" if os.access(ROOT / os.fsdecode(name), os.X_OK) else "100644"), oid
    return found


def fingerprint(task, args):
    prefixes = READS.get(task)
    if prefixes is None:
        return None
    specs = [f":(top){prefix}" for prefix in prefixes]
    listings = [git("ls-tree", "-r", "-z", "HEAD", "--", *specs),
                git("diff", "--no-renames", "--name-only", "-z", "HEAD", "--", *specs),
                git("ls-files", "-z", "--others", "--exclude-standard", "--", *specs)]
    if any(code for code, _ in listings):
        return None
    tree, changed, untracked = (split(out) for _, out in listings)
    files = {}
    for entry in tree:
        meta, name = entry.split(b"\t", 1)
        mode, _, oid = meta.split(b" ")
        files[name] = mode.decode(), oid
    for name in changed + untracked:
        files.pop(name, None)
    try:
        files.update(blobs(changed + untracked))
    except OSError:
        return None
    digest = hashlib.sha256(json.dumps([task, TASKS[task][2] + list(args)]).encode())
    for name in sorted(files):
        mode, oid = files[name]
        digest.update(b"%s %s %s\0" % (mode.encode(), oid, name))
    return digest.hexdigest()


def claim(stack, folder, key, deadline):
    records = folder / f"af-desk-{os.getuid()}-passed"
    try:
        os.mkdir(records, 0o700)
    except FileExistsError:
        pass
    info = os.lstat(records)
    if not stat.S_ISDIR(info.st_mode) or info.st_uid != os.getuid() or info.st_mode & 0o077:
        raise PermissionError(f"unsafe record folder: {records}")
    record = stack.enter_context(lock_file(records / key))
    acquire_blocking(record, fcntl.LOCK_EX, "same-check", deadline)
    return record


def passed(record):
    record.seek(0)
    return record.read() == b"pass"


def mark(record):
    record.seek(0)
    record.truncate()
    record.write(b"pass")


def execute(command, cwd, env):
    watched = (signal.SIGINT, signal.SIGTERM, signal.SIGHUP, signal.SIGQUIT)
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
        process = subprocess.Popen(command, cwd=cwd, env=env, start_new_session=True, close_fds=True)
        for sig in pending:
            forward(sig, None)
        _, status, usage = os.wait4(process.pid, 0)
        process.returncode = os.waitstatus_to_exitcode(status)
        code = process.returncode
        rss = usage.ru_maxrss if sys.platform == "darwin" else usage.ru_maxrss * 1024
        return (128 - code if code < 0 else code), rss, round(usage.ru_utime + usage.ru_stime, 3)
    finally:
        for sig, handler in previous.items():
            signal.signal(sig, handler)


def report(**fields):
    print(json.dumps({"event": "af-dev-check", "timestamp": int(time.time()), **fields}),
          file=sys.stderr, flush=True)


def run(task, args, wait, parallel, folder=Path("/tmp"), force=False):
    if os.environ.get("AF_DESK_CHECK_ACTIVE"):
        raise ValueError("nested dev-check is not supported")
    lane, directory, command = TASKS[task]
    env = dict(os.environ, AF_DESK_CHECK_ACTIVE=lane)
    if lane == "rust":
        env.setdefault("CARGO_BUILD_JOBS", "6")
    start = time.monotonic()
    key = fingerprint(task, args)
    with ExitStack() as stack:
        try:
            record = claim(stack, folder, key, start + wait) if key else None
            if record and not force and passed(record):
                report(task=task, lane=lane, cached=True, exit=0, wait_s=round(time.monotonic() - start, 3))
                return 0
            level, shared = admit(stack, folder, lane, parallel, start + wait)
        except TimeoutError as exc:
            report(task=task, waiting_for=str(exc), wait_s=round(time.monotonic() - start, 3), exit=75)
            return 75
        admitted = time.monotonic()
        code, rss, cpu = execute(command + args, ROOT / directory if directory else None, env)
        if record and code == 0 and fingerprint(task, args) == key:
            mark(record)
    report(task=task, lane=lane, cached=False, shared=shared, pressure=level, exit=code,
           wait_s=round(admitted - start, 3), run_s=round(time.monotonic() - admitted, 3),
           cpu_s=cpu, max_rss_bytes=rss)
    return code


def run_changed(args, wait, force):
    files = changed_files(args[0] if args else "origin/main")
    plan = select(files)
    print(json.dumps({"event": "af-dev-check-plan", "timestamp": int(time.time()),
                      "files": len(files), "tasks": plan}), file=sys.stderr, flush=True)
    for task in plan:
        code = run(task, [], wait, False, force=force)
        if code:
            return code
    return 0


def main():
    parser = argparse.ArgumentParser(allow_abbrev=False)
    parser.add_argument("--wait", type=int, default=1800)
    parser.add_argument("--parallel", action="store_true")
    parser.add_argument("--force", action="store_true")
    parser.add_argument("command", nargs=argparse.REMAINDER, metavar="TASK", help=", ".join([*TASKS, "changed"]))
    opts = parser.parse_args()
    if not opts.command or opts.command[0] not in [*TASKS, "changed"]:
        parser.error("expected one of " + ", ".join([*TASKS, "changed"]))
    task, *args = opts.command
    if opts.wait < 0:
        parser.error("--wait must not be negative")
    if task == "changed":
        if opts.parallel or len(args) > 1:
            parser.error("changed takes at most one base ref and runs full suites without --parallel")
        try:
            return run_changed(args, opts.wait, opts.force)
        except (OSError, ValueError) as exc:
            print(f"dev-check: {exc}", file=sys.stderr)
            return 1
    flags = args[:args.index("--")] if "--" in args else args
    if opts.parallel and task in ("server", "gpui"):
        scoped = any(flag in ("--test", "--lib") or flag.startswith("--test=") for flag in flags)
        if not scoped or {"--workspace", "--all", "--all-targets"}.intersection(flags):
            parser.error("parallel Rust tests require --test or --lib without --workspace, --all or --all-targets")
    try:
        return run(task, args, opts.wait, opts.parallel, force=opts.force)
    except (OSError, ValueError) as exc:
        print(f"dev-check: {exc}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    sys.exit(main())
