import argparse
import fcntl
import fnmatch
import hashlib
import json
import os
from pathlib import Path
import shutil
import signal
import stat
import subprocess
import sys
import tempfile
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
    "web-shared": ("client", "app", ["pnpm", "exec", "vitest", "run", "--maxWorkers=4",
                                     "--project", "@codeden/contracts", "--project", "scripts"]),
}

GPUI_OBSERVE_SCRIPT = "tools/gallery/apply-gpui-observe.sh"
GPUI_OBSERVE_PATCH = "tools/gallery/gpui-observe.patch"

READS = {
    "web": ("app", "design", "docs"),
    "web-shared": ("app", "design", "docs"),
    "ios": ("mobile/ios", "design", "server-rs"),
    "android": ("mobile/android", "design", "docs", "server-rs"),
    "gpui": ("experiments/desk-gpui", "server-rs", "design", "tests", "skills",
             GPUI_OBSERVE_SCRIPT, GPUI_OBSERVE_PATCH),
    "server": ("",),
}

CHANGED_ARGS = {"android": ["testDebugUnitTest", ":core:agui:test", ":core:model:test", ":domain:test"]}

TOOLCHAINS = {
    "web": [["node", "--version"], ["pnpm", "--version"]],
    "web-shared": [["node", "--version"], ["pnpm", "--version"]],
    "ios": [["swift", "--version"], ["xcodebuild", "-version"]],
    "android": [["java", "-version"]],
    "gpui": [["rustc", "-vV"], ["cargo", "-V"]],
    "server": [["rustc", "-vV"], ["cargo", "-V"]],
}

VOLATILE_ENV = {"PWD", "OLDPWD", "SHLVL", "_", "COLUMNS", "LINES", "WINDOWID", "AF_DESK_CHECK_ACTIVE"}
VOLATILE_ENV_PREFIXES = ("TERM", "SSH_", "TMUX")

STATE_TASKS = ("server", "gpui")

EXTRA_FILES = {"android": ["mobile/android/local.properties"]}

TTL = 86400

RUST_SLOT_CPUS = 4
RUST_SLOT_BYTES = 10 * 2**30
SYSTEM_BYTES = 8 * 2**30

RUST_TARGETS = ("server-rs/target", "experiments/desk-gpui/target")
CARGO_TAG = b"Signature: 8a477f597d28d172789f06886806bc55"
USE_LOCK = "af-dev-check.lock"
TRASH = "af-dev-check-trash"
SWEEP_EVERY = 1800
TARGET_IDLE = 12 * 3600
TARGET_GRACE = 3600
TARGET_BUDGET = 100 * 2**30


