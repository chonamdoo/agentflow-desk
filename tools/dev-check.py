import argparse
import fcntl
import fnmatch
import hashlib
import json
import os
import re
from pathlib import Path
import shutil
import signal
import stat
import subprocess
import sys
import tempfile
import time
import tomllib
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

VOLATILE_ENV = {"PWD", "OLDPWD", "SHLVL", "_", "COLUMNS", "LINES", "WINDOWID", "AF_DESK_CHECK_ACTIVE",
                "CARGO_INCREMENTAL"}
VOLATILE_ENV_PREFIXES = ("TERM", "SSH_", "TMUX")

STATE_TASKS = ("server", "gpui")

EXTRA_FILES = {"android": ["mobile/android/local.properties"]}

TTL = 86400

RUST_SLOT_CPUS = 4
RUST_SLOT_BYTES = 10 * 2**30
SYSTEM_BYTES = 8 * 2**30

GALLERY_TARGET = "experiments/desk-gpui/target/gallery"
RUST_TARGETS = ("server-rs/target", "experiments/desk-gpui/target",
                f"{GALLERY_TARGET}/observe-target", f"{GALLERY_TARGET}/base-observe-target")
CACHE_FOLDERS = ("incremental", "deps")
SWEEP_EVERY = 1800
CACHE_IDLE = 12 * 3600
CACHE_GRACE = 3600
CACHE_BUDGET = 100 * 2**30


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


def lock_file(path, create=True, folder=None):
    flags = os.O_RDWR | os.O_NOFOLLOW | os.O_NONBLOCK | (os.O_CREAT if create else 0)
    fd = os.open(path, flags, 0o600, dir_fd=folder)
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


def linked_worktrees():
    code, out = git("worktree", "list", "--porcelain", "-z")
    blocks = [] if code else [block.split(b"\0") for block in out.split(b"\0\0") if block]
    return [Path(os.fsdecode(fields[0].removeprefix(b"worktree "))) for fields in blocks[1:]
            if not any(field.split(b" ")[0] == b"locked" for field in fields)]


def cache_profiles(root):
    root = Path(os.path.realpath(root))
    folders = [root / name / profile for name in RUST_TARGETS for profile in ("debug", "release")]
    return [folder for folder in folders
            if os.path.realpath(folder) == str(folder) and (folder / ".cargo-lock").is_file()]


def caches(profile):
    return [profile / name for name in CACHE_FOLDERS if (profile / name).is_dir()]


def last_use(profile):
    return max(path.stat().st_mtime for path in [profile, *caches(profile)])


def disk_bytes(folders):
    if not folders:
        return 0
    done = subprocess.run(["du", "-sk", "--", *map(str, folders)], stdout=subprocess.PIPE, stderr=subprocess.DEVNULL)
    return sum(int(line.split(b"\t")[0]) for line in done.stdout.splitlines()) * 1024


def in_use(root):
    opened = subprocess.run(["lsof", "-nP", "-a", "-u", str(os.getuid()), "-d", "cwd,txt", "-Fpn"],
                            stdout=subprocess.PIPE, stderr=subprocess.DEVNULL).stdout
    commands = subprocess.run(["ps", "-axww", "-o", "command="], stdout=subprocess.PIPE).stdout
    if b"p%d" % os.getpid() not in opened.splitlines() or not commands:
        raise OSError("lsof or ps did not list the running processes")
    names = "|".join(re.escape(name) for name in {str(root), os.path.realpath(root)})
    return re.search(rf"(?:{names})(?![\w.-])", os.fsdecode(opened + commands)) is not None


