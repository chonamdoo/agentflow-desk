"""Black-box test harness for agentflow-desk M0 (SPEC/M0.md K8, §6.3, §7).

Important (P6): this module never writes directly to ledgers, abort intents/
markers, claims, or cgroup control files. Everything goes through `af` CLI
commands, normal git operations, and read-only observations.
"""

from __future__ import annotations

from dataclasses import dataclass
import fcntl
import json
import os
from pathlib import Path
import re
import subprocess
import tempfile
import time
from typing import Callable, Mapping, Sequence

REPO = Path(__file__).resolve().parent.parent.parent
BUILD_OUTPUTS = (
    REPO / "target" / "release" / "af",
    REPO / "target" / "x86_64-unknown-linux-musl" / "release" / "af",
)

DETERMINISTIC_COMMIT_DATE = "2026-01-01T00:00:00Z"
DEFAULT_SPEC = "- S1: adds a flag (verify: test test_flag)\n"
DEFAULT_COMPOSITION = "core-stage1"

FORWARDED_TEST_VARS = (
    "AF_TEST_MANAGED_TIMEOUT_S",
    "AF_TEST_FAULT",
    "AF_TEST_FAULT_LOG",
    "AF_TEST_CLOCK",
    "AF_TEST_IDENTITY",
    "AF_TEST_ID_SEED",
    "AF_TEST_LOCK_DEADLINE_S",
    "AF_TEST_DISABLE",
    "AF_RUN",
    "AF_SCOPE_LEAF",
    "AF_BIN",
    "AF_SEAM_BIN",
    "AF_HUMAN_SURFACE",
)

PASS_GATE_SCRIPT = """import pathlib
import sys
import os
import xml.etree.ElementTree as ET

ok = pathlib.Path("flag.txt").exists()
junit_path = os.environ.get("AF_VERIFY_JUNIT")
if junit_path:
    suite = ET.Element("testsuite", tests="1", failures="0" if ok else "1")
    case = ET.SubElement(suite, "testcase", classname="gate", name="test_flag")
    if not ok:
        ET.SubElement(case, "failure", message="flag.txt missing")
    pathlib.Path(junit_path).write_text(ET.tostring(suite, encoding="unicode"), encoding="utf-8")
raise SystemExit(0 if ok else 1)
"""

FIXTURE_PROFILE_YAML = """id: fixture
branching:
  base: main
  integration: main
pr:
  target_branch: main
gates:
  - id: test
    command: ["python3", "gate.py"]
    required: true
"""

FIXTURE_REVIEWER_SCRIPT = r"""#!/usr/bin/python3 -I
import json
import os
import sys

name = os.path.basename(sys.argv[0])
if sys.argv[1:] == ["--version"]:
    print("fixture-reviewer 1.0.0")
    raise SystemExit(0)

config = os.path.join(os.path.dirname(os.path.abspath(sys.argv[0])), "review.json")
spec = {}
if os.path.exists(config):
    with open(config, "r", encoding="utf-8") as handle:
        table = json.load(handle)
    spec = table.get(name, table.get("*", {}))

raw = spec.get("stdout", "## Review\nLooks right.\n\nverdict: approve\n").encode("utf-8")
argv = sys.argv[1:]
if "--output-format" in argv and argv[argv.index("--output-format") + 1] == "json" and not spec.get("plain"):
    envelope = {
        "type": "result",
        "subtype": "success",
        "is_error": False,
        "result": raw.decode("utf-8"),
        "total_cost_usd": spec.get("usd", 0.0123),
        "usage": {
            "input_tokens": 10,
            "cache_creation_input_tokens": 20,
            "cache_read_input_tokens": 30,
            "output_tokens": 40,
        },
        "modelUsage": {spec.get("model", "fixture-model"): {}},
    }
    raw = json.dumps(envelope).encode("utf-8")

sys.stdout.buffer.write(raw)
sys.stdout.flush()
if spec.get("stderr"):
    sys.stderr.write(spec["stderr"])
elif name == "codex":
    sys.stderr.write("codex\ntokens used\n1,234\n")
sys.stderr.flush()
raise SystemExit(spec.get("exit", 0))
"""


@dataclass(frozen=True)
class RepoContext:
    path: Path
    common: Path
    home: Path
    state_root: Path
    binary: Path

    def __fspath__(self) -> str:
        return str(self.path)