def rust_slots(cpus, memory):
    return max(2, min(cpus // RUST_SLOT_CPUS, (memory - SYSTEM_BYTES) // RUST_SLOT_BYTES))


LANE_SLOTS = {"rust": rust_slots(os.cpu_count() or 1, os.sysconf("SC_PAGE_SIZE") * os.sysconf("SC_PHYS_PAGES"))}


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


def lock_file(path, create=True):
    flags = os.O_RDWR | os.O_NOFOLLOW | os.O_NONBLOCK | (os.O_CREAT if create else 0)
    fd = os.open(path, flags, 0o600)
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
    acquire_any(lane_files[::-1], lane, deadline)
    with lock_file(Path(f"{prefix}-admission.lock")) as gate:
        acquire_blocking(gate, fcntl.LOCK_EX, "admission", deadline)
        level = pressure() if parallel else None
        if level == 1:
            acquire_blocking(legacy, fcntl.LOCK_SH, "af-heavy", deadline)
            return level, True
        acquire_blocking(legacy, fcntl.LOCK_EX, "af-heavy", deadline)
        if level is not None:
            acquire_blocking(legacy, fcntl.LOCK_SH, "af-heavy", deadline)
        return level, False


def git(*args, feed=b""):
    try:
        done = subprocess.run(["git", "-C", str(ROOT), "--no-optional-locks", "-c", "core.quotepath=off",
                               "-c", "core.fileMode=true", *args],
                              input=feed, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL)
    except OSError:
        return 127, b""
    return done.returncode, done.stdout


def git_path(root, *args):
    code, out = git("-C", str(root), "rev-parse", "--path-format=absolute", *args)
    return None if code else Path(os.path.realpath(os.fsdecode(out.rstrip(b"\n"))))


def stamp(handle):
    handle.seek(0)
    handle.write(b"%d" % time.time())


def hold_targets(stack, deadline):
    folder = git_path(ROOT, "--git-dir")
    if folder is None:
        return
    try:
        handle = stack.enter_context(lock_file(folder / USE_LOCK))
    except OSError:
        return
    acquire_blocking(handle, fcntl.LOCK_SH, "build-folder", deadline)
    stamp(handle)
    stack.callback(stamp, handle)


def linked_git_dir(root, common):
    folder = git_path(root, "--git-dir")
    if folder is None or folder.parent != common / "worktrees" or (folder / "locked").exists():
        return None
    owner = os.fsdecode((folder / "gitdir").read_bytes().rstrip(b"\n"))
    return folder if os.path.realpath(owner) == os.path.realpath(root / ".git") else None


def linked_worktrees(common):
    code, out = git("worktree", "list", "--porcelain", "-z")
    paths = [Path(os.fsdecode(block.split(b"\0")[0][len(b"worktree "):]))
             for block in ([] if code else out.split(b"\0\0")) if block]
    return [path for path in paths if path.is_dir() and linked_git_dir(path, common)]


def cargo_target(root, name):
    target = Path(os.path.realpath(root)) / name
    if os.path.realpath(target) != str(target) or not target.is_dir():
        return None
    try:
        tagged = (target / "CACHEDIR.TAG").read_bytes().startswith(CARGO_TAG)
    except FileNotFoundError:
        return None
    code, kept = git("-C", str(root), "ls-files", "--cached", "--others", "--exclude-standard", "--", name)
    return target if tagged and not code and not kept else None


def newest_folder(folder, depth=4):
    newest = os.stat(folder).st_mtime
    if depth:
        for entry in os.scandir(folder):
            if entry.is_dir(follow_symlinks=False):
                newest = max(newest, newest_folder(entry.path, depth - 1))
    return newest


def last_use(folder, target):
    try:
        stamped = int((folder / USE_LOCK).read_bytes() or 0)
    except FileNotFoundError:
        stamped = 0
    return max(stamped, newest_folder(target))


def disk_bytes(targets):
    if not targets:
        return {}
    done = subprocess.run(["du", "-sk", "--", *map(str, targets)], stdout=subprocess.PIPE, stderr=subprocess.DEVNULL)
    rows = (line.split(b"\t", 1) for line in done.stdout.splitlines())
    return {Path(os.fsdecode(path)): int(size) * 1024 for size, path in rows}


def running_paths():
    done = subprocess.run(["lsof", "-nP", "-a", "-u", str(os.getuid()), "-d", "cwd,txt", "-F0pcfn"],
                          stdout=subprocess.PIPE, stderr=subprocess.DEVNULL)
    builds, programs, seen = [], [], False
    command = kind = b""
    for field in done.stdout.split(b"\0"):
        field = field.lstrip(b"\n")
        tag, value = field[:1], field[1:]
        if tag == b"p":
            seen = seen or value == str(os.getpid()).encode()
        elif tag == b"c":
            command = value
        elif tag == b"f":
            kind = value
        elif tag == b"n" and kind == b"txt":
            programs.append(os.fsdecode(value))
        elif tag == b"n" and command.startswith((b"cargo", b"rustc")):
            builds.append(os.fsdecode(value))
    if not seen:
        raise OSError("lsof did not list this process")
    return builds, programs


def cargo_idle(stack, target):
    for path in target.glob("*/.cargo-lock"):
        try:
            fcntl.flock(stack.enter_context(lock_file(path, create=False)), fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            return False
    return True


def discard(root, name, common, running, idle):
    with ExitStack() as stack:
        folder = linked_git_dir(root, common)
        if folder is None:
            return False
        try:
            fcntl.flock(stack.enter_context(lock_file(folder / USE_LOCK)), fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            return False
        target = cargo_target(root, name)
        if target is None or time.time() - last_use(folder, target) <= idle:
            return False
        builds, programs = running
        if (any(covers(os.path.realpath(root), path) for path in builds)
                or any(covers(str(target), path) for path in programs) or not cargo_idle(stack, target)):
            return False
        (folder / TRASH).mkdir(exist_ok=True)
        os.rename(target, folder / TRASH / str(time.time_ns()))
        return True


def sweep_report(**fields):
    print(json.dumps({"event": "af-dev-check-sweep", "timestamp": int(time.time()), **fields}), flush=True)


def attempt(path, action, *args):
    try:
        return action(*args)
    except (OSError, ValueError) as exc:
        sweep_report(skipped=str(path), error=str(exc))
        return None


def sweep():
    common = git_path(ROOT, "--git-common-dir")
    if common is None:
        return
    with lock_file(common / "af-dev-check-sweep.lock") as gate:
        try:
            fcntl.flock(gate, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            return
        now = time.time()
        gate.seek(0)
        if now - float(gate.read() or 0) < SWEEP_EVERY:
            return
        stamp(gate)
        roots = linked_worktrees(common)
        targets = {}
        for root in roots:
            for name in RUST_TARGETS:
                target = attempt(root / name, cargo_target, root, name)
                used = target and attempt(target, last_use, linked_git_dir(root, common) or common, target)
                if used is not None:
                    targets[target] = used, root, name
        sizes = disk_bytes(targets)
        total, freed, running = sum(sizes.values()), 0, None
        for target, (used, root, name) in sorted(targets.items(), key=lambda item: item[1][0]):
            idle = TARGET_GRACE if total > TARGET_BUDGET else TARGET_IDLE
            if now - used <= idle:
                continue
            running = running or running_paths()
            if attempt(target, discard, root, name, common, running, idle):
                total -= sizes.get(target, 0)
                freed += sizes.get(target, 0)
        for root in roots:
            trash = (linked_git_dir(root, common) or common) / TRASH
            if trash.is_dir():
                attempt(trash, shutil.rmtree, trash)
        if freed:
            sweep_report(freed_bytes=freed, kept_bytes=total)


def start_sweep():
    common = git_path(ROOT, "--git-common-dir")
    if common is None:
        return
    try:
        with open(common / "af-dev-check-sweep.log", "ab") as log:
            subprocess.Popen([sys.executable, str(ROOT / "tools" / "dev-check.py"), "sweep"], cwd=common,
                             stdin=subprocess.DEVNULL, stdout=log, stderr=log, start_new_session=True)
    except OSError as exc:
        print(f"dev-check: build folder sweep not started: {exc}", file=sys.stderr)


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
        elif os.path.lexists(path):
            raise OSError(f"cannot fingerprint a special file: {path}")
    if any(b"\n" in name for name in regular):
        raise OSError("cannot hash a file name with a line break")
    code, out = git("hash-object", "--stdin-paths", feed=b"".join(name + b"\n" for name in regular))
    oids = out.split()
    if code or len(oids) != len(regular):
        raise OSError("cannot hash changed files")
    for name, oid in zip(regular, oids):
        found[name] = ("100755" if os.access(ROOT / os.fsdecode(name), os.X_OK) else "100644"), oid
    return found


def cacheable(task, args):
    if task not in READS:
        return False
    if task == "android":
        names = [arg for arg in args if not arg.startswith("-")]
        return bool(names) and len(names) == len(args) and all(
            name.rsplit(":", 1)[-1].startswith("test") for name in names)
    if task in ("server", "gpui"):
        return "--no-run" not in args
    return True


def toolchain(task):
    directory = ROOT / TASKS[task][1] if TASKS[task][1] else ROOT
    found = []
    for command in TOOLCHAINS.get(task, []):
        try:
            done = subprocess.run(command, cwd=directory, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
                                  stdin=subprocess.DEVNULL, timeout=30)
            found.append(done.stdout.decode(errors="replace"))
        except (OSError, subprocess.SubprocessError) as exc:
            found.append(type(exc).__name__)
    return found


def content(path):
    try:
        return hashlib.sha256(Path(path).read_bytes()).hexdigest()
    except OSError as exc:
        return type(exc).__name__


def shape(path):
    try:
        info = os.stat(path)
        return [info.st_size, info.st_mtime_ns]
    except OSError as exc:
        return type(exc).__name__


def state_root():
    explicit = os.environ.get("AGENT_FLOW_STATE_ROOT")
    if explicit:
        return Path(explicit)
    for base, tail in ((os.environ.get("XDG_STATE_HOME", "").strip(), ("agent-flow",)),
                       (os.environ.get("HOME", "").strip(), (".local", "state", "agent-flow"))):
        if base and os.path.isabs(base):
            return Path(base, *tail)
    return None


def state_inputs():
    root = state_root()
    if root is None:
        return None
    lock = root / "tools.lock.json"
    try:
        data = lock.read_bytes()
    except OSError as exc:
        return [str(lock), type(exc).__name__]
    found = [str(lock), hashlib.sha256(data).hexdigest()]
    try:
        binary = json.loads(data)["af"]["path"]
    except (ValueError, TypeError, KeyError):
        return found
    if isinstance(binary, str):
        found.append([binary, shape(binary)])
    return found


def binary_path(folder, value):
    if os.sep not in value and not (os.altsep and os.altsep in value):
        found = shutil.which(value)
        if found:
            return Path(found)
    return folder / value


def surroundings(task):
    variables = sorted((name, value) for name, value in os.environ.items()
                       if name not in VOLATILE_ENV and not name.startswith(VOLATILE_ENV_PREFIXES))
    folder = ROOT / TASKS[task][1] if TASKS[task][1] else ROOT
    binaries = [[name, shape(binary_path(folder, value))]
                for name, value in variables if name.endswith("_BIN") and value]
    folders = [ROOT, *[parent for parent in reversed(folder.parents) if ROOT in parent.parents], folder]
    env_files = [[str(path), content(path)]
                 for directory in dict.fromkeys(folders) for path in sorted(directory.glob(".env*"))]
    extra = [[name, content(ROOT / name)] for name in EXTRA_FILES.get(task, [])]
    state = state_inputs() if task in STATE_TASKS else None
    return [variables, binaries, env_files, extra, state]


def gpui_observe_required(task, args):
    if task != "gpui" or sys.platform != "darwin":
        return False
    flags = iter(args[:args.index("--")] if "--" in args else args)
    packages, excluded, named_tests = [], [], []
    workspace = all_tests = other_targets = False
    for flag in flags:
        if flag in ("-h", "--help", "-V", "--version"):
            return False
        if flag in ("--workspace", "--all"):
            workspace = True
        elif flag in ("-p", "--package"):
            packages.append(next(flags, ""))
        elif flag.startswith(("--package=", "-p")) and len(flag) > 2:
            packages.append(flag.split("=", 1)[1] if "=" in flag else flag[2:])
        elif flag == "--exclude":
            excluded.append(next(flags, ""))
        elif flag.startswith("--exclude="):
            excluded.append(flag.split("=", 1)[1])
        elif flag in ("--all-targets", "--tests"):
            all_tests = True
        elif flag == "--test":
            named_tests.append(next(flags, ""))
        elif flag.startswith("--test="):
            named_tests.append(flag.split("=", 1)[1])
        elif flag in ("--bin", "--example", "--bench"):
            other_targets = True
            next(flags, None)
        elif flag in ("--lib", "--bins", "--examples", "--benches", "--doc") or flag.startswith(
            ("--bin=", "--example=", "--bench=")
        ):
            other_targets = True

    def match_pkg(spec):
        return fnmatch.fnmatchcase("desk-gpui", spec.split("@", 1)[0].split(":", 1)[0])

    if any(match_pkg(spec) for spec in excluded) or (
        packages and not workspace and not any(match_pkg(spec) for spec in packages)
    ):
        return False
    if all_tests or not (named_tests or other_targets):
        return True
    return any(fnmatch.fnmatchcase("settings_pane_layout", name) for name in named_tests)


def gpui_observe_inputs():
    script = ROOT / GPUI_OBSERVE_SCRIPT
    patch = ROOT / (os.environ.get("GPUI_OBSERVE_PATCH") or GPUI_OBSERVE_PATCH)
    lock = os.environ.get("GPUI_OBSERVE_LOCK")
    inputs = [[str(script), content(script)], [str(patch), content(patch)]]
    if lock:
        inputs.append([str(ROOT / lock), content(ROOT / lock)])
    return inputs


def gpui_observe_args(stack, env):
    script = ROOT / GPUI_OBSERVE_SCRIPT
    dest = Path(stack.enter_context(tempfile.TemporaryDirectory(prefix="af-gpui-observe-"))).resolve() / "gpui-observe"
    done = subprocess.run(["sh", str(script), str(dest)], cwd=ROOT, env=env,
                          stdout=subprocess.PIPE, stderr=subprocess.PIPE, stdin=subprocess.DEVNULL, text=True)
    if done.returncode != 0 or not (dest / "Cargo.toml").is_file():
        detail = (done.stderr or done.stdout).strip()
        raise ValueError(f"gpui-observe setup failed: {detail or f'exit {done.returncode}'}")
    return ["--features", "desk-gpui/gallery-observe", "--config", f"paths=[{json.dumps(str(dest))}]"]


def fingerprint(task, args, tools=None):
    if not cacheable(task, args):
        return None
    prefixes = READS[task]
    specs = [f":(top){prefix}" for prefix in prefixes]
    listings = [git("rev-parse", "--verify", "-q", "HEAD"),
                git("ls-files", "-z", "-s"),
                git("ls-files", "-z", "-v"),
                git("ls-tree", "-r", "-z", "HEAD", "--", *specs),
                git("diff", "--no-renames", "--name-only", "-z", "HEAD", "--", *specs),
                git("ls-files", "-z", "--others", "--exclude-standard", "--", *specs)]
    if any(code for code, _ in listings):
        return None
    head, index, tags, tree, changed, untracked = (out for _, out in listings)
    if any(entry[:1].islower() or entry[:1] == b"S" for entry in split(tags)):
        return None
    files = {}
    for entry in split(tree):
        meta, name = entry.split(b"\t", 1)
        mode, _, oid = meta.split(b" ")
        files[name] = mode.decode(), oid
    changed, untracked = split(changed), split(untracked)
    for name in changed + untracked:
        files.pop(name, None)
    try:
        files.update(blobs(changed + untracked))
    except OSError:
        return None
    observe = gpui_observe_inputs() if gpui_observe_required(task, args) else None
    material = [task, TASKS[task][2] + list(args), toolchain(task) if tools is None else tools,
                surroundings(task), head.decode().strip(), hashlib.sha256(index).hexdigest()]
    if observe is not None:
        material.append(observe)
    digest = hashlib.sha256(json.dumps(material).encode())
    for name in sorted(files):
        mode, oid = files[name]
        digest.update(b"%s %s %s\0" % (mode.encode(), oid, name))
    return digest.hexdigest()


def prune(records):
    limit = time.time() - 2 * TTL
    for entry in os.scandir(records):
        try:
            info = entry.stat(follow_symlinks=False)
            if not stat.S_ISREG(info.st_mode) or info.st_uid != os.getuid() or info.st_mtime >= limit:
                continue
            with lock_file(Path(entry.path), create=False) as handle:
                fcntl.flock(handle, fcntl.LOCK_EX | fcntl.LOCK_NB)
                held = os.fstat(handle.fileno())
                live = os.lstat(entry.path)
                if held.st_mtime < limit and (held.st_dev, held.st_ino) == (live.st_dev, live.st_ino):
                    os.unlink(entry.path)
        except OSError:
            continue


def live(path, handle):
    try:
        held, current = os.fstat(handle.fileno()), os.lstat(path)
    except OSError:
        return False
    return (held.st_dev, held.st_ino) == (current.st_dev, current.st_ino)


def claim(stack, folder, key, deadline):
    records = folder / f"af-desk-{os.getuid()}-passed"
    try:
        try:
            os.mkdir(records, 0o700)
        except FileExistsError:
            pass
        info = os.lstat(records)
        if not stat.S_ISDIR(info.st_mode) or info.st_uid != os.getuid() or info.st_mode & 0o077:
            return None
        prune(records)
    except OSError:
        return None
    while True:
        held = ExitStack()
        try:
            try:
                record = held.enter_context(lock_file(records / key))
            except OSError:
                held.close()
                return None
            acquire_blocking(record, fcntl.LOCK_EX, "same-check", deadline)
            if live(records / key, record):
                stack.enter_context(held)
                return record
        except BaseException:
            held.close()
            raise
        held.close()
        if time.monotonic() >= deadline:
            raise TimeoutError("same-check")


def reserve(stack, folder, task, args, tools, deadline):
    key = fingerprint(task, args, tools)
    while key:
        held = ExitStack()
        try:
            record = claim(held, folder, key, deadline)
        except BaseException:
            held.close()
            raise
        fresh = fingerprint(task, args, tools)
        if record is not None and fresh == key:
            stack.enter_context(held)
            return record, key
        held.close()
        if record is None:
            return None, None
        key = fresh
    return None, None


def passed(record):
    record.seek(0)
    fields = record.read().split()
    try:
        return len(fields) == 2 and fields[0] == b"pass" and time.time() - int(fields[1]) < TTL
    except ValueError:
        return False


def mark(record):
    record.seek(0)
    record.truncate()
    record.write(b"pass %d" % int(time.time()))


def clear(record):
    record.seek(0)
    record.truncate()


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


def run(task, args, wait, parallel, folder=Path("/tmp"), force=False, spent=None):
    if os.environ.get("AF_DESK_CHECK_ACTIVE"):
        raise ValueError("nested dev-check is not supported")
    lane, directory, command = TASKS[task]
    env = dict(os.environ, AF_DESK_CHECK_ACTIVE=lane)
    if lane == "rust":
        env.setdefault("CARGO_BUILD_JOBS", "6")
        env.pop("CARGO_INCREMENTAL", None)
    start = time.monotonic()
    tools = toolchain(task) if cacheable(task, args) else None
    with ExitStack() as stack:
        try:
            record, key = reserve(stack, folder, task, args, tools, start + wait)
            if record and force:
                clear(record)
            elif record and passed(record):
                waited = round(time.monotonic() - start, 3)
                if spent is not None:
                    spent.append(waited)
                report(task=task, lane=lane, cached=True, exit=0, wait_s=waited)
                return 0
            if lane == "rust":
                hold_targets(stack, start + wait)
            level, shared = admit(stack, folder, lane, parallel, start + wait)
        except TimeoutError as exc:
            report(task=task, waiting_for=str(exc), wait_s=round(time.monotonic() - start, 3), exit=75)
            return 75
        admitted = time.monotonic()
        if spent is not None:
            spent.append(admitted - start)
        if record and fingerprint(task, args, tools) != key:
            record = None
        extra = gpui_observe_args(stack, env) if gpui_observe_required(task, args) else []
        code, rss, cpu = execute(command + extra + args, ROOT / directory if directory else None, env)
        if record and code == 0 and fingerprint(task, args, tools) == key:
            mark(record)
    report(task=task, lane=lane, cached=False, shared=shared, pressure=level, exit=code,
           wait_s=round(admitted - start, 3), run_s=round(time.monotonic() - admitted, 3),
           cpu_s=cpu, max_rss_bytes=rss)
    if lane == "rust":
        start_sweep()
    return code


def run_changed(args, wait, force):
    files = changed_files(args[0] if args else "origin/main")
    plan = select(files)
    print(json.dumps({"event": "af-dev-check-plan", "timestamp": int(time.time()),
                      "files": len(files), "tasks": plan}), file=sys.stderr, flush=True)
    spent = []
    for task in plan:
        code = run(task, CHANGED_ARGS.get(task, []), max(0, wait - sum(spent)), False, force=force, spent=spent)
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
    if opts.command == ["sweep"]:
        sweep()
        return 0
    if not opts.command or opts.command[0] not in [*TASKS, "changed"]:
        parser.error("expected one of " + ", ".join([*TASKS, "changed"]))
    task, *args = opts.command
    if opts.wait < 0:
        parser.error("--wait must not be negative")
    if task == "changed":
        if opts.parallel or len(args) > 1:
            parser.error("changed takes at most one base ref and runs full suites without --parallel")
        if args and args[0].startswith("-"):
            parser.error("put options before changed; the base ref must not start with -")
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