def clean_profile(root, profile, idle):
    with ExitStack() as stack:
        folder = os.open(profile, os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW)
        stack.callback(os.close, folder)
        handle = stack.enter_context(lock_file(".cargo-lock", create=False, folder=folder))
        try:
            fcntl.flock(handle, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            return False
        if root not in linked_worktrees() or time.time() - last_use(profile) <= idle or in_use(root):
            return False
        if profile not in cache_profiles(root) or not os.path.samestat(os.fstat(folder), profile.stat()):
            return False
        for cache in caches(profile):
            shutil.rmtree(cache.name, dir_fd=folder)
        return True


def sweep(automatic=False):
    for name in [name for name in os.environ if name.startswith("GIT_")]:
        del os.environ[name]
    code, out = git("rev-parse", "--path-format=absolute", "--git-common-dir")
    if code:
        raise ValueError("sweep needs a Git repository")
    with lock_file(Path(os.fsdecode(out.rstrip(b"\n"))) / "af-dev-check-sweep.log") as log:
        def note(**fields):
            line = json.dumps({"event": "af-dev-check-sweep", "timestamp": int(time.time()), **fields})
            log.write(line.encode() + b"\n")
            if not automatic:
                print(line, flush=True)

        try:
            fcntl.flock(log, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            print("dev-check: another sweep is running", file=sys.stderr)
            return
        last = os.fstat(log.fileno())
        if automatic and last.st_size and time.time() - last.st_mtime < SWEEP_EVERY:
            return
        log.truncate(0)
        found, cleaned = [], []
        for root in linked_worktrees():
            try:
                found += [(last_use(profile), root, profile, disk_bytes(caches(profile)))
                          for profile in cache_profiles(root)]
            except OSError as exc:
                note(skipped=str(root), error=str(exc))
        total = sum(size for *_, size in found)
        for used, root, profile, size in sorted(found):
            idle = CACHE_GRACE if total > CACHE_BUDGET else CACHE_IDLE
            if not size or time.time() - used <= idle:
                continue
            try:
                if clean_profile(root, profile, idle):
                    cleaned.append(str(profile))
                    total -= size
            except OSError as exc:
                note(skipped=str(profile), error=str(exc))
        note(cleaned=cleaned, kept_bytes=total)


def start_sweep():
    try:
        for profile in cache_profiles(ROOT):
            os.utime(profile)
        subprocess.Popen([sys.executable, str(ROOT / "tools/dev-check.py"), "sweep", "--automatic"], cwd="/",
                         stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
                         start_new_session=True)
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


def package_name(spec):
    if "://" not in spec:
        return spec.split("@", 1)[0].split(":", 1)[0]
    url, _, fragment = spec.partition("#")
    return re.split("[@:]", fragment)[0] if fragment[:1].isalpha() else url.split("?", 1)[0].rstrip("/").rsplit("/", 1)[-1]


def manifest_package(path):
    try:
        return tomllib.loads(path.read_text()).get("package", {}).get("name")
    except (OSError, ValueError):
        return None


def selects_package(name, args, folder):
    flags = iter(args[:args.index("--")] if "--" in args else args)
    packages, excluded = [], []
    workspace, manifest = False, None
    for flag in flags:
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
        elif flag == "--manifest-path":
            manifest = next(flags, "")
        elif flag.startswith("--manifest-path="):
            manifest = flag.split("=", 1)[1]
    if manifest and not packages and not workspace:
        packages = [found for found in [manifest_package(ROOT / folder / manifest)] if found]

    def matches(spec):
        return fnmatch.fnmatchcase(name, package_name(spec))

    return not any(map(matches, excluded)) and (workspace or not packages or any(map(matches, packages)))


def server_test_features(task, args):
    if task != "server" or not selects_package("af-desk-server", args, TASKS[task][1]):
        return []
    return ["--features", "af-desk-server/test-support"]


def gpui_observe_required(task, args):
    if task != "gpui" or sys.platform != "darwin" or not selects_package("desk-gpui", args, TASKS[task][1]):
        return False
    flags = iter(args[:args.index("--")] if "--" in args else args)
    named_tests = []
    all_tests = other_targets = False
    for flag in flags:
        if flag in ("-h", "--help", "-V", "--version"):
            return False
        if flag in ("-p", "--package", "--exclude", "--manifest-path"):
            next(flags, None)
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
            level, shared = admit(stack, folder, lane, parallel, start + wait)
        except TimeoutError as exc:
            report(task=task, waiting_for=str(exc), wait_s=round(time.monotonic() - start, 3), exit=75)
            return 75
        admitted = time.monotonic()
        if spent is not None:
            spent.append(admitted - start)
        if record and fingerprint(task, args, tools) != key:
            record = None
        extra = gpui_observe_args(stack, env) if gpui_observe_required(task, args) else server_test_features(task, args)
        guard = ["bash", str(Path(__file__).resolve().parent / "cli-guard.sh")] if task == "server" else []
        code, rss, cpu = execute(guard + command + extra + args, ROOT / directory if directory else None, env)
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
    if opts.command in (["sweep"], ["sweep", "--automatic"]):
        try:
            sweep(automatic=len(opts.command) == 2)
            return 0
        except (OSError, ValueError) as exc:
            print(f"dev-check: {exc}", file=sys.stderr)
            return 1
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