@dataclass(frozen=True)
class RunResult:
    run_id: str | None
    ws_path: Path | None
    report: dict
    result: subprocess.CompletedProcess[str]
    common: Path
    repo: Path
    state_root: Path
    home: Path


@dataclass(frozen=True)
class FaultHit:
    point: str
    pid: int
    monotonic_ns: int

    def __int__(self) -> int:
        return self.pid


def _require_executable(raw: str | Path, label: str) -> Path:
    path = Path(raw)
    if not path.is_absolute():
        raise AssertionError(f"{label} must be an absolute path, got {raw!r}")
    if not (path.is_file() and os.access(path, os.X_OK)):
        raise AssertionError(f"{label} does not name an executable file: {path}")
    return path


def default_af_bin() -> Path:
    configured = os.environ.get("AF_BIN", "")
    if configured:
        return _require_executable(configured, "AF_BIN")
    for candidate in BUILD_OUTPUTS:
        if candidate.is_file() and os.access(candidate, os.X_OK):
            return candidate
    raise AssertionError("af binary not found: set AF_BIN or build release af binary")


def seam_af_bin() -> Path:
    configured = os.environ.get("AF_SEAM_BIN", "")
    if not configured:
        raise AssertionError(
            "AF_SEAM_BIN is required (never skip): build with `--features af-cli/test-seams` and set AF_SEAM_BIN"
        )
    return _require_executable(configured, "AF_SEAM_BIN")


def old_af_bin() -> Path:
    configured = os.environ.get("AF_OLD_BIN", "")
    if not configured:
        raise AssertionError("AF_OLD_BIN is required (never skip): set AF_OLD_BIN to baseline 4543c89 binary")
    return _require_executable(configured, "AF_OLD_BIN")


def inherited_test_env(
    overrides: Mapping[str, str | os.PathLike[str] | None] | None = None,
) -> dict[str, str | None]:
    """Collect active AF_TEST_* and worker scope env vars from os.environ, then overlay overrides."""
    collected: dict[str, str | None] = {}
    for key, val in os.environ.items():
        if key in FORWARDED_TEST_VARS or key.startswith("AF_TEST_"):
            collected[key] = val
    if overrides:
        for key, val in overrides.items():
            collected[key] = None if val is None else os.fspath(val)
    return collected


def _resolve_binary(binary: Path | str | None) -> Path:
    return default_af_bin() if binary is None else _require_executable(binary, "binary")


def _build_env(
    env: Mapping[str, str | os.PathLike[str] | None] | None,
    *,
    state_root: Path | str | None,
    home: Path | str | None,
) -> dict[str, str]:
    merged: dict[str, str] = {
        "PATH": "/usr/bin:/bin",
        "LC_ALL": "C",
    }
    resolved_home = home or (env.get("HOME") if env else None)
    if not resolved_home:
        raise AssertionError(
            "harness requires an isolated HOME (pass home=... or env={'HOME': ...}; never falls back to host $HOME)"
        )
    home_path = Path(resolved_home)
    home_path.mkdir(parents=True, exist_ok=True, mode=0o755)
    os.chmod(home_path, 0o755)
    merged["HOME"] = os.fspath(home_path)

    resolved_state = state_root or (env.get("AGENT_FLOW_STATE_ROOT") if env else None)
    if resolved_state is not None:
        sr_path = Path(resolved_state)
        sr_path.mkdir(parents=True, exist_ok=True, mode=0o700)
        os.chmod(sr_path, 0o700)
        merged["AGENT_FLOW_STATE_ROOT"] = os.fspath(sr_path)

    if env:
        for key, value in env.items():
            if value is None:
                merged.pop(key, None)
            else:
                merged[key] = os.fspath(value)
    return merged


def run_af_env(
    args: Sequence[str],
    env: Mapping[str, str | os.PathLike[str] | None] | None = None,
    cwd: Path | str | None = None,
    timeout: float = 120.0,
    *,
    binary: Path | str | None = None,
    state_root: Path | str | None = None,
    home: Path | str | None = None,
    input_text: str | None = None,
) -> subprocess.CompletedProcess[str]:
    bin_path = _resolve_binary(binary)
    proc_env = _build_env(env, state_root=state_root, home=home)
    return subprocess.run(
        [str(bin_path), *args],
        cwd=os.fspath(cwd) if cwd is not None else None,
        env=proc_env,
        input=input_text,
        capture_output=True,
        text=True,
        timeout=timeout,
        umask=0o022,
        check=False,
    )


