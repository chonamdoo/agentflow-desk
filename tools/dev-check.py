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
import threading
import time
import tomllib
from contextlib import ExitStack

ROOT = Path(__file__).resolve().parents[1]
TASKS = {
    "server": ("rust", "server-rs", ["cargo", "test", "--locked"]),
    "server-check": ("rust", "server-rs", ["cargo", "check", "--locked", "--tests"]),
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
GPUI_OBSERVE_TARGET = "experiments/desk-gpui/target"
GPUI_OBSERVE_NAME = "dev-check-gpui-observe"

READS = {
    "web": ("app", "design", "docs"),
    "web-shared": ("app", "design", "docs"),
    "ios": ("mobile/ios", "design", "server-rs"),
    "android": ("mobile/android", "design", "docs", "server-rs"),
    "gpui": ("experiments/desk-gpui", "server-rs", "design", "tests", "skills",
             GPUI_OBSERVE_SCRIPT, GPUI_OBSERVE_PATCH),
    "server": ("",),
}

CHANGED_READS = {
    "web": ("app", "design", "docs"),
    "web-shared": ("app", "design", "docs"),
    "ios": ("mobile/ios", "design",
            "server-rs/crates/af-desk-server/src/routes_batch3/bot_templates_catalog.json"),
    "android": ("mobile/android", "design", "docs"),
    "gpui": ("experiments/desk-gpui", "design", "tests", "skills",
             GPUI_OBSERVE_SCRIPT, GPUI_OBSERVE_PATCH),
}

SHARED_FULL_PREFIXES = ("design", "skills", "tests")
MOD_DECL_RE = re.compile(
    r'(?P<attrs>(?:^[ \t]*#\[[^\]]+\]\s*)*)^[ \t]*(?:pub(?:\s*\([^)]*\))?\s+)?mod\s+(?P<name>[A-Za-z0-9_]+)\s*;',
    re.MULTILINE,
)
ATTR_RE = re.compile(r'#\[([^\]]+)\]')
ATTR_PATH_RE = re.compile(r'path\s*=\s*"([^"]+)"')
CFG_FEATURE_RE = re.compile(r'feature\s*=\s*"([^"]+)"')
UNIT_TEST_RE = re.compile(r'^[ \t]*#\[(?:[A-Za-z0-9_]+::)*test(?:\s*\([^)]*\))?\]', re.MULTILINE)
TEST_RESULT_RE = re.compile(r'^test result:\s+\S+\.\s+(\d+)\s+passed;', re.MULTILINE)
TEST_OK_RE = re.compile(r'^test (\S+) \.\.\. ok(?:\s|$)', re.MULTILINE)
OUTPUT_DRAIN_S = 5
MERGE_COMMAND = "python3 tools/dev-check.py changed-full"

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

POOL_TASKS = ("server", "server-check", "gpui")
POOL_DEFAULT_SLOTS = 2
POOL_MIN_FREE_BYTES = 60 * 2**30
POOL_SLOT_RE = re.compile(r"slot-[1-9]\d*")
POOL_GIT_IN_PROGRESS = ("MERGE_HEAD", "REBASE_HEAD", "CHERRY_PICK_HEAD", "REVERT_HEAD", "BISECT_LOG",
                        "rebase-merge", "rebase-apply")


def rust_slots(cpus, memory):
    return max(2, min(cpus // RUST_SLOT_CPUS, (memory - SYSTEM_BYTES) // RUST_SLOT_BYTES))


LANE_SLOTS = {
    "rust": rust_slots(os.cpu_count() or 1, os.sysconf("SC_PAGE_SIZE") * os.sysconf("SC_PHYS_PAGES")),
    "client": 2,
}


MACHINE_WIDE_CLIENTS = ("ios",)


def client_platform(task):
    return "web" if task in ("web", "web-shared") else task


def client_scope(task):
    if TASKS[task][0] != "client":
        return None
    platform = client_platform(task)
    return "/" if platform in MACHINE_WIDE_CLIENTS else os.path.realpath(ROOT), platform


def client_scope_lock_path(folder, scope):
    root, platform = scope
    digest = hashlib.sha256(f"{os.path.realpath(root)}\0{platform}".encode()).hexdigest()[:16]
    return folder / f"af-desk-{os.getuid()}-client-{platform}-{digest}.lock"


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


def admit(stack, folder, lane, parallel, deadline, scope=None):
    prefix = folder / f"af-desk-{os.getuid()}"
    if lane == "client" and scope is not None:
        _, platform = scope
        scope_handle = stack.enter_context(lock_file(client_scope_lock_path(folder, scope)))
        acquire_blocking(scope_handle, fcntl.LOCK_EX, f"client-{platform}", deadline)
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


def clean_git_env():
    return {name: value for name, value in os.environ.items() if not name.startswith("GIT_")}


def git_in(root, *args, feed=b"", env=None):
    try:
        done = subprocess.run(["git", "-C", str(root), "--no-optional-locks", "-c", "core.quotepath=off",
                               "-c", "core.fileMode=true", *args],
                              input=feed, env=env, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL)
    except OSError:
        return 127, b""
    return done.returncode, done.stdout


def git(*args, feed=b""):
    return git_in(ROOT, *args, feed=feed)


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
        slot_lock = root.parent / f"{root.name}.lock"
        if POOL_SLOT_RE.fullmatch(root.name) and slot_lock.is_file() and not slot_lock.is_symlink():
            slot_handle = stack.enter_context(lock_file(slot_lock, create=False))
            try:
                fcntl.flock(slot_handle, fcntl.LOCK_EX | fcntl.LOCK_NB)
            except BlockingIOError:
                return False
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


def split_cfg_args(text):
    parts, depth, start, in_str = [], 0, 0, False
    for idx, ch in enumerate(text):
        if ch == '"' and (idx == 0 or text[idx - 1] != "\\"):
            in_str = not in_str
        elif not in_str:
            if ch == "(":
                depth += 1
            elif ch == ")":
                depth -= 1
                if depth < 0:
                    return None
            elif ch == "," and depth == 0:
                parts.append(text[start:idx].strip())
                start = idx + 1
    if depth != 0 or in_str:
        return None
    tail = text[start:].strip()
    if tail:
        parts.append(tail)
    return parts


def parse_cfg_features(expr):
    expr = expr.strip()
    if expr == "test":
        return frozenset()
    if expr == "unix":
        return frozenset() if os.name == "posix" else None
    match = CFG_FEATURE_RE.fullmatch(expr)
    if match:
        return frozenset((match.group(1),))
    if expr.startswith("all(") and expr.endswith(")"):
        args = split_cfg_args(expr[4:-1])
        if args is None:
            return None
        feats = set()
        for arg in args:
            parsed = parse_cfg_features(arg)
            if parsed is None:
                return None
            feats.update(parsed)
        return frozenset(feats)
    return None


def combine_cfg_features(cfgs, base=()):
    if base is None:
        return None
    feats = set(base)
    for expr in cfgs:
        parsed = parse_cfg_features(expr)
        if parsed is None:
            return None
        feats.update(parsed)
    return tuple(sorted(feats))


def file_cfg_features(path, base=()):
    if base is None or not path.is_file():
        return None
    text = path.read_text(errors="ignore")
    exprs, pos = [], 0
    while pos < len(text):
        ws = re.match(r'(?:[ \t\r\n]|//[^\n]*)+', text[pos:])
        if ws:
            pos += ws.end()
            continue
        if text.startswith("#![", pos):
            end = text.find("]", pos + 3)
            if end < 0:
                break
            body = text[pos + 3:end].strip()
            if body.startswith("cfg(") and body.endswith(")"):
                exprs.append(body[4:-1])
            pos = end + 1
            continue
        break
    return combine_cfg_features(exprs, base)


def mod_decls(src):
    text = src.read_text(errors="ignore")
    is_root = src.name in ("lib.rs", "main.rs", "mod.rs") or src.parent.name == "tests"
    bases = [src.parent] if is_root else [src.with_suffix("")]
    if src.parent.name == "tests" and src.name != "mod.rs":
        bases.append(src.with_suffix(""))
    found = []
    for match in MOD_DECL_RE.finditer(text):
        rel_path, cfgs = None, []
        for raw in ATTR_RE.findall(match.group("attrs")):
            body = raw.strip()
            path_match = ATTR_PATH_RE.fullmatch(body)
            if path_match:
                rel_path = path_match.group(1)
            elif body.startswith("cfg(") and body.endswith(")"):
                cfgs.append(body[4:-1])
        mod_name = match.group("name")
        target = None
        if rel_path is not None:
            cand = Path(os.path.normpath(src.parent / rel_path))
            if not cand.is_file() and src.name not in ("lib.rs", "main.rs", "mod.rs"):
                alt = Path(os.path.normpath(src.with_suffix("") / rel_path))
                if alt.is_file():
                    cand = alt
            if cand.is_file():
                target = cand
        else:
            for base in bases:
                for cand in (base / f"{mod_name}.rs", base / mod_name / "mod.rs"):
                    if cand.is_file():
                        target = cand
                        break
                if target is not None:
                    break
        if target is not None:
            found.append((target, mod_name, tuple(cfgs)))
    return found


def has_rust_tests(src, active_feats=(), seen=None):
    seen = set() if seen is None else seen
    key = os.path.normpath(src)
    if key in seen or not src.is_file():
        return False
    seen.add(key)
    if UNIT_TEST_RE.search(src.read_text(errors="ignore")):
        return True
    for child, _, cfgs in mod_decls(src):
        if active_feats is not None:
            child_feats = file_cfg_features(child, combine_cfg_features(cfgs))
            if child_feats is None or not set(child_feats).issubset(active_feats):
                continue
        if has_rust_tests(child, active_feats, seen):
            return True
    return False


def parse_suite_mods(crate_dir, base_feats=()):
    suite = crate_dir / "tests" / "suite" / "all.rs"
    if not suite.is_file():
        return {}
    suite_feats = file_cfg_features(suite, base_feats)
    mods = {}
    for target, mod_name, cfgs in mod_decls(suite):
        try:
            rel = target.relative_to(crate_dir).as_posix()
        except ValueError:
            continue
        feats = file_cfg_features(target, combine_cfg_features(cfgs, suite_feats))
        if feats is None:
            if has_rust_tests(target, None):
                mods[rel] = (mod_name, None)
        elif has_rust_tests(target, feats):
            mods[rel] = (mod_name, feats)
    return mods


def parse_src_mods(crate_dir):
    src_dir = crate_dir / "src"
    if not src_dir.is_dir():
        return {}
    mounted = {}
    src_files = sorted(src_dir.rglob("*.rs"))
    for src_file in src_files:
        parent_rel = src_file.relative_to(crate_dir).as_posix()
        if parent_rel == "src/main.rs" or parent_rel.startswith("src/bin/"):
            continue
        for target, mod_name, cfgs in mod_decls(src_file):
            try:
                child_rel = target.relative_to(crate_dir).as_posix()
            except ValueError:
                continue
            mounted[child_rel] = (parent_rel, mod_name, cfgs)

    def resolve(rel, seen=None):
        seen = set() if seen is None else seen
        if rel in seen:
            return (), ()
        seen.add(rel)
        file_feats = file_cfg_features(crate_dir / rel)
        if rel in mounted:
            parent_rel, mod_name, cfgs = mounted[rel]
            parent_parts, parent_feats = resolve(parent_rel, seen)
            feats = combine_cfg_features(cfgs, parent_feats)
            if feats is None or file_feats is None:
                return (*parent_parts, mod_name), None
            return (*parent_parts, mod_name), tuple(sorted(set(feats) | set(file_feats)))
        parts = Path(rel).relative_to("src").with_suffix("").parts
        if parts and parts[-1] == "mod":
            parts = parts[:-1]
        if parts in (("lib",), ("main",)):
            return (), file_feats
        parent_feats = ()
        for depth in range(len(parts) - 1, 0, -1):
            prefix = "/".join(parts[:depth])
            for cand in (f"src/{prefix}/mod.rs", f"src/{prefix}.rs"):
                if (crate_dir / cand).is_file():
                    _, parent_feats = resolve(cand, seen)
                    break
            else:
                continue
            break
        else:
            if (crate_dir / "src/lib.rs").is_file():
                _, parent_feats = resolve("src/lib.rs", seen)
        if parent_feats is None or file_feats is None:
            return parts, None
        return parts, tuple(sorted(set(parent_feats) | set(file_feats)))

    resolved = {}
    for src_file in src_files:
        rel = src_file.relative_to(crate_dir).as_posix()
        if rel not in ("src/lib.rs", "src/main.rs") and not rel.startswith("src/bin/"):
            resolved[rel] = resolve(rel)
    return resolved


def local_path_deps(manifest, crate_dir, dir_to_name):
    deps = set()
    sections = [manifest.get(key, {}) for key in ("dependencies", "dev-dependencies", "build-dependencies")]
    for table in manifest.get("target", {}).values():
        sections.extend(table.get(key, {}) for key in ("dependencies", "dev-dependencies", "build-dependencies"))
    for section in sections:
        for entry in section.values():
            if not isinstance(entry, dict) or "path" not in entry:
                continue
            target = os.path.normpath(crate_dir / entry["path"])
            dep = dir_to_name.get(target)
            if dep:
                deps.add(dep)
    return deps


def server_workspace():
    ws_root = ROOT / "server-rs"
    ws_manifest = ws_root / "Cargo.toml"
    if not ws_manifest.is_file():
        return {}
    members = tomllib.loads(ws_manifest.read_text()).get("workspace", {}).get("members", [])
    dirs = []
    for member in members:
        matched = sorted(path for path in ws_root.glob(member) if (path / "Cargo.toml").is_file())
        dirs.extend(matched or ([ws_root / member] if (ws_root / member / "Cargo.toml").is_file() else []))
    manifests = {}
    dir_to_name = {}
    for crate_dir in dirs:
        data = tomllib.loads((crate_dir / "Cargo.toml").read_text())
        name = data.get("package", {}).get("name")
        if not name:
            continue
        manifests[name] = (crate_dir, data)
        dir_to_name[os.path.normpath(crate_dir)] = name
    crates = {}
    for name, (crate_dir, data) in manifests.items():
        suite_target = None
        suite_feats = ()
        standalone = {}
        for test in data.get("test", []):
            target_name = test.get("name")
            if not target_name:
                continue
            rel = Path(test.get("path") or f"tests/{target_name}.rs").as_posix()
            req_feats = tuple(sorted(test.get("required-features", [])))
            if rel == "tests/suite/all.rs":
                suite_target = target_name
                suite_feats = req_feats
            else:
                standalone[rel] = (target_name, req_feats)
        suite_mods = parse_suite_mods(crate_dir, suite_feats)
        if (crate_dir / "tests").is_dir():
            for path in sorted((crate_dir / "tests").glob("*.rs")):
                rel = path.relative_to(crate_dir).as_posix()
                if rel not in suite_mods and rel not in standalone:
                    standalone[rel] = (path.stem, ())
            for path in sorted((crate_dir / "tests").glob("*/main.rs")):
                rel = path.relative_to(crate_dir).as_posix()
                if rel not in standalone:
                    standalone[rel] = (path.parent.name, ())
        resolved_standalone = {}
        for rel, (target_name, req_feats) in standalone.items():
            path = crate_dir / rel
            feats = file_cfg_features(path, req_feats)
            if feats is None:
                if has_rust_tests(path, None):
                    resolved_standalone[rel] = (target_name, None)
            elif has_rust_tests(path, feats):
                resolved_standalone[rel] = (target_name, feats)
        standalone = resolved_standalone
        sub_owners = {}
        roots = [
            ("suite", mod_name, crate_dir / rel, req_feats)
            for rel, (mod_name, req_feats) in suite_mods.items()
        ] + [
            ("standalone", target_name, crate_dir / rel, req_feats)
            for rel, (target_name, req_feats) in standalone.items()
        ]
        for kind, owner_id, root_path, base_feats in roots:
            stack = [(root_path, base_feats)]
            seen = set()
            while stack:
                cur, cur_feats = stack.pop()
                key = os.path.normpath(cur)
                if key in seen or not cur.is_file():
                    continue
                seen.add(key)
                for child, _, cfgs in mod_decls(cur):
                    try:
                        crel = child.relative_to(crate_dir).as_posix()
                    except ValueError:
                        continue
                    if not crel.startswith("tests/") or crel.startswith(
                        ("tests/common/", "tests/support/", "tests/fixtures/")
                    ):
                        continue
                    child_feats = file_cfg_features(child, combine_cfg_features(cfgs, cur_feats))
                    sub_owners.setdefault(crel, {}).setdefault((kind, owner_id), set()).add(child_feats)
                    stack.append((child, child_feats))
        for crel, owners in sub_owners.items():
            if len(owners) != 1 or crel in standalone or crel in suite_mods:
                continue
            (kind, owner_id), feats_set = next(iter(owners.items()))
            feats = next(iter(feats_set)) if len(feats_set) == 1 else None
            if kind == "suite":
                suite_mods[crel] = (owner_id, feats)
            else:
                standalone[crel] = (owner_id, feats)
        for rel, target in list(standalone.items()):
            if rel.endswith("/main.rs"):
                for sub in sorted((crate_dir / rel).parent.rglob("*.rs")):
                    standalone.setdefault(sub.relative_to(crate_dir).as_posix(), target)
        deps = local_path_deps(data, crate_dir, dir_to_name) - {name}
        crates[name] = {
            "dir": crate_dir,
            "rel": crate_dir.relative_to(ROOT).as_posix(),
            "deps": deps,
            "rev_deps": set(),
            "has_lib": (crate_dir / "src" / "lib.rs").is_file(),
            "suite_target": suite_target,
            "suite_mods": suite_mods,
            "src_mods": parse_src_mods(crate_dir),
            "standalone": standalone,
        }
    for name, info in crates.items():
        for dep in info["deps"]:
            crates[dep]["rev_deps"].add(name)
    return crates


def reverse_dependents(crates, initial):
    seen = set(initial)
    queue = list(initial)
    while queue:
        current = queue.pop()
        for parent in crates[current]["rev_deps"]:
            if parent not in seen:
                seen.add(parent)
                queue.append(parent)
    return seen


def match_stem_tests(crates, candidates, stem):
    suite_hits = []
    standalone_hits = []
    for name in sorted(candidates):
        info = crates[name]
        if info["suite_target"]:
            for mod_name, req_feats in sorted(
                {(mod, feats) for mod, feats in info["suite_mods"].values() if feats is not None}
            ):
                if mod_name == stem or mod_name.startswith(stem + "_"):
                    suite_hits.append((name, mod_name, req_feats))
        for target_name, req_feats in sorted(
            {(target, feats) for target, feats in info["standalone"].values() if feats is not None}
        ):
            if target_name == stem or target_name.startswith(stem + "_"):
                standalone_hits.append((name, target_name, req_feats))
    return suite_hits, standalone_hits


def select_server_steps(files):
    server_files = [path for path in files if covers("server-rs", path)]
    if not server_files:
        return {"steps": [], "check_only": False, "unmatched": [], "full_reasons": []}
    crates = server_workspace()
    by_rel = sorted(((info["rel"], name) for name, info in crates.items()), key=lambda item: -len(item[0]))
    direct = set()
    check_all = False
    full_reasons = []
    unmatched = []
    lib_filters = {}
    suite_filters = {}
    standalone = set()
    src_stems = []
    for path in server_files:
        owner = next(((rel, name) for rel, name in by_rel if path.startswith(rel + "/")), None)
        if owner is None:
            check_all = True
            full_reasons.append(path)
            continue
        crate_rel, name = owner
        info = crates[name]
        rel = path[len(crate_rel) + 1:]
        direct.add(name)
        if rel in ("Cargo.toml", "build.rs", "tests/suite/all.rs") or rel.startswith("migrations/"):
            full_reasons.append(path)
            continue
        if rel.startswith("tests/") and rel.endswith(".rs"):
            if rel in info["suite_mods"] and info["suite_target"]:
                mod_name, req_feats = info["suite_mods"][rel]
                if req_feats is None:
                    unmatched.append(path)
                    full_reasons.append(path)
                else:
                    suite_filters.setdefault((name, req_feats), set()).add(mod_name + "::")
            elif rel in info["standalone"]:
                target_name, req_feats = info["standalone"][rel]
                if req_feats is None:
                    unmatched.append(path)
                    full_reasons.append(path)
                else:
                    standalone.add((name, target_name, req_feats))
            else:
                unmatched.append(path)
            continue
        if rel.startswith("src/") and rel.endswith(".rs"):
            if rel in info["src_mods"]:
                parts, req_feats = info["src_mods"][rel]
            else:
                parts = Path(rel).relative_to("src").with_suffix("").parts
                if parts and parts[-1] == "mod":
                    parts = parts[:-1]
                req_feats = ()
            if not parts or parts in (("lib",), ("main",)):
                full_reasons.append(path)
                continue
            if req_feats is None:
                unmatched.append(path)
                full_reasons.append(path)
                continue
            matched_unit = False
            if parts[0] != "bin" and info["has_lib"]:
                source = info["dir"] / rel
                if has_rust_tests(source, req_feats):
                    lib_filters.setdefault((name, req_feats), set()).add("::".join(parts) + "::")
                    matched_unit = True
            file_path = Path(rel)
            stem = file_path.parent.name if file_path.name == "mod.rs" else file_path.stem
            src_stems.append((path, name, stem, matched_unit))
            continue
        unmatched.append(path)
    check_crates = set(crates) if check_all else reverse_dependents(crates, direct)
    for path, name, stem, matched_unit in src_stems:
        candidates = reverse_dependents(crates, {name})
        suite_hits, standalone_hits = ([], []) if stem == "tests" else match_stem_tests(crates, candidates, stem)
        for target_crate, mod_name, req_feats in suite_hits:
            suite_filters.setdefault((target_crate, req_feats), set()).add(mod_name + "::")
        for target_crate, target_name, req_feats in standalone_hits:
            standalone.add((target_crate, target_name, req_feats))
        if not (matched_unit or suite_hits or standalone_hits):
            unmatched.append(path)
    if check_all or not check_crates:
        check_args = ["--workspace"]
    else:
        check_args = [item for name in sorted(check_crates) for item in ("-p", name)]
    steps = [("server-check", check_args)]
    for name, req_feats in sorted(lib_filters):
        args = ["-p", name, "--lib"]
        if req_feats:
            args += ["--features", ",".join(req_feats)]
        args += ["--", *sorted(lib_filters[(name, req_feats)])]
        steps.append(("server", args))
    for name, req_feats in sorted(suite_filters):
        args = ["-p", name, "--test", crates[name]["suite_target"]]
        if req_feats:
            args += ["--features", ",".join(req_feats)]
        args += ["--", *sorted(suite_filters[(name, req_feats)])]
        steps.append(("server", args))
    for name, target_name, req_feats in sorted(standalone):
        args = ["-p", name, "--test", target_name]
        if req_feats:
            args += ["--features", ",".join(req_feats)]
        steps.append(("server", args))
    return {
        "steps": steps,
        "check_only": len(steps) == 1,
        "unmatched": sorted(set(unmatched)),
        "full_reasons": sorted(set(full_reasons)),
    }


def is_doc_file(path):
    return path.endswith(".md") and not any(covers(prefix, path) for prefix in (".agent-flow", ".github"))


def paired_tool_tests(files):
    tools_dir = ROOT / "tools"
    if not tools_dir.is_dir():
        return []
    found = set()
    for path in files:
        parts = Path(path).parts
        if len(parts) != 2 or parts[0] != "tools":
            continue
        name = parts[1]
        if name.startswith("test-"):
            if (ROOT / path).is_file():
                found.add(path)
            continue
        stem = Path(name).stem
        for cand in sorted(tools_dir.glob(f"test-{stem}*")):
            if cand.is_file() and (cand.stem == f"test-{stem}" or cand.name.startswith(f"test-{stem}-")):
                found.add(cand.relative_to(ROOT).as_posix())
    return sorted(found)


def select_changed(files):
    client_tasks = [task for task, prefixes in CHANGED_READS.items()
                    if any(covers(prefix, path) for prefix in prefixes for path in files)]
    server = select_server_steps(files)
    steps = [(task, CHANGED_ARGS.get(task, [])) for task in client_tasks if task != "gpui"]
    steps.extend(server["steps"])
    if "gpui" in client_tasks:
        steps.append(("gpui", CHANGED_ARGS.get("gpui", [])))
    classified = tuple(prefix for prefixes in CHANGED_READS.values() for prefix in prefixes) + ("server-rs",)
    full_reasons = set(server["full_reasons"])
    for path in files:
        if any(covers(prefix, path) for prefix in SHARED_FULL_PREFIXES):
            full_reasons.add(path)
        elif not any(covers(prefix, path) for prefix in classified) and not is_doc_file(path):
            full_reasons.add(path)
    return steps, {**server, "full_reasons": sorted(full_reasons), "tool_tests": paired_tool_tests(files)}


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
    if task not in ("server", "server-check") or not selects_package("af-desk-server", args, TASKS[task][1]):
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


def gpui_observe_dest(work_root=None):
    parent = Path(os.path.realpath(ROOT if work_root is None else work_root))
    for part in Path(GPUI_OBSERVE_TARGET).parts:
        parent = parent / part
        if parent.is_symlink():
            raise ValueError(f"unsafe gpui-observe directory: {parent}")
        parent.mkdir(exist_ok=True)
    return parent / GPUI_OBSERVE_NAME


def same_tree(left, right):
    try:
        a, b = left.lstat(), right.lstat()
        if stat.S_IFMT(a.st_mode) != stat.S_IFMT(b.st_mode):
            return False
        if stat.S_ISLNK(a.st_mode):
            return os.readlink(left) == os.readlink(right)
        if stat.S_ISREG(a.st_mode):
            if a.st_size != b.st_size:
                return False
            with left.open("rb") as fa, right.open("rb") as fb:
                while chunk := fa.read(65536):
                    if chunk != fb.read(65536):
                        return False
                return not fb.read(1)
        if stat.S_ISDIR(a.st_mode):
            names = sorted(os.listdir(left))
            return names == sorted(os.listdir(right)) and all(same_tree(left / n, right / n) for n in names)
        return False
    except OSError:
        return False


def gpui_observe_args(dest, env, work_root=None):
    if dest.is_symlink():
        raise ValueError(f"unsafe gpui-observe directory: {dest}")
    base = ROOT if work_root is None else work_root
    script = base / GPUI_OBSERVE_SCRIPT
    with tempfile.TemporaryDirectory(prefix=f".{dest.name}.tmp-", dir=dest.parent) as tmp:
        stage = Path(tmp) / dest.name
        done = subprocess.run(["sh", str(script), str(stage)], cwd=base, env=env,
                              stdout=subprocess.PIPE, stderr=subprocess.PIPE, stdin=subprocess.DEVNULL, text=True)
        if done.returncode != 0 or stage.is_symlink() or not (stage / "Cargo.toml").is_file():
            detail = (done.stderr or done.stdout).strip()
            raise ValueError(f"gpui-observe setup failed: {detail or f'exit {done.returncode}'}")
        if not same_tree(dest, stage):
            if dest.is_symlink():
                raise ValueError(f"unsafe gpui-observe directory: {dest}")
            if dest.is_dir():
                shutil.rmtree(dest)
            elif os.path.lexists(dest):
                dest.unlink()
            os.rename(stage, dest)
    return ["--features", "desk-gpui/gallery-observe", "--config", f"paths=[{json.dumps(str(dest))}]"]


def fingerprint(task, args, tools=None, require_passed=False):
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
    if require_passed:
        material.append("require_passed_per_filter")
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


def reserve(stack, folder, task, args, tools, deadline, require_passed=False):
    key = fingerprint(task, args, tools, require_passed=require_passed)
    while key:
        held = ExitStack()
        try:
            record = claim(held, folder, key, deadline)
        except BaseException:
            held.close()
            raise
        fresh = fingerprint(task, args, tools, require_passed=require_passed)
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


def passed_test_count(output):
    return sum(int(count) for count in TEST_RESULT_RE.findall(output))


def test_filters(args):
    if "--" not in args:
        return []
    tail = iter(args[args.index("--") + 1:])
    filters = []
    for arg in tail:
        if arg in ("--test-threads", "--format", "--color", "--skip", "--logfile"):
            next(tail, None)
        elif not arg.startswith("-"):
            filters.append(arg)
    return filters


def missing_passed_filters(output, args):
    filters = test_filters(args)
    if not filters:
        return []
    passed_names = TEST_OK_RE.findall(output)
    return [
        flt for flt in filters
        if not any(name.startswith(flt) if flt.endswith("::") else flt in name for name in passed_names)
    ]


def relay_output(stream, chunks):
    forwarding = True
    try:
        while chunk := stream.read1(65536):
            chunks.append(chunk)
            if not forwarding:
                continue
            try:
                if hasattr(sys.stdout, "buffer"):
                    sys.stdout.buffer.write(chunk)
                else:
                    sys.stdout.write(chunk.decode(errors="replace"))
                sys.stdout.flush()
            except (BrokenPipeError, OSError, ValueError):
                forwarding = False
    finally:
        stream.close()


def execute(command, cwd, env, capture_stdout=False):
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
        stdout = subprocess.PIPE if capture_stdout else None
        process = subprocess.Popen(command, cwd=cwd, env=env, stdout=stdout, start_new_session=True, close_fds=True)
        for sig in pending:
            forward(sig, None)
        chunks = []
        relay = None
        if process.stdout is not None:
            relay = threading.Thread(target=relay_output, args=(process.stdout, chunks), daemon=True)
            relay.start()
        _, status, usage = os.wait4(process.pid, 0)
        process.returncode = os.waitstatus_to_exitcode(status)
        code = process.returncode
        if relay is not None:
            relay.join(OUTPUT_DRAIN_S)
        rss = usage.ru_maxrss if sys.platform == "darwin" else usage.ru_maxrss * 1024
        out = b"".join(chunks).decode(errors="replace") if capture_stdout else ""
        return (128 - code if code < 0 else code), rss, round(usage.ru_utime + usage.ru_stime, 3), out
    finally:
        for sig, handler in previous.items():
            signal.signal(sig, handler)


def pool_base_dir():
    explicit = os.environ.get("DEV_CHECK_POOL_DIR", "").strip()
    if explicit:
        return Path(explicit) if os.path.isabs(explicit) else None
    for base, tail in ((os.environ.get("XDG_CACHE_HOME", "").strip(), ("agent-flow", "dev-check-pool")),
                       (os.environ.get("HOME", "").strip(), (".cache", "agent-flow", "dev-check-pool"))):
        if base and os.path.isabs(base):
            return Path(base, *tail)
    return None


def pool_slot_count():
    raw = os.environ.get("DEV_CHECK_POOL_SLOTS", "").strip()
    if not raw:
        return min(POOL_DEFAULT_SLOTS, LANE_SLOTS["rust"]), None
    try:
        count = int(raw)
    except ValueError:
        return 0, "invalid DEV_CHECK_POOL_SLOTS"
    if count <= 0:
        return 0, "DEV_CHECK_POOL_SLOTS=0"
    return min(count, LANE_SLOTS["rust"]), None


def disqualifying_pool_args(args, directory):
    flags = iter(args[:args.index("--")] if "--" in args else args)
    root_real = os.path.realpath(ROOT)
    for flag in flags:
        if flag == "--target-dir" or flag.startswith("--target-dir="):
            return "--target-dir is set"
        manifest = None
        if flag == "--manifest-path":
            manifest = next(flags, "")
        elif flag.startswith("--manifest-path="):
            manifest = flag.split("=", 1)[1]
        if manifest:
            if os.path.isabs(manifest):
                return "absolute --manifest-path"
            resolved = os.path.normpath(os.path.join(root_real, directory, manifest))
            if resolved != root_real and not resolved.startswith(root_real + os.sep):
                return "external --manifest-path"
    return None


def nearest_existing_dir(path):
    current = Path(path)
    while not os.path.exists(current) and current != current.parent:
        current = current.parent
    return current


def pool_eligibility(args, directory):
    if os.environ.get("DEV_CHECK_POOL", "").strip() == "0":
        return None, "DEV_CHECK_POOL=0"
    if os.environ.get("CARGO_TARGET_DIR", "").strip():
        return None, "CARGO_TARGET_DIR is set"
    bad_arg = disqualifying_pool_args(args, directory)
    if bad_arg:
        return None, bad_arg
    count, count_err = pool_slot_count()
    if count_err:
        return None, count_err
    base = pool_base_dir()
    if base is None:
        return None, "pool directory unavailable"
    genv = clean_git_env()
    c1, common_out = git_in(ROOT, "rev-parse", "--path-format=absolute", "--git-common-dir", env=genv)
    c2, gitdir_out = git_in(ROOT, "rev-parse", "--path-format=absolute", "--git-dir", env=genv)
    if c1 or c2:
        return None, "not a git repository"
    c3, head_out = git_in(ROOT, "rev-parse", "--verify", "-q", "HEAD", env=genv)
    if c3:
        return None, "no HEAD commit"
    common_dir = Path(os.path.realpath(os.fsdecode(common_out.rstrip(b"\n"))))
    git_dir = Path(os.fsdecode(gitdir_out.rstrip(b"\n")))
    if any((git_dir / marker).exists() for marker in POOL_GIT_IN_PROGRESS):
        return None, "git operation in progress"
    ucode, uout = git_in(ROOT, "ls-files", "-u", "-z", env=genv)
    if ucode or uout:
        return None, "merge conflict in progress"
    if os.path.lexists(ROOT / ".gitmodules"):
        return None, "submodules present"
    scode, sout = git_in(ROOT, "ls-files", "-s", "-z", env=genv)
    if scode or any(entry.startswith(b"160000 ") for entry in split(sout)):
        return None, "submodules present"
    vcode, vout = git_in(ROOT, "ls-files", "-z", "-v", env=genv)
    if vcode or any(entry[:1].islower() or entry[:1] == b"S" for entry in split(vout)):
        return None, "skip-worktree or assume-unchanged entries"
    repo_id = hashlib.sha256(str(common_dir).encode()).hexdigest()[:16]
    pool_root = base / repo_id
    caller_real = os.path.realpath(ROOT)
    pool_real = os.path.realpath(pool_root)
    if caller_real == pool_real or caller_real.startswith(pool_real + os.sep):
        return None, "caller is inside pool"
    try:
        free = shutil.disk_usage(nearest_existing_dir(pool_root)).free
    except OSError as exc:
        return None, f"disk usage check failed: {exc}"
    if free < POOL_MIN_FREE_BYTES:
        return None, f"free disk below {POOL_MIN_FREE_BYTES // 2**30} GiB"
    return {
        "pool_root": pool_root,
        "common_dir": common_dir,
        "head": head_out.decode().strip(),
        "caller": caller_real,
        "count": count,
        "genv": genv,
    }, None


def ensure_safe_pool_root(pool_root):
    pool_root.parent.mkdir(parents=True, exist_ok=True)
    try:
        os.mkdir(pool_root, 0o700)
    except FileExistsError:
        pass
    info = os.lstat(pool_root)
    if not stat.S_ISDIR(info.st_mode) or info.st_uid != os.getuid() or info.st_mode & 0o077:
        raise PermissionError(f"unsafe pool directory: {pool_root}")
    real_pool = Path(os.path.realpath(pool_root))
    real_info = os.lstat(real_pool)
    if not stat.S_ISDIR(real_info.st_mode) or real_info.st_uid != os.getuid() or real_info.st_mode & 0o077:
        raise PermissionError(f"unsafe pool directory: {real_pool}")
    return real_pool


def verify_safe_slot_dir(pool_root, slot_dir):
    if slot_dir.parent != pool_root or not POOL_SLOT_RE.fullmatch(slot_dir.name):
        raise PermissionError(f"unsafe slot path: {slot_dir}")
    pool_info = os.lstat(pool_root)
    if not stat.S_ISDIR(pool_info.st_mode) or pool_info.st_uid != os.getuid() or pool_info.st_mode & 0o077:
        raise PermissionError(f"unsafe pool directory: {pool_root}")
    real_pool = Path(os.path.realpath(pool_root))
    if os.path.lexists(slot_dir):
        slot_info = os.lstat(slot_dir)
        if stat.S_ISLNK(slot_info.st_mode) or slot_info.st_uid != os.getuid():
            raise PermissionError(f"unsafe slot path: {slot_dir}")
        if Path(os.path.realpath(slot_dir)) != real_pool / slot_dir.name:
            raise PermissionError(f"unsafe slot path: {slot_dir}")


def slot_meta_path(pool_root, idx):
    return pool_root / f"slot-{idx}.meta.json"


def read_slot_meta(pool_root, idx):
    path = slot_meta_path(pool_root, idx)
    try:
        info = os.lstat(path)
        if not stat.S_ISREG(info.st_mode) or info.st_uid != os.getuid():
            return {}
        data = json.loads(path.read_text())
        return data if isinstance(data, dict) else {}
    except (OSError, ValueError):
        return {}


def write_slot_meta(pool_root, idx, data):
    path = slot_meta_path(pool_root, idx)
    if path.is_symlink():
        raise PermissionError(f"unsafe slot metadata: {path}")
    fd, tmp_name = tempfile.mkstemp(prefix=f".slot-{idx}.meta-", dir=pool_root)
    try:
        with os.fdopen(fd, "w") as handle:
            json.dump(data, handle)
        os.chmod(tmp_name, 0o600)
        os.replace(tmp_name, path)
    except BaseException:
        try:
            os.unlink(tmp_name)
        except OSError:
            pass
        raise


def commit_distance(caller_root, left_head, right_head, genv):
    if left_head == right_head:
        return 0
    code, out = git_in(caller_root, "rev-list", "--count", "--left-right", "--max-count=1000",
                       f"{left_head}...{right_head}", env=genv)
    if code:
        return None
    parts = out.decode().split()
    return int(parts[0]) + int(parts[1]) if len(parts) == 2 else None


def rank_slots(pool_root, count, caller_real, caller_head, genv):
    ranked = []
    for idx in range(1, count + 1):
        meta = read_slot_meta(pool_root, idx)
        slot_dir = pool_root / f"slot-{idx}"
        slot_head = None
        if slot_dir.is_dir() and not slot_dir.is_symlink() and (slot_dir / ".git").is_file():
            code, out = git_in(slot_dir, "rev-parse", "--verify", "-q", "HEAD", env=genv)
            if not code:
                slot_head = out.decode().strip()
        if not slot_head and isinstance(meta.get("head"), str):
            slot_head = meta["head"]
        dist = commit_distance(ROOT, slot_head, caller_head, genv) if slot_head else None
        if meta.get("caller") == caller_real:
            key = (0, dist if dist is not None else 10**9, idx)
        elif dist is not None:
            key = (1, dist, idx)
        else:
            key = (2, 10**9, idx)
        ranked.append((key, idx))
    return [idx for _, idx in sorted(ranked)]


def clean_stale_slot_gitdir(slot_gitdir, common_dir):
    worktrees_dir = Path(os.path.realpath(common_dir)) / "worktrees"
    real_gitdir = Path(os.path.realpath(slot_gitdir))
    if real_gitdir.parent != worktrees_dir:
        return
    for name in ("index.lock", "HEAD.lock", *POOL_GIT_IN_PROGRESS):
        target = real_gitdir / name
        if not os.path.lexists(target):
            continue
        info = os.lstat(target)
        if stat.S_ISLNK(info.st_mode) or info.st_uid != os.getuid():
            continue
        if stat.S_ISDIR(info.st_mode):
            shutil.rmtree(target)
        else:
            target.unlink()


def ensure_slot_worktree(pool_root, slot_dir, common_dir, caller_head, genv, deadline):
    verify_safe_slot_dir(pool_root, slot_dir)
    if slot_dir.is_dir() and (slot_dir / ".git").is_file() and not (slot_dir / ".git").is_symlink():
        c1, s_common = git_in(slot_dir, "rev-parse", "--path-format=absolute", "--git-common-dir", env=genv)
        c2, s_gitdir = git_in(slot_dir, "rev-parse", "--path-format=absolute", "--git-dir", env=genv)
        c3, s_head = git_in(slot_dir, "rev-parse", "--verify", "-q", "HEAD", env=genv)
        if not (c1 or c2 or c3) and Path(os.path.realpath(os.fsdecode(s_common.rstrip(b"\n")))) == common_dir:
            slot_gitdir = Path(os.fsdecode(s_gitdir.rstrip(b"\n")))
            clean_stale_slot_gitdir(slot_gitdir, common_dir)
            return s_head.decode().strip(), slot_gitdir
    with lock_file(pool_root / "pool-admin.lock") as admin:
        acquire_blocking(admin, fcntl.LOCK_EX, "pool", deadline)
        verify_safe_slot_dir(pool_root, slot_dir)
        if os.path.lexists(slot_dir):
            if slot_dir.is_dir():
                shutil.rmtree(slot_dir)
            else:
                slot_dir.unlink()
        code, _ = git_in(ROOT, "worktree", "add", "--detach", "--force", str(slot_dir), caller_head, env=genv)
        if code:
            raise OSError(f"git worktree add failed (exit {code})")
    c2, s_gitdir = git_in(slot_dir, "rev-parse", "--path-format=absolute", "--git-dir", env=genv)
    if c2:
        raise OSError("new slot worktree is missing git dir")
    return caller_head, Path(os.fsdecode(s_gitdir.rstrip(b"\n")))


def safe_rel_parts(raw):
    rel = os.fsdecode(raw)
    path = Path(rel)
    parts = path.parts
    if not parts or path.is_absolute() or any(part in ("", ".", "..") for part in parts) or parts[0] == ".git":
        raise OSError(f"unsafe relative path: {rel}")
    return rel, parts


def remove_slot_entry(slot_dir, parts):
    current = slot_dir
    for part in parts[:-1]:
        current = current / part
        if not os.path.lexists(current):
            return
        if current.is_symlink() or not current.is_dir():
            return
    target = current / parts[-1]
    if not os.path.lexists(target):
        return
    if target.is_symlink() or not target.is_dir():
        target.unlink()
    else:
        shutil.rmtree(target)
    parent = current
    while parent != slot_dir:
        try:
            parent.rmdir()
        except OSError:
            break
        parent = parent.parent


def prepare_slot_parent(slot_dir, parts):
    current = slot_dir
    for part in parts[:-1]:
        current = current / part
        if os.path.lexists(current):
            if current.is_symlink() or not current.is_dir():
                current.unlink()
                current.mkdir()
        else:
            current.mkdir()
    return current / parts[-1]


def sync_slot_tree(pool_root, slot_dir, slot_gitdir, common_dir, slot_head, caller_head, prev_synced, genv):
    verify_safe_slot_dir(pool_root, slot_dir)
    idx_dirty = slot_head != caller_head or git_in(slot_dir, "diff", "--cached", "--quiet", "HEAD", env=genv)[0] != 0
    if idx_dirty:
        if git_in(slot_dir, "update-ref", "--no-deref", "HEAD", caller_head, env=genv)[0]:
            raise OSError("failed to update slot HEAD")
        if git_in(slot_dir, "read-tree", "--reset", caller_head, env=genv)[0]:
            worktrees_dir = Path(os.path.realpath(common_dir)) / "worktrees"
            real_gitdir = Path(os.path.realpath(slot_gitdir))
            idx_file = real_gitdir / "index"
            if real_gitdir.parent == worktrees_dir and idx_file.is_file() and not idx_file.is_symlink():
                idx_file.unlink()
            if git_in(slot_dir, "read-tree", "--reset", caller_head, env=genv)[0]:
                raise OSError("failed to reset slot index")
    listings = [
        git_in(ROOT, "ls-tree", "-r", "--name-only", "-z", "HEAD", env=genv),
        git_in(ROOT, "diff", "--no-renames", "--name-only", "-z", "HEAD", "--", env=genv),
        git_in(ROOT, "ls-files", "-z", "--others", "--exclude-standard", env=genv),
        git_in(slot_dir, "diff", "--no-renames", "--name-only", "-z", "HEAD", "--", env=genv),
        git_in(slot_dir, "ls-files", "-z", "--others", "--exclude-standard", env=genv),
    ]
    if any(code for code, _ in listings):
        raise OSError("git status listing failed during slot sync")
    head_paths, c_diff, c_untracked, s_diff, s_untracked = (set(split(out)) for _, out in listings)
    prev_set = {os.fsencode(item) for item in prev_synced if isinstance(item, str)}
    to_delete = (s_untracked | (prev_set - head_paths)) - c_untracked - c_diff
    to_sync = set()
    for raw in c_diff | c_untracked | s_diff:
        rel, _ = safe_rel_parts(raw)
        if os.path.lexists(ROOT / rel):
            to_sync.add(raw)
        else:
            to_delete.add(raw)
    for raw in sorted(to_delete, key=lambda item: (-item.count(b"/"), item)):
        _, parts = safe_rel_parts(raw)
        remove_slot_entry(slot_dir, parts)
    for raw in sorted(to_sync):
        rel, parts = safe_rel_parts(raw)
        src = ROOT / rel
        s_info = src.lstat()
        dst = prepare_slot_parent(slot_dir, parts)
        if stat.S_ISLNK(s_info.st_mode):
            if same_tree(src, dst):
                continue
            if os.path.lexists(dst):
                if dst.is_dir() and not dst.is_symlink():
                    shutil.rmtree(dst)
                else:
                    dst.unlink()
            os.symlink(os.readlink(src), dst)
        elif stat.S_ISREG(s_info.st_mode):
            want_exec = bool(s_info.st_mode & 0o100)
            if same_tree(src, dst):
                d_info = dst.lstat()
                if bool(d_info.st_mode & 0o100) != want_exec:
                    os.chmod(dst, 0o755 if want_exec else 0o644)
                continue
            if dst.is_dir() and not dst.is_symlink():
                shutil.rmtree(dst)
            fd, tmp_name = tempfile.mkstemp(prefix=".af-sync-", dir=dst.parent)
            try:
                with src.open("rb") as reader, os.fdopen(fd, "wb") as writer:
                    shutil.copyfileobj(reader, writer, 65536)
                os.chmod(tmp_name, 0o755 if want_exec else 0o644)
                os.replace(tmp_name, dst)
            except BaseException:
                try:
                    os.unlink(tmp_name)
                except OSError:
                    pass
                raise
        else:
            raise OSError(f"unsupported file type: {rel}")
    if idx_dirty:
        git_in(slot_dir, "update-index", "-q", "--refresh", env=genv)
    return sorted(os.fsdecode(item) for item in c_untracked)


def work_tree_hash(repo_root, genv):
    base = ["-c", "core.fsmonitor=false", "-c", "core.splitIndex=false"]
    c1, idx_out = git_in(repo_root, *base, "rev-parse", "--path-format=absolute", "--git-path", "index", env=genv)
    c2, obj_out = git_in(repo_root, *base, "rev-parse", "--path-format=absolute", "--git-path", "objects", env=genv)
    if c1 or c2:
        return None
    idx_path = os.fsdecode(idx_out.rstrip(b"\n"))
    obj_path = os.fsdecode(obj_out.rstrip(b"\n"))
    with tempfile.TemporaryDirectory(prefix="af-dev-check-tree-") as tmp:
        tmp_idx = os.path.join(tmp, "index")
        tmp_obj = os.path.join(tmp, "objects")
        os.mkdir(tmp_obj)
        env = dict(genv, GIT_INDEX_FILE=tmp_idx, GIT_OBJECT_DIRECTORY=tmp_obj,
                   GIT_ALTERNATE_OBJECT_DIRECTORIES=obj_path)
        if os.path.isfile(idx_path):
            shutil.copy2(idx_path, tmp_idx)
        elif git_in(repo_root, *base, "read-tree", "HEAD", env=env)[0]:
            return None
        if git_in(repo_root, *base, "add", "-A", env=env)[0]:
            return None
        c3, tree_out = git_in(repo_root, *base, "write-tree", env=env)
        if c3:
            return None
        return tree_out.decode().strip()


def prepare_pool_slot(stack, task, args, directory, deadline):
    if task not in POOL_TASKS or directory is None:
        return ROOT, None, None
    info, reason = pool_eligibility(args, directory)
    if reason is not None:
        return ROOT, None, reason
    opened = []
    slot_stack = ExitStack()
    try:
        pool_root = ensure_safe_pool_root(info["pool_root"])
        order = rank_slots(pool_root, info["count"], info["caller"], info["head"], info["genv"])
        for idx in order:
            opened.append((idx, lock_file(pool_root / f"slot-{idx}.lock")))
        won = acquire_any([handle for _, handle in opened], "pool", deadline)
        chosen = None
        for idx, handle in opened:
            if handle is won:
                chosen = idx
                slot_stack.enter_context(handle)
            else:
                handle.close()
        opened.clear()
        slot_dir = pool_root / f"slot-{chosen}"
        slot_head, slot_gitdir = ensure_slot_worktree(
            pool_root, slot_dir, info["common_dir"], info["head"], info["genv"], deadline
        )
        prev_synced = read_slot_meta(pool_root, chosen).get("synced", [])
        synced = sync_slot_tree(
            pool_root, slot_dir, slot_gitdir, info["common_dir"], slot_head, info["head"], prev_synced, info["genv"]
        )
        write_slot_meta(pool_root, chosen, {"caller": info["caller"], "head": info["head"], "synced": synced})
        caller_tree = work_tree_hash(ROOT, info["genv"])
        slot_tree = work_tree_hash(slot_dir, info["genv"])
        if not caller_tree or caller_tree != slot_tree:
            slot_stack.close()
            return ROOT, None, "tree hash mismatch"
        stack.enter_context(slot_stack)
        return slot_dir, {
            "pool_root": pool_root,
            "slot_dir": slot_dir,
            "slot_gitdir": slot_gitdir,
            "slot_idx": chosen,
            "common_dir": info["common_dir"],
            "caller": info["caller"],
            "head": info["head"],
            "tree": caller_tree,
            "genv": info["genv"],
            "synced_at": time.monotonic(),
        }, None
    except TimeoutError:
        for _, handle in opened:
            handle.close()
        slot_stack.close()
        raise
    except (OSError, ValueError) as exc:
        for _, handle in opened:
            handle.close()
        slot_stack.close()
        return ROOT, None, str(exc)


def pool_plan_fields(steps):
    pooled = next(((task, step_args) for task, step_args in steps
                   if task in POOL_TASKS and TASKS[task][1] is not None), None)
    if pooled is None:
        return {"caller": str(ROOT)}
    task, step_args = pooled
    info, reason = pool_eligibility(step_args, TASKS[task][1])
    if reason is not None:
        return {"caller": str(ROOT), "slot": None, "pool_fallback": reason}
    pool_root = Path(os.path.realpath(info["pool_root"])) if info["pool_root"].exists() else info["pool_root"]
    order = (rank_slots(pool_root, info["count"], info["caller"], info["head"], info["genv"])
             if pool_root.is_dir() else list(range(1, info["count"] + 1)))
    return {"caller": str(ROOT), "slot": str(pool_root / f"slot-{order[0]}")}


def report(**fields):
    print(json.dumps({"event": "af-dev-check", "timestamp": int(time.time()), **fields}),
          file=sys.stderr, flush=True)


def run(task, args, wait, parallel, folder=Path("/tmp"), force=False, spent=None, require_passed=False):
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
            record, key = reserve(stack, folder, task, args, tools, start + wait, require_passed=require_passed)
            if record and force:
                clear(record)
            elif record and passed(record):
                waited = round(time.monotonic() - start, 3)
                if spent is not None:
                    spent.append(waited)
                report(task=task, lane=lane, cached=True, exit=0, wait_s=waited)
                return 0
            work_root, pool_state, pool_fallback = prepare_pool_slot(stack, task, args, directory, start + wait)
            observe_dest = None
            if gpui_observe_required(task, args):
                observe_dest = gpui_observe_dest(work_root)
                lock = stack.enter_context(lock_file(observe_dest.with_name(f"{observe_dest.name}.lock")))
                acquire_blocking(lock, fcntl.LOCK_EX, "gpui-observe", start + wait)
            level, shared = admit(stack, folder, lane, parallel, start + wait, scope=client_scope(task))
        except TimeoutError as exc:
            report(task=task, waiting_for=str(exc), wait_s=round(time.monotonic() - start, 3), exit=75)
            return 75
        admitted = time.monotonic()
        if spent is not None:
            spent.append(admitted - start)
        if pool_state is not None and admitted - pool_state["synced_at"] > 0.05:
            fresh_tree = work_tree_hash(ROOT, pool_state["genv"])
            if fresh_tree != pool_state["tree"]:
                try:
                    if not fresh_tree:
                        raise OSError("tree hash mismatch")
                    c_head, head_out = git_in(ROOT, "rev-parse", "--verify", "-q", "HEAD", env=pool_state["genv"])
                    if c_head:
                        raise OSError("no HEAD commit")
                    fresh_head = head_out.decode().strip()
                    prev_synced = read_slot_meta(pool_state["pool_root"], pool_state["slot_idx"]).get("synced", [])
                    synced = sync_slot_tree(
                        pool_state["pool_root"], pool_state["slot_dir"], pool_state["slot_gitdir"],
                        pool_state["common_dir"], pool_state["head"], fresh_head, prev_synced, pool_state["genv"],
                    )
                    write_slot_meta(pool_state["pool_root"], pool_state["slot_idx"],
                                    {"caller": pool_state["caller"], "head": fresh_head, "synced": synced})
                    if work_tree_hash(pool_state["slot_dir"], pool_state["genv"]) != fresh_tree:
                        raise OSError("tree hash mismatch")
                    pool_state["head"] = fresh_head
                    pool_state["tree"] = fresh_tree
                except (OSError, ValueError) as exc:
                    if observe_dest is None:
                        work_root = ROOT
                        pool_state = None
                        pool_fallback = str(exc)
                    else:
                        raise
        if pool_fallback is not None:
            print(f"dev-check: pool fallback ({pool_fallback}); running in {ROOT}", file=sys.stderr, flush=True)
        if record and fingerprint(task, args, tools, require_passed=require_passed) != key:
            record = None
        extra = (gpui_observe_args(observe_dest, env, work_root)
                 if observe_dest is not None else server_test_features(task, args))
        code, rss, cpu, out = execute(command + extra + args, work_root / directory if directory else None, env,
                                      capture_stdout=require_passed)
        if require_passed and code == 0:
            missing = missing_passed_filters(out, args)
            if missing:
                print(
                    f"dev-check: server test step passed 0 tests for filters: {', '.join(missing)}",
                    file=sys.stderr, flush=True,
                )
                code = 1
            elif passed_test_count(out) == 0:
                print("dev-check: server test step passed 0 tests", file=sys.stderr, flush=True)
                code = 1
        if record and code == 0 and fingerprint(task, args, tools, require_passed=require_passed) == key:
            mark(record)
        if lane == "rust" and work_root != ROOT:
            try:
                for profile in cache_profiles(work_root):
                    os.utime(profile)
            except OSError:
                pass
    extra_report = {}
    if pool_state is not None:
        extra_report = {"caller": str(ROOT), "slot": str(pool_state["slot_dir"])}
    elif pool_fallback is not None:
        extra_report = {"caller": str(ROOT), "slot": None, "pool_fallback": pool_fallback}
    report(task=task, lane=lane, cached=False, shared=shared, pressure=level, exit=code,
           wait_s=round(admitted - start, 3), run_s=round(time.monotonic() - admitted, 3),
           cpu_s=cpu, max_rss_bytes=rss, **extra_report)
    if lane == "rust":
        start_sweep()
    return code


def run_changed(args, wait, force):
    files = changed_files(args[0] if args else "origin/main")
    steps, server = select_changed(files)
    tasks = list(dict.fromkeys(task for task, _ in steps))
    print(json.dumps({
        "event": "af-dev-check-plan",
        "timestamp": int(time.time()),
        "mode": "changed",
        "scope": "targeted",
        "files": len(files),
        "tasks": tasks,
        "steps": [{"task": task, "args": step_args} for task, step_args in steps],
        "skipped_full_server": True,
        "check_only": server["check_only"],
        "unmatched_server_files": server["unmatched"],
        "full_test_needed": bool(server["full_reasons"]),
        "full_test_reasons": server["full_reasons"],
        "tool_tests": server["tool_tests"],
        "merge_command": MERGE_COMMAND,
        **pool_plan_fields(steps),
    }), file=sys.stderr, flush=True)
    client_only = bool(steps) and all(TASKS[task][0] == "client" for task, _ in steps)
    if files and not steps and not all(is_doc_file(path) for path in files):
        print(f"dev-check: no checks ran for changed files (확인한 것이 없음); run {MERGE_COMMAND}",
              file=sys.stderr, flush=True)
        return 1
    spent = []
    for task, step_args in steps:
        extra = {"require_passed": True} if task == "server" else {}
        code = run(task, step_args, max(0, wait - sum(spent)), client_only, force=force, spent=spent, **extra)
        if code:
            return code
    return 0


def run_changed_full(args, wait, force):
    files = changed_files(args[0] if args else "origin/main")
    plan = select(files)
    steps = [(task, CHANGED_ARGS.get(task, [])) for task in plan]
    print(json.dumps({
        "event": "af-dev-check-plan",
        "timestamp": int(time.time()),
        "mode": "changed-full",
        "scope": "full",
        "files": len(files),
        "tasks": plan,
        "skipped_full_server": False,
        **pool_plan_fields(steps),
    }), file=sys.stderr, flush=True)
    spent = []
    for task, step_args in steps:
        code = run(task, step_args, max(0, wait - sum(spent)), False, force=force, spent=spent)
        if code:
            return code
    return 0


def main():
    commands = [*TASKS, "changed", "changed-full"]
    parser = argparse.ArgumentParser(allow_abbrev=False)
    parser.add_argument("--wait", type=int, default=1800)
    parser.add_argument("--parallel", action="store_true")
    parser.add_argument("--force", action="store_true")
    parser.add_argument("command", nargs=argparse.REMAINDER, metavar="TASK", help=", ".join(commands))
    opts = parser.parse_args()
    if opts.command in (["sweep"], ["sweep", "--automatic"]):
        try:
            sweep(automatic=len(opts.command) == 2)
            return 0
        except (OSError, ValueError) as exc:
            print(f"dev-check: {exc}", file=sys.stderr)
            return 1
    if not opts.command or opts.command[0] not in commands:
        parser.error("expected one of " + ", ".join(commands))
    task, *args = opts.command
    if opts.wait < 0:
        parser.error("--wait must not be negative")
    if task in ("changed", "changed-full"):
        if opts.parallel or len(args) > 1:
            parser.error(f"{task} takes at most one base ref and runs without --parallel")
        if args and args[0].startswith("-"):
            parser.error(f"put options before {task}; the base ref must not start with -")
        try:
            runner = run_changed if task == "changed" else run_changed_full
            return runner(args, opts.wait, opts.force)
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
