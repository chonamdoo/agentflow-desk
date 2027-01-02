import argparse
import fcntl
import fnmatch
import hashlib
import json
import math
import os
import re
from datetime import date, timedelta
from pathlib import Path
import shutil
import signal
import stat
import statistics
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
    "check": ("rust", None, ["cargo", "check"]),
    "core": ("rust", "core", ["cargo", "test", "--locked"]),
    "core-build": ("rust", "core", ["cargo", "build", "--locked", "--release"]),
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
    "core": ("core",),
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
CAPABILITY_GAP_CRATE = "af-desk-providers"
CAPABILITY_GAP_FILTER = "providers::capability_gaps::"
CAPABILITY_GAP_INPUTS = (
    "tools/provider-capability-gaps.txt",
    "server-rs/crates/af-desk-server/src/providers",
    "server-rs/crates/af-desk-server/src/agy_account.rs",
    "server-rs/crates/af-protocol/src/provider_login.rs",
    "server-rs/crates/af-protocol/src/session_todos.rs",
    "server-rs/crates/af-policy/src/providers.rs",
)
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
CORE_PYTEST_COMMAND = ("python3 tools/dev-check.py core-build && "
                       "(cd core && uv run --project tests --locked pytest -q -p no:cacheprovider)")
CORE_PYTEST_INPUTS = (".py", "core/pytest.ini", "core/tests/pyproject.toml", "core/tests/uv.lock")

CHANGED_ARGS = {"android": ["testDebugUnitTest", ":core:agui:test", ":core:model:test", ":domain:test"]}

TOOLCHAINS = {
    "web": [["node", "--version"], ["pnpm", "--version"]],
    "web-shared": [["node", "--version"], ["pnpm", "--version"]],
    "ios": [["swift", "--version"], ["xcodebuild", "-version"]],
    "android": [["java", "-version"]],
    "gpui": [["rustc", "-vV"], ["cargo", "-V"]],
    "server": [["rustc", "-vV"], ["cargo", "-V"]],
    "core": [["rustc", "-vV"], ["cargo", "-V"]],
}

VOLATILE_ENV = {"PWD", "OLDPWD", "SHLVL", "_", "COLUMNS", "LINES", "WINDOWID", "AF_DESK_CHECK_ACTIVE",
                "AF_DEV_CHECK_METRICS_OFF",
                "CARGO_INCREMENTAL", "CARGO_BUILD_JOBS", "CARGO_TARGET_DIR",
                "CARGO_PROFILE_DEV_CODEGEN_UNITS", "CARGO_PROFILE_TEST_CODEGEN_UNITS",
                "CARGO_PROFILE_DEV_INCREMENTAL", "CARGO_PROFILE_TEST_INCREMENTAL",
                "CLAUDE_CODE_SESSION_ID", "CLAUDE_PID", "CLAUDE_CODE_MESSAGING_SOCKET",
                "CODEX_THREAD_ID", "CODEX_TOOL_CALL_ID", "ANTIGRAVITY_CONVERSATION_ID", "ANTIGRAVITY_SESSION_ID",
                "SCCACHE_DIR", "SCCACHE_CACHE_SIZE", "SCCACHE_IDLE_TIMEOUT",
                "SCCACHE_LOG", "SCCACHE_ERROR_LOG", "SCCACHE_SERVER_PORT",
                "SCCACHE_BASEDIRS", "SCCACHE_BASEDIRS_VERBATIM_ENV_DEPS"}
VOLATILE_ENV_PREFIXES = ("TERM", "SSH_", "TMUX", "T3_", "T3CODE_", "OTEL_", "VSCODE_", "ITERM_", "XPC_")
GIT_SHIM = "/usr/bin/git"
XCRUN_BIN = "/usr/bin/xcrun"
_DIRECT_GIT_UNSET = object()
_DIRECT_GIT = _DIRECT_GIT_UNSET

SCCACHE_TASKS = ("server", "server-check", "gpui", "build", "check", "core")
RUSTC_WRAPPER_SCRIPT = "tools/rustc-wrapper/sccache"
RUSTC_THREADS = 8
MAX_BUILD_JOBS = 12
BUILD_SWITCHES = ("--lib", "--locked", "--offline", "--frozen", "-q", "--quiet", "-v", "--verbose",
                  "--all-features", "--no-default-features")
BUILD_VALUE_FLAGS = ("-p", "--package", "--bin", "--profile", "--manifest-path", "--target-dir", "--target",
                     "-F", "--features", "--message-format", "--color")
UNOPTIMIZED_LINTS = ("af-adr-lint", "af-arch-lint")
LEAF_INCREMENTAL_TASKS = ("server", "server-check", "gpui", "check")
NAMED_TARGET_TASKS = ("build", "check")
UNSTRIPPED_TASKS = ("server", "server-check", "build", "check")
LEAF_PACKAGE_RE = re.compile(r"^[A-Za-z0-9_-]+$")
NIGHTLY_TASKS = ("server", "server-check", "gpui")
CORE_TASKS = ("core", "core-build")
CORE_EMBEDDED_ASSETS = "core/assets"
CORE_REVIEW_SCHEMAS = "core/assets/schemas"
COUNTED_TASKS = ("server", "gpui", "core")
ISOLATED_TASKS = (*NIGHTLY_TASKS, "check", "core")
NIGHTLY_THREADS_CAP = 8
NIGHTLY_TOOLCHAIN_RE = re.compile(r"^[A-Za-z0-9._-]+$")
NIGHTLY_DATE_SUFFIX_RE = re.compile(r"^\d{4}-\d{2}-\d{2}(?:-|$)")
CLASS_B_ENV = "AFDESK_B_OFF"
CLASS_B_ALT_ENV = "AF_B_OFF"
UNSHIP_TRIGGER = (
    "Remove sccache wrapper, leaf incremental config, tools/rustc-wrapper, and nightly -Zthreads opt-in "
    "when Cargo natively shares non-incremental external crate artifacts across worktrees "
    "and stabilizes parallel frontend threads."
)

STATE_TASKS = ("server", "gpui")

EXTRA_FILES = {"android": ["mobile/android/local.properties"]}

TTL = 86400

RUST_SLOT_CPUS = 4
RUST_SLOT_BYTES = 10 * 2**30
SYSTEM_BYTES = 8 * 2**30

GALLERY_TARGET = "experiments/desk-gpui/target/gallery"
RUST_TARGETS = ("server-rs/target", "experiments/desk-gpui/target", "core/target",
                f"{GALLERY_TARGET}/observe-target", f"{GALLERY_TARGET}/base-observe-target")
CACHE_FOLDERS = ("incremental", "deps")
SWEEP_EVERY = 1800
CACHE_IDLE = 12 * 3600
CACHE_GRACE = 3600
CACHE_BUDGET = 60 * 2**30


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


def check_cargo_config(base, value):
    source = base / value
    if "=" not in value or (len(os.fsencode(value)) <= 255 and source.is_file()):
        config = tomllib.loads(source.read_text(encoding="utf-8"))
    else:
        config = tomllib.loads(value)
    build = config.get("build", {})
    if not isinstance(build, dict) or "target-dir" in build or "build-dir" in build or "include" in config:
        raise ValueError("Cargo output paths in --config are not supported; use --target-dir")


def explicit_target_dir(args, base):
    flags = args[:args.index("--")] if "--" in args else args
    found = None
    it = iter(flags)
    for flag in it:
        if flag == "--config":
            check_cargo_config(base, next(it, ""))
        elif flag.startswith("--config="):
            check_cargo_config(base, flag.split("=", 1)[1])
        elif flag == "--target-dir":
            value = next(it, "")
            if value:
                found = value
        elif flag.startswith("--target-dir="):
            value = flag.split("=", 1)[1]
            if value:
                found = value
        elif flag in CARGO_VALUE_FLAGS:
            next(it, None)
    return found


def build_workspace(args, cwd):
    manifest = None
    it = iter(args)
    for flag in it:
        if flag == "--manifest-path":
            manifest = next(it, "")
        elif flag.startswith("--manifest-path="):
            manifest = flag.split("=", 1)[1]
        elif flag in CARGO_VALUE_FLAGS:
            next(it, None)
    start = Path(os.path.abspath(cwd / manifest)).parent if manifest else cwd
    return workspace_for(start, (folder / "Cargo.toml" for folder in (start, *start.parents)
                                 if (folder / "Cargo.toml").is_file()))


def workspace_for(start, manifests):
    package = None
    for manifest in manifests:
        folder = manifest.parent
        package = package or folder
        workspace = tomllib.loads(manifest.read_text(encoding="utf-8")).get("workspace")
        if workspace is None:
            continue
        excluded, listed = (any(package.is_relative_to(folder / path) for path in workspace.get(key, ()))
                            for key in ("exclude", "members"))
        if listed or not excluded:
            return folder
    return package or start


def check_path_args(args, cwd):
    paths = {}
    rest = []
    it = iter(args)
    for flag in it:
        if flag == "--":
            rest.extend([flag, *it])
            break
        name, joined, value = flag.partition("=")
        if flag.startswith("-m"):
            name = "--manifest-path"
            joined = flag[2:]
            value = joined.removeprefix("=")
        if name not in ("--manifest-path", "--target-dir", "--config"):
            rest.append(flag)
            continue
        if not joined:
            value = next(it, "")
        if not value or value.startswith("-"):
            raise ValueError(f"check requires a value for {name}")
        if name == "--config":
            check_cargo_config(cwd, value)
            rest.extend([name, value])
        elif name in paths:
            raise ValueError(f"duplicate {name}")
        else:
            paths[name] = cwd / value
    return paths, rest