def popen_af_env(
    args: Sequence[str],
    env: Mapping[str, str | os.PathLike[str] | None] | None = None,
    cwd: Path | str | None = None,
    *,
    binary: Path | str | None = None,
    state_root: Path | str | None = None,
    home: Path | str | None = None,
    stdin=subprocess.DEVNULL,
    stdout=subprocess.PIPE,
    stderr=subprocess.PIPE,
) -> subprocess.Popen[str]:
    bin_path = _resolve_binary(binary)
    proc_env = _build_env(env, state_root=state_root, home=home)
    return subprocess.Popen(
        [str(bin_path), *args],
        cwd=os.fspath(cwd) if cwd is not None else None,
        env=proc_env,
        stdin=stdin,
        stdout=stdout,
        stderr=stderr,
        umask=0o022,
        text=True,
    )


def parse_reports(result: subprocess.CompletedProcess[str]) -> list[dict]:
    """Parse every standalone JSON object line emitted on stdout."""
    reports: list[dict] = []
    for raw in result.stdout.splitlines():
        line = raw.strip()
        if not line.startswith("{"):
            continue
        try:
            parsed = json.loads(line)
        except json.JSONDecodeError:
            continue
        if isinstance(parsed, dict):
            reports.append(parsed)
    return reports


def parse_report(result: subprocess.CompletedProcess[str]) -> dict:
    """Parse the final JSON object report line on stdout (skips K7's earlier `{"requested":...}` line)."""
    reports = parse_reports(result)
    if not reports:
        raise json.JSONDecodeError("no JSON object report line in stdout", result.stdout, 0)
    return reports[-1]


def run_git(
    cwd: Path,
    *args: str,
    commit_date: str | None = None,
    env: Mapping[str, str] | None = None,
) -> subprocess.CompletedProcess[str]:
    git_env = {"PATH": "/usr/bin:/bin", "LC_ALL": "C"}
    if commit_date is not None:
        git_env["GIT_AUTHOR_DATE"] = commit_date
        git_env["GIT_COMMITTER_DATE"] = commit_date
    if env:
        git_env.update(env)
    return subprocess.run(
        ["git", "-C", str(cwd), *args],
        env=git_env,
        capture_output=True,
        text=True,
        umask=0o022,
        check=False,
    )


def new_repo(
    path: Path | str,
    *,
    files: Mapping[str, str | bytes] | None = None,
    env: Mapping[str, str | os.PathLike[str] | None] | None = None,
    binary: Path | str | None = None,
    state_root: Path | str | None = None,
    home: Path | str | None = None,
    install: bool = True,
    install_args: Sequence[str] = ("--ci",),
    commit_date: str = DETERMINISTIC_COMMIT_DATE,
) -> RepoContext:
    root = Path(path)
    assert root.is_absolute(), f"new_repo requires an absolute path, got {path!r}"
    root.mkdir(parents=True, exist_ok=True, mode=0o755)
    os.chmod(root, 0o755)
    resolved_home = Path(home) if home is not None else root.parent / ".af-home"
    resolved_state = Path(state_root) if state_root is not None else root.parent / ".af-state"
    resolved_home.mkdir(parents=True, exist_ok=True, mode=0o755)
    os.chmod(resolved_home, 0o755)
    resolved_state.mkdir(parents=True, exist_ok=True, mode=0o700)
    os.chmod(resolved_state, 0o700)
    bin_path = _resolve_binary(binary)

    init = run_git(root, "init", "-q", "-b", "main")
    assert init.returncode == 0, init.stdout + init.stderr

    all_files: dict[str, str | bytes] = {"README.md": "base\n"}
    if files:
        all_files.update(files)
    for rel in sorted(all_files):
        target = root / rel
        target.parent.mkdir(parents=True, exist_ok=True)
        content = all_files[rel]
        if isinstance(content, bytes):
            target.write_bytes(content)
        else:
            target.write_text(content, encoding="utf-8")
        add = run_git(root, "add", "-f", "--", rel)
        assert add.returncode == 0, add.stdout + add.stderr

    commit = run_git(
        root,
        "-c",
        "user.name=t",
        "-c",
        "user.email=t@e",
        "commit",
        "-q",
        "-m",
        "init",
        commit_date=commit_date,
    )
    assert commit.returncode == 0, commit.stdout + commit.stderr

    if install:
        res = run_af_env(
            ["install", *install_args],
            env=env,
            cwd=root,
            binary=bin_path,
            state_root=resolved_state,
            home=resolved_home,
        )
        assert res.returncode == 0, res.stdout + res.stderr

    return RepoContext(
        path=root,
        common=root / ".git",
        home=resolved_home,
        state_root=resolved_state,
        binary=bin_path,
    )