def resolve_and_verify_check_paths(args, env):
    root = ROOT.resolve()
    cwd = Path.cwd()
    paths, rest = check_path_args(args, cwd)

    def verify(path, label):
        resolved = Path(os.path.realpath(path))
        pending = [path, resolved]
        seen = set()
        while pending:
            candidate = pending.pop()
            if not candidate.is_relative_to(root) or not Path(os.path.abspath(candidate)).is_relative_to(root):
                raise ValueError(f"check {label} must stay inside the current worktree: {candidate}")
            for folder in (candidate, *candidate.parents):
                if folder == root or folder in seen:
                    break
                seen.add(folder)
                if folder.is_symlink():
                    pending.append(folder.parent / folder.readlink())
                elif folder.name == "..":
                    pending.append(Path(os.path.realpath(folder)))
                elif os.path.lexists(folder / ".git"):
                    raise ValueError(f"check refuses a nested git worktree for {label}: {folder}")
        if resolved.is_symlink():
            raise ValueError(f"check refuses a symlink loop for {label}: {path}")
        return resolved

    def checked_manifest(path):
        resolved = verify(path, "manifest")
        if path.name != "Cargo.toml" or resolved.name != "Cargo.toml" or not resolved.is_file():
            raise ValueError(f"check manifest must be an existing Cargo.toml file: {path}")
        return resolved

    def manifests_above(start):
        for folder in (start, *start.parents):
            if not folder.is_relative_to(root):
                break
            candidate = folder / "Cargo.toml"
            if os.path.lexists(candidate):
                yield checked_manifest(candidate)

    if "--manifest-path" in paths:
        manifest = checked_manifest(paths["--manifest-path"])
    else:
        manifest = next(manifests_above(verify(cwd, "workspace")), None)
        if manifest is None:
            raise ValueError(f"check requires a Cargo.toml workspace: {cwd}")
    workspace = workspace_for(manifest.parent, manifests_above(manifest.parent))
    workspace = verify(workspace, "workspace")
    targets = [paths["--target-dir"]] if "--target-dir" in paths else []
    targets.extend(cwd / env[key] for key in ("CARGO_TARGET_DIR", "CARGO_BUILD_TARGET_DIR") if env.get(key))
    verified_targets = [verify(path, "target") for path in targets]
    target = verified_targets[0] if verified_targets else verify(workspace / "target", "target")
    build = verify(target / ".af-dev-check", "build directory")
    if env.get("CARGO_BUILD_BUILD_DIR") and verify(cwd / env["CARGO_BUILD_BUILD_DIR"], "build directory") != build:
        raise ValueError("dev-check manages the build directory; unset CARGO_BUILD_BUILD_DIR and use --target-dir")
    return workspace, target, ["--manifest-path", str(manifest), *rest]


def rust_target_scope(task, env=None, args=()):
    if TASKS[task][0] != "rust":
        return None
    directory = TASKS[task][1]
    base = ROOT / directory if directory else Path.cwd()
    source = os.environ if env is None else env
    if task == "check":
        _, target, _ = resolve_and_verify_check_paths(args, source)
        return str(target), "rust-target"
    explicit = explicit_target_dir(args, base) or source.get("CARGO_TARGET_DIR") or source.get("CARGO_BUILD_TARGET_DIR")
    workspace = base if directory else build_workspace(args, base)
    target = os.path.realpath(base / explicit if explicit else workspace / "target")
    build_dir = source.get("CARGO_BUILD_BUILD_DIR")
    if task in ISOLATED_TASKS and build_dir and os.path.realpath(base / build_dir) != str(Path(target) / ".af-dev-check"):
        raise ValueError("dev-check manages the build directory; unset CARGO_BUILD_BUILD_DIR and use --target-dir")
    return target, "rust-target"


def check_target_owner(task, scope, *, claim=True, workspace=None):
    target = Path(scope[0])
    workspace = workspace or (ROOT / (TASKS[task][1] or "")).resolve()
    marker = target / ".af-dev-check-worktree"
    owner = hashlib.sha256(os.fsencode(ROOT.resolve())).hexdigest()
    if marker.is_symlink():
        raise ValueError(f"unsafe workspace marker: {marker}")
    if marker.exists():
        if not marker.is_file() or marker.stat().st_size != len(owner) or marker.read_bytes() != owner.encode():
            raise ValueError(f"Cargo target belongs to another workspace or has an invalid marker: {marker}; choose an empty CARGO_TARGET_DIR or --target-dir for server/gpui")
        return
    if target != workspace / "target" and target.exists() and any(target.iterdir()):
        raise ValueError(f"unverified Cargo target: {target}; use the workspace target or an empty CARGO_TARGET_DIR")
    if not claim:
        return
    target.mkdir(parents=True, exist_ok=True)
    with tempfile.NamedTemporaryFile(dir=target) as stamp:
        stamp.write(owner.encode("ascii"))
        stamp.flush()
        try:
            os.link(stamp.name, marker)
        except OSError as exc:
            raise ValueError(f"cannot claim {target}: {exc}. Choose an empty CARGO_TARGET_DIR on a filesystem with hard link support") from exc


def scope_lock_path(folder, lane, scope):
    if lane == "client":
        return client_scope_lock_path(folder, scope)
    target, label = scope
    digest = hashlib.sha256(os.path.realpath(target).encode()).hexdigest()[:16]
    return folder / f"af-desk-{os.getuid()}-{label}-{digest}.lock"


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
    if scope is not None:
        _, label = scope
        reason = f"client-{label}" if lane == "client" else label
        scope_handle = stack.enter_context(lock_file(scope_lock_path(folder, lane, scope)))
        acquire_blocking(scope_handle, fcntl.LOCK_EX, reason, deadline)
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