def start_run(
    repo: RepoContext | Path | str,
    request_id: str | None = None,
    origin: str | None = None,
    *,
    spec: Path | str | None = None,
    spec_text: str = DEFAULT_SPEC,
    profile: str | None = None,
    composition: str | None = DEFAULT_COMPOSITION,
    extra_args: Sequence[str] = (),
    env: Mapping[str, str | os.PathLike[str] | None] | None = None,
    binary: Path | str | None = None,
    state_root: Path | str | None = None,
    home: Path | str | None = None,
    timeout: float = 120.0,
    check: bool = True,
) -> RunResult:
    if isinstance(repo, RepoContext):
        repo_path = repo.path
        common = repo.common
        resolved_home = Path(home) if home is not None else repo.home
        resolved_state = Path(state_root) if state_root is not None else repo.state_root
        resolved_bin = _resolve_binary(binary) if binary is not None else repo.binary
    else:
        repo_path = Path(repo)
        common = repo_path / ".git"
        resolved_home = Path(home) if home is not None else repo_path.parent / ".af-home"
        resolved_state = Path(state_root) if state_root is not None else repo_path.parent / ".af-state"
        resolved_bin = _resolve_binary(binary)

    if spec is None:
        spec_path = repo_path.parent / "spec.md"
        spec_path.write_text(spec_text, encoding="utf-8")
    else:
        spec_path = Path(spec)

    args: list[str] = ["start"]
    if composition is not None:
        args.extend(["--composition", composition])
    if profile is not None:
        args.extend(["--profile", profile])
    args.extend(["--spec", str(spec_path)])
    if request_id is not None:
        args.extend(["--request-id", request_id])
    if origin is not None:
        args.extend(["--origin", origin])
    args.extend(extra_args)

    res = run_af_env(
        args,
        env=env,
        cwd=repo_path,
        timeout=timeout,
        binary=resolved_bin,
        state_root=resolved_state,
        home=resolved_home,
    )
    if check:
        assert res.returncode == 0, res.stdout + res.stderr
    report = {}
    if res.stdout:
        try:
            report = parse_report(res)
        except json.JSONDecodeError:
            if check:
                raise
    run_id = report.get("run")
    ws_raw = report.get("ws", {}).get("path") if isinstance(report.get("ws"), dict) else None
    ws_path = Path(ws_raw) if ws_raw else None
    return RunResult(
        run_id=run_id,
        ws_path=ws_path,
        report=report,
        result=res,
        common=common,
        repo=repo_path,
        state_root=resolved_state,
        home=resolved_home,
    )


def wait_fault(
    log: Path | str,
    point: str,
    timeout: float = 10.0,
    *,
    occurrence: int = 1,
) -> FaultHit:
    log_path = Path(log)
    deadline = time.monotonic() + timeout
    while True:
        if log_path.is_file():
            hits = 0
            for raw in log_path.read_text(encoding="utf-8", errors="replace").splitlines():
                parts = raw.split()
                if len(parts) == 3 and parts[0] == point:
                    hits += 1
                    if hits >= occurrence:
                        return FaultHit(point=parts[0], pid=int(parts[1]), monotonic_ns=int(parts[2]))
        if time.monotonic() >= deadline:
            existing = log_path.read_text(encoding="utf-8", errors="replace") if log_path.is_file() else "<missing>"
            raise TimeoutError(f"fault point {point!r} (occ={occurrence}) not reached in {timeout}s; log={existing!r}")
        time.sleep(0.005)


def _self_cgroup_rel() -> str:
    try:
        for line in Path("/proc/self/cgroup").read_text(encoding="utf-8").splitlines():
            if line.startswith("0::"):
                return line[3:]
    except OSError:
        pass
    return ""