def cargo_build_jobs(parallel, cpus=None, slots=None):
    if not parallel:
        return "6"
    total_cpus = os.cpu_count() or 1 if cpus is None else cpus
    slot_count = LANE_SLOTS.get("rust", 1) if slots is None else slots
    return str(min(6, max(2, total_cpus // max(1, slot_count))))


def claim_job_slot(stack, folder):
    others = 0
    claimed = False
    for number in range(1, LANE_SLOTS.get("rust", 1) + 1):
        handle = stack.enter_context(lock_file(folder / f"af-desk-{os.getuid()}-rust-jobs-{number}.lock"))
        try:
            fcntl.flock(handle, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            others += 1
            continue
        if claimed:
            fcntl.flock(handle, fcntl.LOCK_UN)
        claimed = True
    return others + 1


def idle_build_jobs(running, cpus=None):
    total = (os.cpu_count() or 1) if cpus is None else cpus
    return str(max(int(cargo_build_jobs(True, cpus=total)), min(MAX_BUILD_JOBS, total // running)))


def has_glob(value):
    return any(ch in value for ch in "*?[")


def android_exclusive_arg(arg):
    lower = arg.lower()
    if any(token in lower for token in ("connected", "devicecheck", "alldevicescheck", "install", "uninstall")):
        return True
    return lower == "cat" or lower.endswith(":cat")


def parallel_build_refusal(args):
    has_package = has_target = False
    it = iter(args)
    for flag in it:
        if flag in BUILD_SWITCHES:
            has_target = has_target or flag == "--lib"
            continue
        name, joined, value = flag.partition("=")
        if name not in BUILD_VALUE_FLAGS:
            return f"{name} is not allowed"
        if not joined:
            value = next(it, "")
        if not value or value.startswith("-"):
            return f"{name} has no value"
        if name in ("-p", "--package", "--bin") and has_glob(value):
            return f"{name} {value} is a glob"
        if name == "--profile" and value != "dev":
            return f"--profile {value} is not dev"
        has_package = has_package or name in ("-p", "--package")
        has_target = has_target or name == "--bin"
    missing = [text for found, text in ((has_package, "no -p/--package"), (has_target, "no --bin <name> or --lib"))
               if not found]
    return " and ".join(missing) or None


def parallel_eligible(task, args, in_changed=False):
    lane = TASKS[task][0]
    if lane == "client":
        if task == "android":
            it = iter(args)
            for arg in it:
                if arg == "--tests":
                    next(it, None)
                    continue
                if not arg.startswith("-") and android_exclusive_arg(arg):
                    return False
        return True
    if task in NAMED_TARGET_TASKS:
        return parallel_build_refusal(args) is None
    flags = args[:args.index("--")] if "--" in args else args
    if {"--workspace", "--all", "--all-targets"}.intersection(flags):
        return False
    skip_values = {"-p", "--package", "--exclude", "--manifest-path", "--bin", "--example", "--bench",
                   "--features", "--target", "--profile"}
    if task in COUNTED_TASKS:
        if {"--tests", "--bins", "--examples", "--benches"}.intersection(flags):
            return False
        has_lib = False
        test_names = []
        it = iter(flags)
        for flag in it:
            if flag == "--lib":
                has_lib = True
            elif flag == "--test":
                value = next(it, "")
                if not value or has_glob(value):
                    return False
                test_names.append(value)
            elif flag.startswith("--test="):
                value = flag.split("=", 1)[1]
                if not value or has_glob(value):
                    return False
                test_names.append(value)
            elif flag in skip_values:
                next(it, None)
        if in_changed and task == "server" and test_names:
            return False
        return has_lib or bool(test_names)
    if task == "server-check":
        packages = []
        it = iter(flags)
        for flag in it:
            if flag in ("-p", "--package"):
                value = next(it, "")
                if not value or has_glob(value):
                    return False
                packages.append(value)
            elif flag.startswith("--package="):
                value = flag.split("=", 1)[1]
                if not value or has_glob(value):
                    return False
                packages.append(value)
            elif flag.startswith("-p") and len(flag) > 2:
                value = flag[2:]
                if has_glob(value):
                    return False
                packages.append(value)
            elif flag in skip_values:
                next(it, None)
        return bool(packages)
    return False


def is_volatile_env(name):
    return name in VOLATILE_ENV or name.startswith(VOLATILE_ENV_PREFIXES)


def resolve_git():
    global _DIRECT_GIT
    if shutil.which("git") != GIT_SHIM or sys.platform != "darwin":
        return "git"
    if _DIRECT_GIT is _DIRECT_GIT_UNSET:
        resolved = None
        if os.access(XCRUN_BIN, os.X_OK):
            try:
                done = subprocess.run([XCRUN_BIN, "-f", "git"], stdout=subprocess.PIPE,
                                      stderr=subprocess.DEVNULL, stdin=subprocess.DEVNULL,
                                      timeout=5, text=True)
                candidate = done.stdout.strip()
                if (done.returncode == 0 and candidate and candidate != GIT_SHIM
                        and os.path.isfile(candidate) and os.access(candidate, os.X_OK)):
                    resolved = candidate
            except (OSError, subprocess.SubprocessError):
                resolved = None
        _DIRECT_GIT = resolved
    return _DIRECT_GIT or "git"


def git(*args, feed=b""):
    try:
        done = subprocess.run([resolve_git(), "-C", str(ROOT), "--no-optional-locks", "-c", "core.quotepath=off",
                               "-c", "core.fileMode=true", *args],
                              input=feed, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL)
    except OSError:
        return 127, b""
    return done.returncode, done.stdout


def class_b_disabled(env, flag):
    return env.get(flag) == "1" or env.get(CLASS_B_ENV) == "1" or env.get(CLASS_B_ALT_ENV) == "1"


def configure_sccache(task, env):
    if task not in SCCACHE_TASKS:
        return False
    if class_b_disabled(env, "AF_SCCACHE_OFF"):
        if "RUSTC_WRAPPER" not in env:
            env["RUSTC_WRAPPER"] = ""
        return False
    if "RUSTC_WRAPPER" in env:
        return False
    wrapper = shutil.which("sccache", path=env.get("PATH"))
    if not wrapper:
        return False
    env["RUSTC_WRAPPER"] = wrapper
    env.pop("CARGO_BUILD_INCREMENTAL", None)
    env.setdefault("SCCACHE_IGNORE_SERVER_IO_ERROR", "1")
    env.setdefault("CARGO_PROFILE_DEV_INCREMENTAL", "false")
    env.setdefault("CARGO_PROFILE_TEST_INCREMENTAL", "false")
    env.setdefault("CARGO_PROFILE_DEV_CODEGEN_UNITS", "256")
    env.setdefault("CARGO_PROFILE_TEST_CODEGEN_UNITS", "256")
    return True


def configure_rustc_threads(task, args, env):
    script = ROOT / RUSTC_WRAPPER_SCRIPT
    if (task not in NIGHTLY_TASKS or env.get("AF_RUST_NIGHTLY") == "1" or release_profile_requested(args)
            or class_b_disabled(env, "AF_RUSTC_THREADS_OFF") or not script.is_file()):
        return False
    env["AF_SCCACHE_BIN"] = env["RUSTC_WRAPPER"]
    env["AF_RUSTC_WORKSPACE"] = os.path.realpath(ROOT)
    env["AF_RUSTC_THREADS"] = str(RUSTC_THREADS)
    env["RUSTC_WRAPPER"] = str(script)
    return True


def skip_debug_strip(task, env):
    if task in UNSTRIPPED_TASKS and sys.platform == "darwin" and not class_b_disabled(env, "AF_LINKER_OFF"):
        env.setdefault("CARGO_PROFILE_DEV_STRIP", "false")
        env.setdefault("CARGO_PROFILE_TEST_STRIP", "false")


def unoptimized_lint_args(task, args):
    if task not in ("server", "server-check") or release_profile_requested(args):
        return []
    return [part for name in UNOPTIMIZED_LINTS
            for part in ("--config", f'profile.dev.package."{name}".opt-level=0')]


def share_cached_crates(target, env):
    root = os.path.realpath(ROOT)
    target = os.path.realpath(target)
    env.setdefault("SCCACHE_BASEDIRS", root if Path(target).is_relative_to(root) else os.pathsep.join((root, target)))
    env.setdefault("SCCACHE_BASEDIRS_VERBATIM_ENV_DEPS", "CARGO_MANIFEST_DIR,CARGO_MANIFEST_PATH")


def extract_leaf_packages(args):
    flags = args[:args.index("--")] if "--" in args else args
    skip_values = {
        "--exclude", "--manifest-path", "--bin", "--example", "--bench",
        "--test", "--features", "--target", "--profile", "--config",
    }
    packages = []
    seen = set()
    it = iter(flags)
    for flag in it:
        raw = None
        if flag in ("-p", "--package"):
            raw = next(it, "")
        elif flag.startswith("--package="):
            raw = flag.split("=", 1)[1]
        elif flag.startswith("-p") and len(flag) > 2:
            raw = flag[3:] if flag.startswith("-p=") else flag[2:]
        elif flag in skip_values:
            next(it, None)
            continue
        if raw is None or "://" in raw:
            continue
        name = raw.split("@", 1)[0].split(":", 1)[0]
        if LEAF_PACKAGE_RE.fullmatch(name) and name not in seen:
            seen.add(name)
            packages.append(name)
    return packages


def leaf_incremental_args(task, args, env):
    if task not in LEAF_INCREMENTAL_TASKS or env.get("AF_LEAF_INCREMENTAL") != "1":
        return []
    packages = extract_leaf_packages(args)
    if not packages:
        return []
    env.pop("CARGO_INCREMENTAL", None)
    env.pop("CARGO_BUILD_INCREMENTAL", None)
    env["CARGO_PROFILE_DEV_INCREMENTAL"] = "false"
    env["CARGO_PROFILE_TEST_INCREMENTAL"] = "false"
    extra = []
    for pkg in packages:
        extra.extend([
            "--config", f'profile.dev.package."{pkg}".incremental=true',
            "--config", f'profile.test.package."{pkg}".incremental=true',
        ])
    return extra


def release_profile_requested(args):
    flags = args[:args.index("--")] if "--" in args else args
    it = iter(flags)
    for flag in it:
        if flag in ("--release", "-r"):
            return True
        if flag == "--profile":
            if next(it, "") in ("release", "dist"):
                return True
        elif flag.startswith("--profile=") and flag.split("=", 1)[1] in ("release", "dist"):
            return True
    return False


def has_explicit_toolchain(command, args):
    flags = args[:args.index("--")] if "--" in args else args
    return (len(command) > 1 and command[1].startswith("+")) or any(arg.startswith("+") for arg in flags)


def without_zthreads(tokens):
    kept = []
    it = iter(enumerate(tokens))
    for idx, token in it:
        if token.partition("=")[0] == "-Zthreads":
            continue
        if token == "-Z" and idx + 1 < len(tokens) and tokens[idx + 1].partition("=")[0] == "threads":
            next(it)
            continue
        kept.append(token)
    return kept


def has_zthreads(tokens):
    return len(without_zthreads(tokens)) != len(tokens)


def isolate_check_env(args, env):
    env.pop("RUSTC_BOOTSTRAP", None)
    if release_profile_requested(args):
        env.pop("SCCACHE_BASEDIRS", None)
    for key, sep in (("RUSTFLAGS", None), ("CARGO_ENCODED_RUSTFLAGS", "\x1f")):
        if key not in env:
            continue
        tokens = env[key].split(sep)
        kept = without_zthreads(tokens)
        if kept == tokens:
            continue
        if kept:
            env[key] = (sep or " ").join(kept)
        else:
            env.pop(key)


def rustc_host(env):
    try:
        done = subprocess.run(
            ["rustc", "-vV"], stdout=subprocess.PIPE, stderr=subprocess.DEVNULL,
            stdin=subprocess.DEVNULL, env=env, text=True, timeout=15,
        )
    except (OSError, subprocess.SubprocessError):
        return None
    if done.returncode != 0:
        return None
    for line in done.stdout.splitlines():
        if line.startswith("host:"):
            return line.split(":", 1)[1].strip() or None
    return None


def nightly_toolchain_available(tc, env):
    try:
        done = subprocess.run(
            ["rustup", "toolchain", "list"], stdout=subprocess.PIPE, stderr=subprocess.PIPE,
            stdin=subprocess.DEVNULL, env=env, text=True, timeout=15,
        )
    except (OSError, subprocess.SubprocessError):
        return False
    if done.returncode != 0:
        return False
    host = rustc_host(env)
    installed = [line.split()[0] for line in done.stdout.splitlines() if line.strip()]
    for name in installed:
        if name == tc:
            return True
        if not name.startswith(tc + "-"):
            continue
        suffix = name[len(tc) + 1:]
        if NIGHTLY_DATE_SUFFIX_RE.match(suffix):
            continue
        if host is not None and suffix == host:
            return True
    return False


def configure_nightly(task, command, args, env):
    if task not in NIGHTLY_TASKS or env.get("AF_RUST_NIGHTLY") != "1" or release_profile_requested(args):
        return list(command)
    if has_explicit_toolchain(command, args):
        raise ValueError("AF_RUST_NIGHTLY=1 cannot be combined with explicit +toolchain")
    if env.get("RUSTUP_TOOLCHAIN"):
        raise ValueError("AF_RUST_NIGHTLY=1 cannot be combined with RUSTUP_TOOLCHAIN")
    tc = env.get("AF_RUST_NIGHTLY_TOOLCHAIN", "").strip() or "nightly"
    if not NIGHTLY_TOOLCHAIN_RE.fullmatch(tc):
        raise ValueError(f"invalid AF_RUST_NIGHTLY_TOOLCHAIN: {tc}")
    if not nightly_toolchain_available(tc, env):
        raise ValueError(
            f"AF_RUST_NIGHTLY=1 requires rustup toolchain '{tc}'; "
            f"install it with: rustup toolchain install {tc}"
        )
    jobs = env.get("CARGO_BUILD_JOBS", "")
    try:
        parsed_jobs = int(jobs)
    except ValueError:
        parsed_jobs = 1
    threads = max(1, min(parsed_jobs, NIGHTLY_THREADS_CAP))
    thread_flag = f"-Zthreads={threads}"
    if "CARGO_ENCODED_RUSTFLAGS" in env:
        encoded = env["CARGO_ENCODED_RUSTFLAGS"]
        tokens = encoded.split("\x1f") if encoded else []
        if not has_zthreads(tokens):
            env["CARGO_ENCODED_RUSTFLAGS"] = f"{encoded}\x1f{thread_flag}" if encoded else thread_flag
    else:
        existing_flags = env.get("RUSTFLAGS", "").strip()
        if not has_zthreads(existing_flags.split()):
            env["RUSTFLAGS"] = f"{existing_flags} {thread_flag}".strip()
    return [command[0], f"+{tc}", *command[1:]]


def linked_worktrees():
    code, out = git("worktree", "list", "--porcelain", "-z")
    blocks = [] if code else [block.split(b"\0") for block in out.split(b"\0\0") if block]
    return [Path(os.fsdecode(fields[0].removeprefix(b"worktree "))) for fields in blocks[1:]
            if not any(field.split(b" ")[0] == b"locked" for field in fields)]


def cache_locks(profile):
    return tuple(name for name in (".cargo-lock", ".cargo-build-lock", ".cargo-artifact-lock")
                 if (profile / name).is_file() and not (profile / name).is_symlink())


def cache_profiles(root):
    root = Path(os.path.realpath(root))
    folders = [root / name / subdir / profile for name in RUST_TARGETS
               for subdir in ("", ".af-dev-check") for profile in ("debug", "release", "dist")]
    return [folder for folder in folders
            if os.path.realpath(folder) == str(folder) and cache_locks(folder)]


def caches(profile):
    split_layout = profile.parent.name == ".af-dev-check" or (profile / ".cargo-build-lock").is_file()
    names = (*CACHE_FOLDERS, "build") if split_layout else CACHE_FOLDERS
    return [profile / name for name in names if (profile / name).is_dir() and not (profile / name).is_symlink()]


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
        locks = cache_locks(profile)
        if not locks:
            return False
        for name in locks:
            handle = stack.enter_context(lock_file(name, create=False, folder=folder))
            try:
                fcntl.flock(handle, fcntl.LOCK_EX | fcntl.LOCK_NB)
            except BlockingIOError:
                return False
        if root not in linked_worktrees() or time.time() - last_use(profile) <= idle or in_use(root):
            return False
        if (profile not in cache_profiles(root) or cache_locks(profile) != locks
                or not os.path.samestat(os.fstat(folder), profile.stat())):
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


def mod_decls(src, is_root=None):
    text = src.read_text(errors="ignore")
    if is_root is None:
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


INLINE_MOD_TOKEN_RE = re.compile(
    r'(?P<attrs>(?:^[ \t]*#\[[^\]]+\]\s*)*)^[ \t]*(?:pub(?:\s*\([^)]*\))?\s+)?mod\s+(?P<name>[A-Za-z0-9_]+)\s*(?P<delim>[;{])|[{}]',
    re.MULTILINE,
)


def parse_lib_tree_mods(lib_path):
    if not lib_path.is_file():
        return {}
    owned = {}
    root_key = os.path.normpath(lib_path)

    def walk(cur, prefix, cur_feats, is_root=False, seen=None):
        seen = set() if seen is None else seen
        key = os.path.normpath(cur)
        if key in seen or not cur.is_file():
            return
        seen.add(key)
        text = cur.read_text(errors="ignore")
        base = cur.parent if (is_root or cur.name in ("lib.rs", "main.rs", "mod.rs")) else cur.with_suffix("")
        stack = [(0, base, prefix, cur_feats)]
        depth = 0
        for match in INLINE_MOD_TOKEN_RE.finditer(text):
            token = match.group(0)
            if token == "{":
                depth += 1
                continue
            if token == "}":
                while len(stack) > 1 and depth == stack[-1][0]:
                    stack.pop()
                depth = max(0, depth - 1)
                continue
            rel_path, cfgs = None, []
            for raw in ATTR_RE.findall(match.group("attrs")):
                body = raw.strip()
                path_match = ATTR_PATH_RE.fullmatch(body)
                if path_match:
                    rel_path = path_match.group(1)
                elif body.startswith("cfg(") and body.endswith(")"):
                    cfgs.append(body[4:-1])
            mod_name = match.group("name")
            delim = match.group("delim")
            _, cur_base, cur_prefix, parent_feats = stack[-1]
            mod_feats = combine_cfg_features(cfgs, parent_feats)
            next_prefix = (*cur_prefix, mod_name)
            if delim == "{":
                depth += 1
                next_base = Path(os.path.normpath(cur_base / rel_path)) if rel_path is not None else (cur_base / mod_name)
                stack.append((depth, next_base, next_prefix, mod_feats))
                continue
            target = None
            if rel_path is not None:
                cand = Path(os.path.normpath(cur_base / rel_path))
                if not cand.is_file():
                    alt = Path(os.path.normpath(cur.parent / rel_path))
                    if alt.is_file():
                        cand = alt
                if cand.is_file():
                    target = cand
            else:
                for cand in (cur_base / f"{mod_name}.rs", cur_base / mod_name / "mod.rs"):
                    if cand.is_file():
                        target = cand
                        break
            if target is None or os.path.normpath(target) == root_key:
                continue
            try:
                rel_from_root = Path(os.path.normpath(target)).relative_to(os.path.realpath(ROOT)).as_posix()
            except ValueError:
                try:
                    rel_from_root = Path(os.path.normpath(target)).relative_to(ROOT).as_posix()
                except ValueError:
                    continue
            child_feats = file_cfg_features(target, mod_feats)
            owned[rel_from_root] = (next_prefix, child_feats)
            walk(target, next_prefix, child_feats, is_root=False, seen=seen)

    walk(lib_path, (), file_cfg_features(lib_path, ()), is_root=True)
    return owned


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
        if data.get("package", {}).get("autotests", True) and (crate_dir / "tests").is_dir():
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
        standalone_mods = {}
        for rel, (target_name, base_feats) in list(standalone.items()):
            if not rel.endswith("/main.rs"):
                continue
            main_path = crate_dir / rel
            main_feats = file_cfg_features(main_path, base_feats) if base_feats is not None else None
            for target, mod_name, cfgs in mod_decls(main_path, is_root=True):
                try:
                    crel = target.relative_to(crate_dir).as_posix()
                except ValueError:
                    continue
                if crel in standalone:
                    continue
                child_feats = file_cfg_features(target, combine_cfg_features(cfgs, main_feats))
                if child_feats is None:
                    if has_rust_tests(target, None):
                        standalone_mods[crel] = (target_name, mod_name, None)
                elif has_rust_tests(target, child_feats):
                    standalone_mods[crel] = (target_name, mod_name, child_feats)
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
        raw_lib = data.get("lib", {}).get("path")
        if raw_lib:
            lib_path = Path(os.path.normpath(crate_dir / raw_lib))
        else:
            lib_path = crate_dir / "src" / "lib.rs"
        has_lib = lib_path.is_file()
        lib_root_rel = None
        if has_lib:
            try:
                lib_root_rel = lib_path.relative_to(ROOT).as_posix()
            except ValueError:
                try:
                    lib_root_rel = Path(os.path.realpath(lib_path)).relative_to(os.path.realpath(ROOT)).as_posix()
                except ValueError:
                    lib_root_rel = None
        crates[name] = {
            "dir": crate_dir,
            "rel": crate_dir.relative_to(ROOT).as_posix(),
            "deps": deps,
            "rev_deps": set(),
            "has_lib": has_lib,
            "lib_path": lib_path if has_lib else None,
            "lib_root_rel": lib_root_rel,
            "is_custom_lib": bool(raw_lib),
            "owned_files": parse_lib_tree_mods(lib_path) if has_lib else {},
            "suite_target": suite_target,
            "suite_mods": suite_mods,
            "src_mods": parse_src_mods(crate_dir),
            "standalone": standalone,
            "standalone_mods": standalone_mods,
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
    target_hits = []
    lib_hits = []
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
        for target_name, mod_name, req_feats in sorted(
            {
                (target, mod, feats)
                for target, mod, feats in info["standalone_mods"].values()
                if feats is not None
            }
        ):
            if mod_name == stem or mod_name.startswith(stem + "_"):
                target_hits.append((name, target_name, mod_name, req_feats))
        if info["has_lib"]:
            for rel, (parts, req_feats) in sorted(info["src_mods"].items()):
                if not parts or parts[0] == "bin" or req_feats is None:
                    continue
                mod_leaf = parts[-1]
                if mod_leaf == stem + "_tests" or (
                    mod_leaf.startswith(stem + "_") and mod_leaf.endswith("_tests")
                ):
                    if has_rust_tests(info["dir"] / rel, req_feats):
                        lib_hits.append((name, "::".join(parts) + "::", req_feats))
    return suite_hits, standalone_hits, target_hits, lib_hits


def select_server_steps(files):
    server_files = [path for path in files if covers("server-rs", path)]
    checks_gaps = any(covers(prefix, path) for prefix in CAPABILITY_GAP_INPUTS for path in files)
    if not server_files and not checks_gaps:
        return {"steps": [], "check_only": False, "unmatched": [], "full_reasons": []}
    crates = server_workspace()
    by_rel = sorted(((info["rel"], name) for name, info in crates.items()), key=lambda item: -len(item[0]))
    root_to_crate = {}
    file_to_owner = {}
    sharing_crates = {}
    for name, info in sorted(crates.items(), key=lambda item: (not item[1]["is_custom_lib"], item[0])):
        root_rel = info.get("lib_root_rel")
        if root_rel and info["is_custom_lib"]:
            root_to_crate[root_rel] = name
        for owned_rel, (parts, req_feats) in info.get("owned_files", {}).items():
            file_to_owner.setdefault(owned_rel, (name, parts, req_feats))
            sharing_crates.setdefault(owned_rel, set()).add(name)
    direct = set()
    check_all = False
    full_reasons = []
    unmatched = []
    lib_filters = {}
    suite_filters = {}
    target_filters = {}
    standalone = set()
    src_stems = []
    for path in server_files:
        direct |= sharing_crates.get(path, set())
        if path in root_to_crate:
            direct.add(root_to_crate[path])
            full_reasons.append(path)
            continue
        if path in file_to_owner:
            name, parts, req_feats = file_to_owner[path]
            direct.add(name)
            if not parts:
                full_reasons.append(path)
                continue
            if req_feats is None:
                unmatched.append(path)
                full_reasons.append(path)
                continue
            matched_unit = False
            if parts[0] != "bin" and crates[name]["has_lib"]:
                source = ROOT / path
                if has_rust_tests(source, req_feats):
                    lib_filters.setdefault((name, req_feats), set()).add("::".join(parts) + "::")
                    matched_unit = True
            file_path = Path(path)
            stem = file_path.parent.name if file_path.name == "mod.rs" else file_path.stem
            src_stems.append((path, name, stem, matched_unit))
            continue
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
    if checks_gaps and CAPABILITY_GAP_CRATE in crates:
        direct.add(CAPABILITY_GAP_CRATE)
        lib_filters.setdefault((CAPABILITY_GAP_CRATE, ()), set()).add(CAPABILITY_GAP_FILTER)
    check_crates = set(crates) if check_all else reverse_dependents(crates, direct)
    for path, name, stem, matched_unit in src_stems:
        candidates = reverse_dependents(crates, {name})
        suite_hits, standalone_hits, target_hits, lib_hits = (
            ([], [], [], []) if stem == "tests" else match_stem_tests(crates, candidates, stem)
        )
        for target_crate, mod_name, req_feats in suite_hits:
            suite_filters.setdefault((target_crate, req_feats), set()).add(mod_name + "::")
        for target_crate, target_name, req_feats in standalone_hits:
            standalone.add((target_crate, target_name, req_feats))
        for target_crate, target_name, mod_name, req_feats in target_hits:
            target_filters.setdefault((target_crate, target_name, req_feats), set()).add(mod_name + "::")
        for target_crate, mod_filter, req_feats in lib_hits:
            lib_filters.setdefault((target_crate, req_feats), set()).add(mod_filter)
        if not (matched_unit or suite_hits or standalone_hits or target_hits or lib_hits):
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
    for name, target_name, req_feats in sorted(target_filters):
        if (name, target_name, req_feats) in standalone:
            continue
        args = ["-p", name, "--test", target_name]
        if req_feats:
            args += ["--features", ",".join(req_feats)]
        args += ["--", *sorted(target_filters[(name, target_name, req_feats)])]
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
    return path.endswith(".md") and not any(covers(prefix, path) for prefix in (".agent-flow", ".github", CORE_EMBEDDED_ASSETS))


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


def core_pytest_command(files):
    changed = any(covers("core", path) and path.endswith(CORE_PYTEST_INPUTS) for path in files)
    return CORE_PYTEST_COMMAND if changed else None


def core_workspace():
    crates = {}
    for path in sorted((ROOT / "core" / "crates").glob("*/Cargo.toml")):
        data = tomllib.loads(path.read_text())
        name = data.get("package", {}).get("name")
        if name:
            crates[name] = {"dir": path.parent.name, "data": data, "rev_deps": set()}
    for name, info in crates.items():
        tables = [info["data"], *info["data"].get("target", {}).values()]
        for dep in {dep for table in tables for key in ("dependencies", "dev-dependencies", "build-dependencies")
                    for dep in table.get(key, {})}:
            if dep in crates:
                crates[dep]["rev_deps"].add(name)
    return crates


def changed_core_packages(files):
    crates = core_workspace()
    by_dir = {info["dir"]: name for name, info in crates.items()}
    if any(covers(CORE_EMBEDDED_ASSETS, path) for path in files):
        found = {"af-install"} & set(crates)
    else:
        found = set()
    if any(covers(CORE_REVIEW_SCHEMAS, path) for path in files):
        found |= {"af-review"} & set(crates)
    for path in files:
        parts = Path(path).parts
        if len(parts) > 3 and parts[:2] == ("core", "crates") and parts[2] in by_dir:
            found.add(by_dir[parts[2]])
    return sorted(reverse_dependents(crates, found))


def select_changed(files):
    client_tasks = [task for task, prefixes in CHANGED_READS.items()
                    if any(covers(prefix, path) for prefix in prefixes for path in files)]
    server = select_server_steps(files)
    steps = [(task, CHANGED_ARGS.get(task, [])) for task in client_tasks if task != "gpui"]
    steps.extend(server["steps"])
    if "gpui" in client_tasks:
        steps.append(("gpui", CHANGED_ARGS.get("gpui", [])))
    core_packages = changed_core_packages(files)
    if core_packages:
        steps.append(("core", [item for name in core_packages for item in ("-p", name)]))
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
    if task == "server":
        migrations = os.environ.get("AFDESK_MIGRATIONS_DIR", "")
        if migrations:
            default_migrations = ROOT / "server-rs/crates/af-desk-db/migrations"
            if not os.path.isabs(migrations) or os.path.realpath(migrations) != os.path.realpath(default_migrations):
                return False
    if task in COUNTED_TASKS:
        return "--no-run" not in args and "--list" not in args
    return True


def toolchain(task, env=None, args=()):
    directory = ROOT / TASKS[task][1] if TASKS[task][1] else ROOT
    source = os.environ if env is None else env
    commands = TOOLCHAINS.get(task, [])
    if task in NIGHTLY_TASKS and source.get("AF_RUST_NIGHTLY") == "1" and not release_profile_requested(args):
        tc = source.get("AF_RUST_NIGHTLY_TOOLCHAIN", "").strip() or "nightly"
        if NIGHTLY_TOOLCHAIN_RE.fullmatch(tc):
            commands = [["rustc", f"+{tc}", "-vV"], ["cargo", f"+{tc}", "-V"]]
    found = []
    for command in commands:
        try:
            done = subprocess.run(command, cwd=directory, env=source, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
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
    variables = sorted((name, value) for name, value in os.environ.items() if not is_volatile_env(name))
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


def gpui_test_features(task, args):
    if task != "gpui" or not selects_package("desk-gpui", args, TASKS[task][1]):
        return []
    return ["--features", "desk-gpui/test-support"]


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
        elif flag in ("-F", "--features") or flag.startswith(("--features=", "-F")):
            features = next(flags, "") if flag in ("-F", "--features") else flag.split("=", 1)[-1].removeprefix("-F")
            if {"gallery-observe", "desk-gpui/gallery-observe"}.intersection(re.split(r"[,\s]+", features)):
                all_tests = True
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
    return any(
        fnmatch.fnmatchcase(target, name)
        for target in (
            "settings_pane_layout",
            "file_read_boundary_real_server_journey",
            "work_items_real_server_journey",
            "factory_incidents_layout",
        )
        for name in named_tests
    )


def gpui_observe_inputs():
    script = ROOT / GPUI_OBSERVE_SCRIPT
    patch = ROOT / (os.environ.get("GPUI_OBSERVE_PATCH") or GPUI_OBSERVE_PATCH)
    lock = os.environ.get("GPUI_OBSERVE_LOCK")
    inputs = [[str(script), content(script)], [str(patch), content(patch)]]
    if lock:
        inputs.append([str(ROOT / lock), content(ROOT / lock)])
    return inputs


def gpui_observe_dest():
    parent = Path(os.path.realpath(ROOT))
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


def gpui_observe_args(dest, env):
    if dest.is_symlink():
        raise ValueError(f"unsafe gpui-observe directory: {dest}")
    script = ROOT / GPUI_OBSERVE_SCRIPT
    with tempfile.TemporaryDirectory(prefix=f".{dest.name}.tmp-", dir=dest.parent) as tmp:
        stage = Path(tmp) / dest.name
        done = subprocess.run(["sh", str(script), str(stage)], cwd=ROOT, env=env,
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
    material = [task, TASKS[task][2] + list(args), toolchain(task, args=args) if tools is None else tools,
                surroundings(task), head.decode().strip(), hashlib.sha256(index).hexdigest()]
    if task in COUNTED_TASKS:
        material.append([os.path.realpath(ROOT), rust_target_scope(task, args=args)[0], "rust-isolated-build-v3"])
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


CARGO_VALUE_FLAGS = frozenset({
    "-p", "--package", "--exclude", "-m", "--manifest-path", "--bin", "--example",
    "--bench", "--test", "-F", "--features", "--target", "--profile",
    "--config", "-j", "--jobs", "--message-format", "--color",
    "--target-dir", "-Z",
})


def test_filters(args):
    if "--" in args:
        sep = args.index("--")
        before, after = args[:sep], args[sep + 1:]
    else:
        before, after = args, []
    filters = []
    head = iter(before)
    for arg in head:
        if arg in CARGO_VALUE_FLAGS:
            next(head, None)
        elif arg and not arg.startswith("-"):
            filters.append(arg)
            break
    tail = iter(after)
    for arg in tail:
        if arg in ("--test-threads", "--format", "--color", "--skip", "--logfile"):
            next(tail, None)
        elif arg and not arg.startswith("-"):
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


METRICS_SUBDIR = "dev-check-metrics"
METRICS_LAYERS = {
    "server": "server",
    "server-check": "server",
    "gpui": "gpui",
}
METRICS_TASKS = frozenset(TASKS)
METRICS_SCOPES = frozenset({"targeted", "full"})
METRICS_WAITING_FOR = frozenset({
    "rust", "client", "admission", "af-heavy", "gpui-observe",
    "same-check", "rust-target", "client-web", "client-ios", "client-android",
})
METRICS_DAY_RE = re.compile(r"^\d{4}-\d{2}-\d{2}\.jsonl$")
METRICS_TARGET_S = 60.0
METRICS_GAP_FILL_MAX_DAYS = 366
_METRICS_DIR_CACHE = {}
_CURRENT_SCOPE = None
_ACTIVE_CALL = None


def _is_plain_int(value):
    return isinstance(value, int) and not isinstance(value, bool)


def _finite_nonneg(value):
    if isinstance(value, bool) or not isinstance(value, (int, float)):
        return None
    number = float(value)
    if not math.isfinite(number) or number < 0:
        return None
    return round(number, 3)


def _is_within(path, base):
    try:
        Path(os.path.realpath(path)).relative_to(os.path.realpath(base))
        return True
    except ValueError:
        return False


def _infer_scope(task, args):
    if task not in METRICS_LAYERS:
        return None
    flags = args[:args.index("--")] if "--" in args else args
    if {"--workspace", "--all", "--all-targets"}.intersection(flags):
        return "full"
    if parallel_eligible(task, args, in_changed=(task == "server-check")):
        return "targeted"
    if extract_leaf_packages(args):
        return "targeted"
    if task in ("server", "gpui") and test_filters(args):
        return "targeted"
    return "full"


def metrics_dir():
    root = state_root()
    if root is None:
        return None
    root_real = Path(os.path.realpath(root))
    cache_key = (os.path.realpath(ROOT), str(root_real))
    if cache_key in _METRICS_DIR_CACHE:
        return _METRICS_DIR_CACHE[cache_key]
    code, out = git("rev-parse", "--path-format=absolute", "--git-common-dir")
    if code:
        return None
    common = os.fsdecode(out.rstrip(b"\n")).strip()
    if not common:
        return None
    common_real = os.path.realpath(common)
    repo_root = Path(common_real).parent
    if _is_within(root_real, ROOT) or _is_within(root_real, repo_root):
        return None
    project_id = hashlib.sha256(common_real.encode()).hexdigest()[:16]
    resolved = root_real / METRICS_SUBDIR / project_id
    _METRICS_DIR_CACHE[cache_key] = resolved
    return resolved


def _ensure_metrics_dir(target):
    base = target.parent.parent
    try:
        base.mkdir(parents=True, exist_ok=True)
        base_real = Path(os.path.realpath(base))
        base_info = os.stat(base_real)
    except OSError:
        return False
    if not stat.S_ISDIR(base_info.st_mode) or base_info.st_uid != os.getuid():
        return False
    for folder in (base_real / target.parent.name, base_real / target.parent.name / target.name):
        try:
            os.mkdir(folder, 0o700)
        except FileExistsError:
            pass
        info = os.lstat(folder)
        if not stat.S_ISDIR(info.st_mode) or info.st_uid != os.getuid() or info.st_mode & 0o077:
            return False
    return True


def sanitize_metric(entry):
    if not isinstance(entry, dict):
        return None
    task = entry.get("task")
    timestamp = entry.get("timestamp")
    if not isinstance(task, str) or task not in METRICS_TASKS or not _is_plain_int(timestamp):
        return None
    cleaned = {
        "event": "af-dev-check",
        "timestamp": timestamp,
        "task": task,
        "lane": TASKS[task][0],
    }
    scope = entry.get("scope")
    if isinstance(scope, str) and scope in METRICS_SCOPES:
        cleaned["scope"] = scope
    for key in ("cached", "shared", "sccache"):
        if isinstance(entry.get(key), bool):
            cleaned[key] = entry[key]
    for key in ("pressure", "exit", "max_rss_bytes"):
        value = entry.get(key)
        if _is_plain_int(value) and (key == "exit" or value >= 0):
            cleaned[key] = value
    for key in ("wait_s", "run_s", "cpu_s"):
        value = _finite_nonneg(entry.get(key))
        if value is not None:
            cleaned[key] = value
    if "waiting_for" in entry:
        reason = entry.get("waiting_for")
        cleaned["waiting_for"] = reason if isinstance(reason, str) and reason in METRICS_WAITING_FOR else "other"
    return cleaned


def _append_metric_line(path, payload):
    fd = os.open(path, os.O_WRONLY | os.O_CREAT | os.O_APPEND | os.O_NOFOLLOW | os.O_NONBLOCK, 0o600)
    try:
        info = os.fstat(fd)
        if (not stat.S_ISREG(info.st_mode) or info.st_uid != os.getuid()
                or info.st_nlink != 1 or info.st_mode & 0o077):
            return False
        view = memoryview(payload)
        while view:
            written = os.write(fd, view)
            if written <= 0:
                return False
            view = view[written:]
        return True
    finally:
        os.close(fd)


def record_metric(entry, target_dir=None):
    if class_b_disabled(os.environ, "AF_DEV_CHECK_METRICS_OFF"):
        return False
    cleaned = sanitize_metric(entry)
    if cleaned is None:
        return False
    try:
        target = metrics_dir() if target_dir is None else Path(target_dir)
        if target is None or not _ensure_metrics_dir(target):
            return False
        day = time.strftime("%Y-%m-%d", time.localtime(cleaned["timestamp"]))
        payload = (json.dumps(cleaned, separators=(",", ":"), sort_keys=True) + "\n").encode()
        return _append_metric_line(target / f"{day}.jsonl", payload)
    except (OSError, ValueError, TypeError, OverflowError):
        return False


def _flush_call_metrics(call):
    steps = call["steps"]
    if not steps:
        return
    scope = call["scope"]
    aborted_layers = call.get("aborted_layers") or {}
    call_wall_s = round(max(0.0, time.monotonic() - call["start"]), 3)
    by_layer = {}
    for step in steps:
        layer = METRICS_LAYERS.get(step.get("task"))
        if layer is None:
            continue
        by_layer.setdefault(layer, []).append(step)
    if not by_layer:
        return
    single_layer = (
        len(by_layer) == 1
        and len(steps) == len(next(iter(by_layer.values())))
        and not aborted_layers
    )
    for layer, items in by_layer.items():
        all_cached = all(item.get("cached") is True for item in items)
        timed_out_item = next((item for item in items if item.get("exit") == 75), None)
        failed_item = next(
            (item for item in items if _is_plain_int(item.get("exit")) and item["exit"] not in (0, 75)),
            None,
        )
        aborted_exit = aborted_layers.get(layer)
        if timed_out_item is not None:
            exit_code = 75
        elif failed_item is not None:
            exit_code = failed_item["exit"]
        elif aborted_exit is not None:
            exit_code = aborted_exit
        elif all(_is_plain_int(item.get("exit")) and item["exit"] == 0 for item in items):
            exit_code = 0
        else:
            exit_code = None
        is_cached = all_cached and (exit_code is None or exit_code == 0)
        relevant = items if all_cached else [item for item in items if item.get("cached") is not True]
        waits = [_finite_nonneg(item.get("wait_s")) for item in relevant]
        wait_s = round(sum(waits), 3) if waits and all(val is not None for val in waits) else None
        executed = [item for item in items if item.get("cached") is not True and item.get("exit") != 75]
        runs = [_finite_nonneg(item.get("run_s")) for item in executed]
        if executed and all(val is not None for val in runs):
            run_s = round(sum(runs), 3)
            if single_layer and wait_s is not None:
                run_s = round(max(run_s, call_wall_s - wait_s), 3)
        else:
            run_s = None
        agg = {
            "event": "af-dev-check",
            "timestamp": items[-1]["timestamp"],
            "task": layer,
            "lane": TASKS[layer][0],
            "scope": scope,
            "cached": is_cached,
        }
        if exit_code is not None:
            agg["exit"] = exit_code
        if wait_s is not None:
            agg["wait_s"] = wait_s
        if run_s is not None:
            agg["run_s"] = run_s
        pressures = [item["pressure"] for item in items if _is_plain_int(item.get("pressure")) and item["pressure"] >= 0]
        if pressures:
            agg["pressure"] = max(pressures)
        if timed_out_item is not None and "waiting_for" in timed_out_item:
            agg["waiting_for"] = timed_out_item["waiting_for"]
        cleaned = sanitize_metric(agg)
        if cleaned is None:
            continue
        try:
            record_metric(cleaned)
        except Exception:
            pass


def _empty_layer_bucket():
    return {
        "total": 0,
        "ok": 0,
        "waits": [],
        "runs": [],
        "elapseds": [],
        "le_60s": 0,
        "over_60s": 0,
        "failed_over_60s": 0,
        "pressure_high": 0,
        "failed": 0,
        "timed_out": 0,
        "cached": 0,
        "missing_fields": 0,
    }


def _finalize_bucket(bucket):
    return {
        "total": bucket["total"],
        "ok": bucket["ok"],
        "le_60s": bucket["le_60s"],
        "over_60s": bucket["over_60s"],
        "failed_over_60s": bucket["failed_over_60s"],
        "pressure_high": bucket["pressure_high"],
        "wait_median_s": round(statistics.median(bucket["waits"]), 3) if bucket["waits"] else None,
        "run_median_s": round(statistics.median(bucket["runs"]), 3) if bucket["runs"] else None,
        "elapsed_median_s": round(statistics.median(bucket["elapseds"]), 3) if bucket["elapseds"] else None,
        "failed": bucket["failed"],
        "timed_out": bucket["timed_out"],
        "cached": bucket["cached"],
        "missing_fields": bucket["missing_fields"],
        "missing": bucket["total"] == 0,
    }


def _read_day_lines(path):
    fd = os.open(path, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK)
    try:
        info = os.fstat(fd)
        if not stat.S_ISREG(info.st_mode) or info.st_uid != os.getuid():
            return None
        with os.fdopen(fd, "r", encoding="utf-8", errors="replace") as handle:
            fd = -1
            return handle.read().splitlines()
    finally:
        if fd >= 0:
            os.close(fd)


def _expand_day_keys(found_keys):
    if len(found_keys) < 2:
        return found_keys
    start_day = date.fromisoformat(found_keys[0])
    end_day = date.fromisoformat(found_keys[-1])
    span = (end_day - start_day).days
    if span <= 0 or span > METRICS_GAP_FILL_MAX_DAYS:
        return found_keys
    return [(start_day + timedelta(days=offset)).isoformat() for offset in range(span + 1)]


def summarize_metrics(days=None, target_dir=None):
    target = metrics_dir() if target_dir is None else Path(target_dir)
    if target is None:
        return {"days": {}, "malformed": {}, "available": False}
    try:
        info = os.lstat(target)
    except OSError:
        info = None
    exists = info is not None and stat.S_ISDIR(info.st_mode) and info.st_uid == os.getuid()
    if days is not None:
        if not _is_plain_int(days) or days <= 0:
            raise ValueError("days must be a positive integer")
        today = date.today()
        day_keys = [(today - timedelta(days=offset)).isoformat() for offset in range(days - 1, -1, -1)]
    elif exists:
        try:
            found_keys = sorted(
                entry.name[:-6] for entry in os.scandir(target)
                if METRICS_DAY_RE.fullmatch(entry.name)
            )
            day_keys = _expand_day_keys(found_keys)
        except OSError:
            return {"days": {}, "malformed": {}, "available": False}
    else:
        return {"days": {}, "malformed": {}, "available": False}
    summary = {}
    malformed = {}
    for day in day_keys:
        layers = {
            layer_name: {scope: _empty_layer_bucket() for scope in ("targeted", "full", "unknown")}
            for layer_name in ("server", "gpui")
        }
        bad = 0
        lines = None
        if exists:
            try:
                lines = _read_day_lines(target / f"{day}.jsonl")
            except OSError:
                lines = None
        if lines is not None:
            for line in lines:
                if not line.strip():
                    continue
                try:
                    rec = json.loads(line)
                except ValueError:
                    bad += 1
                    continue
                if not isinstance(rec, dict):
                    bad += 1
                    continue
                layer = METRICS_LAYERS.get(rec.get("task"))
                if layer is None:
                    continue
                raw_scope = rec.get("scope")
                scope = raw_scope if isinstance(raw_scope, str) and raw_scope in METRICS_SCOPES else "unknown"
                bucket = layers[layer][scope]
                bucket["total"] += 1
                exit_code = rec.get("exit") if _is_plain_int(rec.get("exit")) else None
                cached = rec.get("cached") is True
                timed_out = exit_code == 75
                wait_s = _finite_nonneg(rec.get("wait_s"))
                run_s = _finite_nonneg(rec.get("run_s"))
                if exit_code is None:
                    bucket["missing_fields"] += 1
                if cached:
                    bucket["cached"] += 1
                if timed_out:
                    bucket["timed_out"] += 1
                failed = exit_code is not None and exit_code != 0 and exit_code != 75
                if failed:
                    bucket["failed"] += 1
                    if wait_s is not None and run_s is not None and round(wait_s + run_s, 3) > METRICS_TARGET_S:
                        bucket["failed_over_60s"] += 1
                pressure = rec.get("pressure")
                if _is_plain_int(pressure) and pressure > 1:
                    bucket["pressure_high"] += 1
                if wait_s is None:
                    bucket["missing_fields"] += 1
                if not cached and not timed_out and run_s is None:
                    bucket["missing_fields"] += 1
                if exit_code == 0 and not cached and wait_s is not None and run_s is not None:
                    bucket["ok"] += 1
                    bucket["waits"].append(wait_s)
                    bucket["runs"].append(run_s)
                    elapsed = round(wait_s + run_s, 3)
                    bucket["elapseds"].append(elapsed)
                    if elapsed <= METRICS_TARGET_S:
                        bucket["le_60s"] += 1
                    else:
                        bucket["over_60s"] += 1
        row = {}
        for layer_name in ("server", "gpui"):
            scopes = {}
            for scope in ("targeted", "full", "unknown"):
                if scope != "unknown" or layers[layer_name][scope]["total"] > 0:
                    scopes[scope] = _finalize_bucket(layers[layer_name][scope])
            row[layer_name] = scopes
        summary[day] = row
        if bad:
            malformed[day] = bad
    return {"days": summary, "malformed": malformed, "available": exists}


def _fmt_seconds(value):
    return "-" if value is None else f"{value:.3f}s"


def print_metrics_summary(days=None, target_dir=None, stream=None):
    out = sys.stdout if stream is None else stream
    data = summarize_metrics(days=days, target_dir=target_dir)
    if not data["available"] or not data["days"]:
        print("dev-check metrics: no records (missing)", file=out)
        return data
    for day, layers in data["days"].items():
        for layer_name in ("server", "gpui"):
            scopes = layers[layer_name]
            present = [(scope, row) for scope, row in scopes.items() if not row["missing"]]
            if not present:
                print(f"{day}  {layer_name:<6}  missing", file=out)
                continue
            for scope, row in present:
                print(
                    f"{day}  {layer_name:<6}  {scope:<8}  total={row['total']}  "
                    f"ok={row['ok']}  le60={row['le_60s']}  over60={row['over_60s']}  "
                    f"wait_med={_fmt_seconds(row['wait_median_s'])}  "
                    f"run_med={_fmt_seconds(row['run_median_s'])}  "
                    f"elapsed_med={_fmt_seconds(row['elapsed_median_s'])}  "
                    f"pressure_high={row['pressure_high']}  "
                    f"failed={row['failed']}  failed_over60={row['failed_over_60s']}  "
                    f"timeout={row['timed_out']}  "
                    f"cached={row['cached']}  missing={row['missing_fields']}",
                    file=out,
                )
        if day in data["malformed"]:
            print(f"{day}  malformed={data['malformed'][day]}", file=out)
    return data


def report(**fields):
    entry = {"event": "af-dev-check", "timestamp": int(time.time()), **fields}
    try:
        print(json.dumps(entry), file=sys.stderr, flush=True)
    except OSError:
        pass
    metric = entry
    if "scope" not in metric and _CURRENT_SCOPE in METRICS_SCOPES:
        metric = {**metric, "scope": _CURRENT_SCOPE}
    if _ACTIVE_CALL is not None:
        _ACTIVE_CALL["steps"].append(metric)
    else:
        cleaned = sanitize_metric(metric)
        if cleaned is not None:
            try:
                record_metric(cleaned)
            except Exception:
                pass


def run(task, args, wait, parallel, folder=Path("/tmp"), force=False, spent=None, require_passed=False):
    global _CURRENT_SCOPE
    if os.environ.get("AF_DESK_CHECK_ACTIVE"):
        raise ValueError("nested dev-check is not supported")
    lane, directory, command = TASKS[task]
    env = dict(os.environ, AF_DESK_CHECK_ACTIVE=lane)
    sccache_enabled = False
    leaf_args = []
    if task in CORE_TASKS:
        env.pop("RUSTUP_TOOLCHAIN", None)
    if lane == "rust":
        auto_jobs = parallel and "CARGO_BUILD_JOBS" not in env
        env.setdefault("CARGO_BUILD_JOBS", cargo_build_jobs(parallel))
        env.pop("CARGO_INCREMENTAL", None)
        if task == "check":
            isolate_check_env(args, env)
        skip_debug_strip(task, env)
        sccache_enabled = configure_sccache(task, env)
        first_build = sccache_enabled and configure_rustc_threads(task, args, env)
        if first_build:
            leaf_args = unoptimized_lint_args(task, args)
        leaf_args += leaf_incremental_args(task, args, env)
        command = configure_nightly(task, command, args, env)
    prev_scope = _CURRENT_SCOPE
    _CURRENT_SCOPE = _infer_scope(task, args) if _ACTIVE_CALL is None else _ACTIVE_CALL["scope"]
    start = time.monotonic()
    admitted = None
    reported = False
    try:
        tools = toolchain(task, env, args) if cacheable(task, args) else None
        with ExitStack() as stack:
            try:
                record, key = reserve(stack, folder, task, args, tools, start + wait, require_passed=require_passed)
                if record and force:
                    clear(record)
                elif record and passed(record):
                    if task in ISOLATED_TASKS:
                        check_target_owner(task, rust_target_scope(task, env, args), claim=False)
                    waited = round(time.monotonic() - start, 3)
                    if spent is not None:
                        spent.append(waited)
                    reported = True
                    report(task=task, lane=lane, cached=True, exit=0, wait_s=waited)
                    return 0
                observe_dest = None
                if gpui_observe_required(task, args):
                    observe_dest = gpui_observe_dest()
                    lock = stack.enter_context(lock_file(observe_dest.with_name(f"{observe_dest.name}.lock")))
                    acquire_blocking(lock, fcntl.LOCK_EX, "gpui-observe", start + wait)
                scope = client_scope(task) if lane == "client" else rust_target_scope(task, env, args)
                level, shared = admit(stack, folder, lane, parallel, start + wait, scope=scope)
            except TimeoutError as exc:
                reported = True
                report(task=task, waiting_for=str(exc), wait_s=round(time.monotonic() - start, 3), exit=75)
                return 75
            admitted = time.monotonic()
            if spent is not None:
                spent.append(admitted - start)
            if record and fingerprint(task, args, tools, require_passed=require_passed) != key:
                record = None
            if task in ISOLATED_TASKS:
                workspace = None
                if task == "check":
                    workspace, target, args = resolve_and_verify_check_paths(args, env)
                    if str(target) != scope[0]:
                        raise ValueError("check target changed while waiting for its lock")
                    env.pop("CARGO_BUILD_TARGET_DIR", None)
                    env["CARGO_TARGET_DIR"] = str(target)
                check_target_owner(task, scope, workspace=workspace)
                env["CARGO_BUILD_BUILD_DIR"] = str(Path(scope[0]) / ".af-dev-check")
                if first_build or (task == "check" and sccache_enabled and not release_profile_requested(args)
                                   and not class_b_disabled(env, "AF_RUSTC_THREADS_OFF")):
                    share_cached_crates(scope[0], env)
            if lane == "rust" and parallel:
                running = claim_job_slot(stack, folder)
                if auto_jobs and level == 1:
                    env["CARGO_BUILD_JOBS"] = idle_build_jobs(running)
            count_tests = task in COUNTED_TASKS and "--no-run" not in args and "--list" not in args
            extra = gpui_observe_args(observe_dest, env) if observe_dest is not None else server_test_features(task, args)
            extra += gpui_test_features(task, args)
            code, rss, cpu, out = execute(command + extra + leaf_args + args, ROOT / directory if directory else None, env,
                                          capture_stdout=require_passed or count_tests)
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
            elif count_tests and code == 0 and passed_test_count(out) == 0:
                record = None
                if TEST_RESULT_RE.search(out):
                    print(f"dev-check: {task} test step passed 0 tests", file=sys.stderr, flush=True)
                    code = 1
            if record and code == 0 and fingerprint(task, args, tools, require_passed=require_passed) == key:
                mark(record)
        extra_report = {"sccache": sccache_enabled} if lane == "rust" else {}
        reported = True
        report(task=task, lane=lane, cached=False, shared=shared, pressure=level, exit=code,
               wait_s=round(admitted - start, 3), run_s=round(time.monotonic() - admitted, 3),
               cpu_s=cpu, max_rss_bytes=rss, **extra_report)
        if lane == "rust":
            start_sweep()
        return code
    except BaseException as exc:
        if not reported:
            now = time.monotonic()
            abort_fields = {
                "task": task,
                "lane": lane,
                "cached": False,
                "exit": _abort_exit_code(exc),
            }
            if admitted is None:
                abort_fields["wait_s"] = round(max(0.0, now - start), 3)
            else:
                abort_fields["wait_s"] = round(max(0.0, admitted - start), 3)
                abort_fields["run_s"] = round(max(0.0, now - admitted), 3)
            try:
                report(**abort_fields)
            except BaseException:
                pass
        raise
    finally:
        _CURRENT_SCOPE = prev_scope


def _abort_exit_code(exc):
    if isinstance(exc, KeyboardInterrupt):
        return 130
    if isinstance(exc, SystemExit) and _is_plain_int(exc.code) and exc.code != 0:
        return exc.code
    return 1


def _record_call_abort(call, task, step_start_len, exc):
    layer = METRICS_LAYERS.get(task)
    if layer is None:
        return
    aborted_exit = _abort_exit_code(exc)
    if len(call["steps"]) == step_start_len:
        call["steps"].append({
            "event": "af-dev-check",
            "timestamp": int(time.time()),
            "task": task,
            "lane": TASKS[task][0],
            "scope": call["scope"],
            "cached": False,
            "exit": aborted_exit,
        })
    else:
        call["aborted_layers"][layer] = aborted_exit


def run_changed(args, wait, force):
    global _ACTIVE_CALL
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
    }), file=sys.stderr, flush=True)
    if files and not steps and not all(is_doc_file(path) for path in files):
        print(f"dev-check: no checks ran for changed files (확인한 것이 없음); run {MERGE_COMMAND}",
              file=sys.stderr, flush=True)
        return 1
    spent = []
    call = {"scope": "targeted", "start": time.monotonic(), "steps": [], "aborted_layers": {}}
    prev_call = _ACTIVE_CALL
    _ACTIVE_CALL = call
    try:
        for task, step_args in steps:
            step_start_len = len(call["steps"])
            try:
                extra = {"require_passed": True} if task == "server" else {}
                parallel = parallel_eligible(task, step_args, in_changed=True)
                code = run(task, step_args, max(0, wait - sum(spent)), parallel, force=force, spent=spent, **extra)
            except BaseException as exc:
                _record_call_abort(call, task, step_start_len, exc)
                raise
            if code:
                return code
        return 0
    finally:
        _ACTIVE_CALL = prev_call
        _flush_call_metrics(call)


def run_changed_full(args, wait, force):
    global _ACTIVE_CALL
    files = changed_files(args[0] if args else "origin/main")
    plan = sorted(select(files), key=lambda task: task in CORE_TASKS)
    print(json.dumps({
        "event": "af-dev-check-plan",
        "timestamp": int(time.time()),
        "mode": "changed-full",
        "scope": "full",
        "files": len(files),
        "tasks": plan,
        "skipped_full_server": False,
        "core_pytest_command": core_pytest_command(files),
    }), file=sys.stderr, flush=True)
    spent = []
    call = {"scope": "full", "start": time.monotonic(), "steps": [], "aborted_layers": {}}
    prev_call = _ACTIVE_CALL
    _ACTIVE_CALL = call
    try:
        for task in plan:
            step_start_len = len(call["steps"])
            try:
                code = run(task, CHANGED_ARGS.get(task, []), max(0, wait - sum(spent)), False, force=force, spent=spent)
            except BaseException as exc:
                _record_call_abort(call, task, step_start_len, exc)
                raise
            if code:
                return code
        return 0
    finally:
        _ACTIVE_CALL = prev_call
        _flush_call_metrics(call)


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
    if opts.parallel and not parallel_eligible(task, args):
        if task in COUNTED_TASKS:
            parser.error(
                "parallel Rust tests require --test or --lib without --workspace, --all, --all-targets, "
                "--tests, --bins, --examples, --benches, or glob --test patterns"
            )
        if task == "server-check":
            parser.error("parallel server-check requires explicit -p/--package without globs, --workspace, --all, or --all-targets")
        if task in NAMED_TARGET_TASKS:
            parser.error(f"{task} cannot run with --parallel: {parallel_build_refusal(args)}; run it without --parallel")
        parser.error(f"{task} cannot run with --parallel for these arguments")
    try:
        return run(task, args, opts.wait, opts.parallel, force=opts.force)
    except (OSError, ValueError) as exc:
        print(f"dev-check: {exc}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    sys.exit(main())