def _cgroup_joinable(candidate: Path, self_rel: str) -> tuple[bool, str]:
    if not candidate.is_dir():
        return False, f"{candidate} is not a directory"
    if not os.access(candidate, os.W_OK | os.X_OK):
        return False, f"{candidate} is not writable/executable"
    procs = candidate / "cgroup.procs"
    if not procs.exists() or not os.access(procs, os.W_OK):
        return False, f"{procs} is not writable"
    if os.geteuid() != 0:
        cg_root = Path("/sys/fs/cgroup")
        try:
            cand_rel = "/" + str(candidate.resolve().relative_to(cg_root))
        except ValueError:
            return False, f"{candidate} is not under /sys/fs/cgroup"
        if not (self_rel == cand_rel or self_rel.startswith(cand_rel + "/")):
            return False, (
                f"current cgroup {self_rel!r} is not inside {cand_rel!r} "
                "(unprivileged join_self requires common-ancestor delegation; run inside systemd-run --user --scope)"
            )
    return True, "ok"


def default_cgroup_parent() -> Path:
    self_rel = _self_cgroup_rel()
    configured = os.environ.get("AF_TEST_CGROUP_ROOT")
    if configured:
        p = Path(configured)
        ok, why = _cgroup_joinable(p, self_rel)
        if ok:
            return p
        raise AssertionError(f"AF_TEST_CGROUP_ROOT unusable: {why}")

    uid = os.getuid()
    user_svc = Path(f"/sys/fs/cgroup/user.slice/user-{uid}.slice/user@{uid}.service")
    afdesk_dev = Path("/sys/fs/cgroup/afdesk-dev")

    if self_rel.startswith(f"/user.slice/user-{uid}.slice/user@{uid}.service"):
        ordered = [user_svc, afdesk_dev]
    elif self_rel.startswith("/afdesk-dev"):
        ordered = [afdesk_dev, user_svc]
    else:
        ordered = [user_svc, afdesk_dev]

    reasons: list[str] = []
    for candidate in ordered:
        ok, why = _cgroup_joinable(candidate, self_rel)
        if ok:
            return candidate
        reasons.append(why)
    raise AssertionError(f"no joinable delegated cgroup v2 directory found: {'; '.join(reasons)}")


def scope_root(
    parent: Path | str | None = None,
    *,
    binary: Path | str | None = None,
    state_root: Path | str | None = None,
    home: Path | str | None = None,
    env: Mapping[str, str | os.PathLike[str] | None] | None = None,
) -> Path:
    if state_root is None and (not env or "AGENT_FLOW_STATE_ROOT" not in env):
        raise AssertionError("scope_root requires an isolated state_root (never writes to host $HOME)")
    if home is None and (not env or "HOME" not in env):
        raise AssertionError("scope_root requires an isolated home (never falls back to host $HOME)")
    parent_path = Path(parent) if parent is not None else default_cgroup_parent()
    root = Path(tempfile.mkdtemp(prefix="afdesk-scope-", dir=str(parent_path)))
    res = run_af_env(
        ["scope", "init", "--root", str(root)],
        env=env,
        cwd=None,
        binary=binary,
        state_root=state_root,
        home=home,
    )
    assert res.returncode == 0, f"af scope init --root {root} failed: {res.stdout}{res.stderr}"
    return root


def write_fixture_reviewers(directory: Path, review_table: dict | None = None) -> dict[str, Path]:
    directory.mkdir(parents=True, exist_ok=True)
    paths: dict[str, Path] = {}
    for name in ("claude", "codex"):
        exe = directory / name
        exe.write_text(FIXTURE_REVIEWER_SCRIPT + f"# fixture reviewer: {name}\n", encoding="utf-8")
        exe.chmod(0o755)
        paths[name] = exe
    (directory / "review.json").write_text(json.dumps(review_table or {}), encoding="utf-8")
    return paths


def ledger_records(common: Path, run_id: str) -> list[dict]:
    ledger = common / "agent-flow" / "runs" / run_id / "ledger.jsonl"
    return [json.loads(line) for line in ledger.read_text(encoding="utf-8").splitlines() if line.strip()]


def wait_until(predicate: Callable[[], tuple[bool, str]], timeout_s: float = 30.0, interval_s: float = 0.05) -> None:
    deadline = time.monotonic() + timeout_s
    last_reason = "uninitialized"
    while True:
        ok, reason = predicate()
        if ok:
            return
        last_reason = reason
        if time.monotonic() >= deadline:
            raise AssertionError(f"condition not satisfied within {timeout_s}s: {last_reason}")
        time.sleep(interval_s)


def _proc_state(pid: int) -> str | None:
    stat_path = Path(f"/proc/{pid}/stat")
    try:
        raw = stat_path.read_text(encoding="utf-8", errors="replace")
    except (FileNotFoundError, ProcessLookupError):
        return None
    rparen = raw.rfind(")")
    if rparen == -1:
        return None
    rest = raw[rparen + 1 :].lstrip()
    return rest.split(None, 1)[0] if rest else None


def p1a_members_dead(pids: Sequence[int], scope_dir: Path | None = None) -> tuple[bool, str]:
    live: list[tuple[int, str]] = []
    for pid in pids:
        st = _proc_state(pid)
        if st is not None and st != "Z":
            live.append((pid, st))
    if live:
        return False, f"live member pids remain: {live}"
    if scope_dir is not None and scope_dir.exists():
        events_file = scope_dir / "cgroup.events"
        if not events_file.exists():
            return False, f"scope {scope_dir} exists without cgroup.events"
        text = events_file.read_text(encoding="utf-8", errors="replace")
        populated = None
        for line in text.splitlines():
            parts = line.split()
            if len(parts) == 2 and parts[0] == "populated":
                populated = parts[1]
                break
        if populated != "0":
            return False, f"scope {scope_dir} still populated ({populated!r}): {text!r}"
    return True, "ok"


def _normalize_worktree_prefix(worktree: Path) -> str:
    if worktree.exists():
        return str(worktree.resolve())
    if worktree.parent.exists():
        return str(worktree.parent.resolve() / worktree.name)
    return os.path.normpath(os.path.abspath(str(worktree)))


def p1b_scope_and_cwd_clear(
    scope_root_dir: Path,
    run_id: str,
    worktree: Path | None = None,
    *,
    ignore_pids: set[int] | None = None,
) -> tuple[bool, str]:
    scope = scope_root_dir / f"run-{run_id}"
    if scope.exists():
        return False, f"scope directory still exists: {scope}"
    if worktree is not None:
        prefix = _normalize_worktree_prefix(worktree)
        ignored = {os.getpid()} | (ignore_pids or set())
        for entry in Path("/proc").iterdir():
            if not entry.name.isdigit():
                continue
            pid = int(entry.name)
            if pid in ignored:
                continue
            try:
                raw_cwd = os.readlink(entry / "cwd")
            except OSError:
                continue
            cleaned_cwd = raw_cwd[:-len(" (deleted)")] if raw_cwd.endswith(" (deleted)") else raw_cwd
            if cleaned_cwd == prefix or cleaned_cwd.startswith(prefix + "/"):
                st = _proc_state(pid)
                if st is not None and st != "Z":
                    return False, f"pid {pid} ({st}) still has cwd inside {prefix}: {raw_cwd}"
    return True, "ok"


def _infer_repo_id(common: Path, run_id: str) -> str | None:
    repo_id_file = common / "agent-flow" / "repo-id"
    if repo_id_file.is_file():
        val = repo_id_file.read_text(encoding="utf-8").strip()
        if val:
            return val
    ledger = common / "agent-flow" / "runs" / run_id / "ledger.jsonl"
    if ledger.is_file():
        for rec in ledger_records(common, run_id):
            if rec.get("type") == "run.created":
                rid = rec.get("payload", {}).get("repo_id")
                if isinstance(rid, str) and rid:
                    return rid
    return None


def p2_no_residue(
    common: Path,
    state_root: Path,
    run_id: str,
    *,
    repo_id: str | None = None,
    leader: Path | None = None,
    index_lock: Path | None = None,
    index_lock_existed: bool = False,
) -> tuple[bool, str]:
    run_dir = common / "agent-flow" / "runs" / run_id
    lock_file = run_dir / "ledger.lock"
    if lock_file.exists():
        fd = os.open(lock_file, os.O_RDONLY)
        try:
            try:
                fcntl.flock(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
            except BlockingIOError:
                return False, f"run lock still held: {lock_file}"
            finally:
                try:
                    fcntl.flock(fd, fcntl.LOCK_UN)
                except OSError:
                    pass
        finally:
            os.close(fd)

    resolved_leader = leader if leader is not None else (common.parent if common.name == ".git" else None)
    if resolved_leader is None:
        return False, "p2_no_residue requires leader path (cannot infer from non-standard common dir)"
    claim = resolved_leader / ".agent-flow" / "runs" / run_id / "active"
    if claim.exists():
        return False, f"claim file still exists: {claim}"

    if run_dir.exists():
        for name in ("guard.pid", "timer.unit"):
            if (run_dir / name).exists():
                return False, f"residue {name} in {run_dir}"
        for entry in run_dir.iterdir():
            if entry.name.endswith(".owner") or (
                entry.name.startswith("abort.intent.") and entry.name.endswith(".tmp")
            ):
                return False, f"residue {entry.name} in {run_dir}"
        scope_dir = run_dir / "scope"
        if scope_dir.is_dir() and any(scope_dir.glob("*.json")):
            return False, f"scope receipts remain in {scope_dir}"

    if index_lock is not None:
        if not index_lock_existed:
            return False, f"index_lock {index_lock} was not confirmed to exist prior to injection"
        if index_lock.exists():
            return False, f"index.lock still exists: {index_lock}"

    resolved_repo_id = repo_id if repo_id is not None else _infer_repo_id(common, run_id)
    if resolved_repo_id is None:
        return False, "p2_no_residue could not determine repo_id for verify directory check"
    verify_dir = state_root / "verify" / resolved_repo_id / run_id
    if verify_dir.exists():
        return False, f"verify directory remains: {verify_dir}"

    run_cache = common / "agent-flow" / "cache" / run_id
    if run_cache.exists():
        return False, f"run cache remains: {run_cache}"
    state_cache = state_root / "cache" / run_id
    if state_cache.exists():
        return False, f"state run cache remains: {state_cache}"

    start_journal = common / "agent-flow" / "starts" / f"{run_id}.json"
    if start_journal.exists():
        return False, f"start journal remains: {start_journal}"
    return True, "ok"


def p3_ledger_aborted(
    binary: Path,
    repo: Path,
    common: Path,
    run_id: str,
    *,
    env: Mapping[str, str | os.PathLike[str] | None] | None = None,
    state_root: Path | None = None,
    home: Path | None = None,
) -> tuple[bool, str]:
    replay = run_af_env(
        ["replay", "--run", run_id],
        env=env,
        cwd=repo,
        binary=binary,
        state_root=state_root,
        home=home,
    )
    if replay.returncode != 0:
        return False, f"af replay exited {replay.returncode}: {replay.stdout}{replay.stderr}"
    recs = ledger_records(common, run_id)
    aborted = [r for r in recs if r.get("type") == "run.aborted"]
    if len(aborted) != 1:
        return False, f"expected 1 run.aborted record, got {len(aborted)}"
    if recs[-1].get("type") != "run.aborted":
        return False, f"last record is {recs[-1].get('type')}, expected run.aborted"
    return True, "ok"


def p4_stays_dead(
    scope_root_dir: Path,
    run_id: str,
    *,
    duration_s: float = 60.0,
    interval_s: float = 2.0,
    stimulate: Callable[[], None] | None = None,
    allow_no_stimulate: bool = False,
) -> tuple[bool, str]:
    if stimulate is None and not allow_no_stimulate:
        return False, "p4_stays_dead requires a stimulate callback (X19); pass allow_no_stimulate=True only in unit tests"
    scope = scope_root_dir / f"run-{run_id}"
    deadline = time.monotonic() + duration_s
    while True:
        if scope.exists():
            return False, f"scope {scope} reappeared"
        if stimulate is not None:
            stimulate()
            if scope.exists():
                return False, f"scope {scope} reappeared immediately after stimulate()"
        if time.monotonic() >= deadline:
            return True, "ok"
        time.sleep(min(interval_s, max(0.0, deadline - time.monotonic())))


def p5_no_failure_record_on_refusal(
    returncode: int,
    stdout: str,
    stderr: str,
    common: Path,
    run_id: str,
    *,
    verb: str,
    expected_ledger_len: int | None = None,
    expected_codes: Sequence[str] | None = None,
) -> tuple[bool, str]:
    if returncode not in (2, 3):
        return False, f"expected refusal exit code 2 or 3, got {returncode}"
    code: str | None = None
    if verb == "work":
        first_err = stderr.splitlines()[0] if stderr else ""
        m = re.match(r"^af: ([a-z0-9_]+)(?::|\s|$)", first_err)
        if not m:
            return False, f"expected stderr starting with 'af: <code>', got {first_err!r}"
        code = m.group(1)
    else:
        refused_obj = None
        for line in stdout.splitlines():
            s = line.strip()
            if not s.startswith("{"):
                continue
            try:
                obj = json.loads(s)
            except json.JSONDecodeError:
                continue
            if isinstance(obj, dict) and obj.get("scope") == "refused":
                refused_obj = obj
                break
        if refused_obj is None:
            return False, f"expected JSON status line with scope=refused, got {stdout!r}"
        raw_code = refused_obj.get("code")
        if not isinstance(raw_code, str) or not raw_code:
            return False, f"refused status line missing code: {refused_obj!r}"
        code = raw_code

    if expected_codes is not None and code not in expected_codes:
        return False, f"refusal code {code!r} not in expected {list(expected_codes)!r}"
    if code == "busy" and returncode != 3:
        return False, f"busy refusal must exit 3, got {returncode}"

    recs = ledger_records(common, run_id)
    aborted_idx = [i for i, r in enumerate(recs) if r.get("type") == "run.aborted"]
    if len(aborted_idx) != 1 or aborted_idx[0] != len(recs) - 1:
        return False, f"unexpected records relative to run.aborted: {[r.get('type') for r in recs]}"
    if expected_ledger_len is not None and len(recs) != expected_ledger_len:
        return False, f"ledger grew during refusal: len={len(recs)}, expected={expected_ledger_len}"
    return True, "ok"


def p6_harness_no_direct_writes(afdesk_dir: Path | None = None) -> tuple[bool, str]:
    """Static guard (M0.md §6.3 P6): harness/driver code never writes ledger, markers, claims, or cgroup files."""
    target_dir = afdesk_dir if afdesk_dir is not None else Path(__file__).resolve().parent
    forbidden_targets = (
        r"(ledger\.jsonl|control\.jsonl|abort\.intent|aborted\.json|"
        r"commit\.gate|cgroup\.(procs|kill|freeze|events|subtree_control))"
    )
    write_ops = r"""(write_text|write_bytes|O_WRONLY|O_RDWR|O_CREAT|open\([^\)]*["'][wa+])"""
    pattern_a = re.compile(f"{forbidden_targets}.*{write_ops}")
    pattern_b = re.compile(f"{write_ops}.*{forbidden_targets}")
    for filename in ("harness.py", "session_driver.py"):
        fpath = target_dir / filename
        if not fpath.is_file():
            return False, f"missing harness file {fpath}"
        for lineno, line in enumerate(fpath.read_text(encoding="utf-8").splitlines(), 1):
            stripped = line.strip()
            if stripped.startswith("#"):
                continue
            if pattern_a.search(line) or pattern_b.search(line):
                return False, f"P6 violation in {filename}:{lineno}: {line.strip()}"
    return True, "ok"


def p7_no_fork_after_recorded(
    fork_log: Path,
    fault_log: Path,
    target_points: tuple[str, ...] = ("abort.recorded", "reconcile.promoted"),
) -> tuple[bool, str]:
    if not fault_log.is_file():
        return False, f"fault_log missing: {fault_log}"
    recorded_ns: int | None = None
    for line in fault_log.read_text(encoding="utf-8", errors="replace").splitlines():
        parts = line.split()
        if len(parts) == 3 and parts[0] in target_points:
            recorded_ns = int(parts[2])
            break
    if recorded_ns is None:
        return False, f"none of {target_points} found in {fault_log}"
    if not fork_log.is_file():
        return False, f"fork_log missing: {fork_log}"
    fork_count = 0
    for lineno, line in enumerate(fork_log.read_text(encoding="utf-8", errors="replace").splitlines(), 1):
        if not line.strip():
            continue
        parts = line.split()
        if len(parts) != 2:
            return False, f"malformed fork_log line {lineno}: {line!r}"
        fork_ns = int(parts[1])
        fork_count += 1
        if fork_ns >= recorded_ns:
            return False, f"fork at {fork_ns} >= recorded at {recorded_ns}"
    if fork_count == 0:
        return False, f"fork_log is empty: {fork_log}"
    return True, "ok"
