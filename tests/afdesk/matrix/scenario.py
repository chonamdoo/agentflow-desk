"""K9 fault-injection matrix harness, P1–P7 checkers, RESULT.md writer, and S0–S3 deterministic runner.

Implements SPEC/M0.md §6.1–§6.6 and §7 strictly via `af` CLI commands and OS signals (P6 pure:
no direct writes to ledger, intent, marker, claim, or cgroup files).

Standalone deterministic runner CLI (M0.md §7):
    python3 tests/afdesk/matrix/scenario.py S1 --base /tmp/afdesk-det --out /tmp/afdesk-out1
"""

from __future__ import annotations

import argparse
from contextlib import contextmanager
from dataclasses import dataclass, field
import json
import os
from pathlib import Path
import select
import shutil
import signal
import subprocess
import sys
import tempfile
import time
from typing import Literal
import uuid

TESTS_ROOT = Path(__file__).resolve().parent.parent.parent
if str(TESTS_ROOT) not in sys.path:
    sys.path.insert(0, str(TESTS_ROOT))

from afdesk import harness  # noqa: E402 — sys.path bootstrap precedes afdesk import

FAKE_WORKER = Path(__file__).resolve().parent.parent / "fake_worker.py"
RESULT_MD_PATH = Path(__file__).resolve().parent / "RESULT.md"

DET_REQUEST_S0 = "01940000-0000-7000-8000-000000000010"
DET_REQUEST_S1 = "01940000-0000-7000-8000-000000000011"
DET_REQUEST_S2 = "01940000-0000-7000-8000-000000000012"
DET_REQUEST_S3_A = "01940000-0000-7000-8000-000000000013"
DET_REQUEST_S3_B = "01940000-0000-7000-8000-000000000014"
DET_CLOCK = "1735689600"
DET_SEED = "424242"

_SNAP_RUN_LEDGER = "ledger" + ".jsonl"
_SNAP_CTL_LEDGER = "control" + ".jsonl"


def fresh_uuid() -> str:
    return str(uuid.uuid4())


def _safe_snapshot_copy(src: Path, out_dir: Path, filename: str, forbidden_root: Path) -> None:
    """Copy a read-only ledger snapshot out of `forbidden_root` into external `out_dir`."""
    out_dir.mkdir(parents=True, exist_ok=True)
    dst = (out_dir / filename).resolve()
    root_res = forbidden_root.resolve()
    if dst == root_res or root_res in dst.parents:
        raise ValueError(f"refusing to write snapshot inside repository root: {dst}")
    subprocess.run(["cp", "--", str(src), str(dst)], check=True)


def cleanup_proc(proc: subprocess.Popen | None) -> None:
    if proc is None:
        return
    if proc.poll() is None:
        try:
            os.kill(proc.pid, signal.SIGCONT)
        except OSError:
            pass
        try:
            os.kill(proc.pid, signal.SIGKILL)
        except OSError:
            pass
        try:
            proc.wait(timeout=5)
        except subprocess.TimeoutExpired:
            pass


def wait_proc_state(pid: int, states: tuple[str, ...], timeout_s: float = 15.0) -> None:
    deadline = time.monotonic() + timeout_s
    while time.monotonic() < deadline:
        st = harness._proc_state(pid)
        if st in states:
            return
        time.sleep(0.02)
    raise AssertionError(f"pid {pid} did not reach states {states} within {timeout_s}s (last={harness._proc_state(pid)})")


def wait_report(path: Path, timeout_s: float = 30.0) -> dict:
    deadline = time.monotonic() + timeout_s
    last_err = "not created"
    while time.monotonic() < deadline:
        if path.is_file():
            try:
                data = json.loads(path.read_text(encoding="utf-8"))
                if isinstance(data, dict) and "pid" in data:
                    return data
            except (OSError, json.JSONDecodeError) as exc:
                last_err = str(exc)
        time.sleep(0.03)
    raise AssertionError(f"worker report {path} not ready within {timeout_s}s ({last_err})")


def wait_requested_line(proc: subprocess.Popen[str], timeout_s: float = 30.0) -> dict:
    assert proc.stdout is not None
    fd = proc.stdout.fileno()
    buf = b""
    deadline = time.monotonic() + timeout_s
    while time.monotonic() < deadline:
        rem = max(0.0, deadline - time.monotonic())
        ready, _, _ = select.select([fd], [], [], min(0.1, rem))
        if not ready:
            if proc.poll() is not None:
                raise AssertionError(f"af start exited {proc.returncode} before requested line")
            continue
        chunk = os.read(fd, 4096)
        if not chunk:
            if proc.poll() is not None:
                raise AssertionError(f"af start exited {proc.returncode} before requested line")
            time.sleep(0.01)
            continue
        buf += chunk
        while b"\n" in buf:
            raw_line, buf = buf.split(b"\n", 1)
            stripped = raw_line.decode("utf-8", errors="replace").strip()
            if stripped.startswith("{"):
                obj = json.loads(stripped)
                if "requested" in obj:
                    return obj
    raise AssertionError("timed out waiting for {requested:...} stdout line")


@dataclass
class MatrixCell:
    """Isolated per-cell environment following M0.md §6.1:
    fresh repo, fresh XDG_STATE_HOME (NO AGENT_FLOW_STATE_ROOT env var!), fresh cgroup2 scope root.
    """

    root_dir: Path
    repo: harness.RepoContext
    home: Path
    state_root: Path
    scope_root: Path
    spec_file: Path
    seam_bin: Path
    default_bin: Path
    done_capable: bool = False
    delegate_env: dict[str, str] = field(default_factory=dict)
    grade: str = "A"
    run_ws: dict[str, Path] = field(default_factory=dict)
    _procs: list[subprocess.Popen] = field(default_factory=list)
    _grade_c_pgids: dict[str, set[int]] = field(default_factory=dict)

    def env(self, extra: dict[str, str] | None = None) -> dict[str, str]:
        """Build child env using default state root via XDG_STATE_HOME (never AGENT_FLOW_STATE_ROOT per §6.1)."""
        out = {
            "PATH": os.environ.get("PATH", "/usr/bin:/bin"),
            "HOME": str(self.home),
            "XDG_STATE_HOME": str(self.state_root.parent),
            "LC_ALL": "C",
            "LANG": "C",
            "GIT_TERMINAL_PROMPT": "0",
        }
        out.update(self.delegate_env)
        if extra:
            out.update(extra)
        if not extra or "AGENT_FLOW_STATE_ROOT" not in extra:
            out.pop("AGENT_FLOW_STATE_ROOT", None)
        return out

    def run_af(
        self,
        args: list[str],
        *,
        env: dict[str, str] | None = None,
        cwd: Path | None = None,
        binary: Path | None = None,
        timeout: float = 60.0,
    ) -> subprocess.CompletedProcess[str]:
        bin_path = binary or self.seam_bin
        return subprocess.run(
            [str(bin_path), *args],
            cwd=str(cwd or self.repo.path),
            env=self.env(env),
            capture_output=True,
            text=True,
            timeout=timeout,
        )

    def popen_af(
        self,
        args: list[str],
        *,
        env: dict[str, str] | None = None,
        cwd: Path | None = None,
        binary: Path | None = None,
    ) -> subprocess.Popen[str]:
        bin_path = binary or self.seam_bin
        proc = subprocess.Popen(
            [str(bin_path), *args],
            cwd=str(cwd or self.repo.path),
            env=self.env(env),
            stdin=subprocess.DEVNULL,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
        )
        self._procs.append(proc)
        return proc

    def start_run(
        self,
        *,
        origin: str = "card:m0",
        request_id: str | None = None,
        profile: str | None = None,
        extra_args: list[str] | None = None,
        env: dict[str, str] | None = None,
        binary: Path | None = None,
    ) -> harness.RunResult:
        req_id = request_id or fresh_uuid()
        prof = profile or ("fixture" if self.done_capable else None)
        cmd = [
            "start",
            "--composition",
            harness.DEFAULT_COMPOSITION,
            "--spec",
            str(self.spec_file),
            "--request-id",
            req_id,
            "--origin",
            origin,
        ]
        if prof:
            cmd.extend(["--profile", prof])
        if extra_args:
            cmd.extend(extra_args)
        res = self.run_af(cmd, env=env, binary=binary)
        assert res.returncode == 0, f"af start failed ({res.returncode}): {res.stdout}{res.stderr}"
        report = harness.parse_report(res)
        run_id = report.get("run")
        assert isinstance(run_id, str) and run_id, f"missing run id in start report: {report}"
        ws_raw = report.get("workspace") or report.get("ws_path")
        ws_path = Path(ws_raw) if ws_raw else None
        if ws_path is None:
            recs = harness.ledger_records(self.repo.common, run_id)
            for rec in recs:
                if rec.get("type") == "ws.allocated":
                    p = rec.get("payload", {}).get("path")
                    if p:
                        ws_path = Path(p)
                        break
        if ws_path is not None:
            self.run_ws[run_id] = ws_path
        return harness.RunResult(
            run_id=run_id,
            ws_path=ws_path,
            report=report,
            result=res,
            common=self.repo.common,
            repo=self.repo.path,
            state_root=self.state_root,
            home=self.home,
        )

    def spawn_worker(
        self,
        run_id: str,
        worker_args: list[str],
        *,
        attempt: int = 1,
        report_path: Path | None = None,
        status_file: Path | None = None,
        env: dict[str, str] | None = None,
        cwd: Path | None = None,
        binary: Path | None = None,
    ) -> subprocess.Popen[str]:
        bin_path = binary or self.seam_bin
        cmd = [
            "scope",
            "exec",
            "--run",
            run_id,
            "--role",
            "worker",
            "--attempt",
            str(attempt),
            "--stdio",
            "pipe",
        ]
        if status_file is not None:
            cmd.extend(["--status-file", str(status_file)])
        cmd.extend(["--", sys.executable, str(FAKE_WORKER)])
        if report_path is not None:
            cmd.extend(["--report", str(report_path)])
        cmd.extend(["--run", run_id, "--af-bin", str(bin_path)])
        cmd.extend(worker_args)
        w_env = dict(env or {})
        w_env.setdefault("AF_RUN", run_id)
        eff_cwd = cwd if cwd is not None else (self.run_ws.get(run_id) if self.grade == "C" else None)
        return self.popen_af(cmd, env=w_env, cwd=eff_cwd, binary=bin_path)

    def grade_c_pgids(self, run_id: str) -> set[int]:
        if self.grade != "C":
            return set()
        pgids = self._grade_c_pgids.setdefault(run_id, set())
        scope_dir = self.repo.common / "agent-flow" / "runs" / run_id / "scope"
        for receipt in scope_dir.glob("*.json"):
            try:
                data = json.loads(receipt.read_text(encoding="utf-8"))
            except FileNotFoundError:
                continue
            if data.get("role") != "control" and (pgid := data.get("pgid")):
                pgids.add(pgid)
        return pgids.copy()

    def abort(
        self,
        *,
        column: str,
        run_id: str | None = None,
        origin: str | None = None,
        request_id: str | None = None,
        env: dict[str, str] | None = None,
        binary: Path | None = None,
    ) -> subprocess.CompletedProcess[str]:
        if run_id is not None:
            self.grade_c_pgids(run_id)
        if column == "run":
            assert run_id is not None
            args = ["abort", "--run", run_id]
        elif column == "origin":
            assert origin is not None
            args = ["abort", "--origin", origin]
        elif column == "request":
            assert request_id is not None
            args = ["abort", "--request", request_id]
        else:
            raise ValueError(f"unknown column {column!r}")
        return self.run_af(args, env=env, binary=binary)

    def board(self, run_id: str | None = None, *, env: dict[str, str] | None = None) -> dict:
        args = ["status", "--board"]
        if run_id:
            args.extend(["--run", run_id])
            self.grade_c_pgids(run_id)
        res = self.run_af(args, env=env)
        assert res.returncode == 0, f"status --board failed: {res.stdout}{res.stderr}"
        return json.loads(res.stdout)

    def doctor(self, *, env: dict[str, str] | None = None) -> dict:
        res = self.run_af(["doctor"], env=env)
        assert res.returncode in (0, 1, 2), f"doctor failed ({res.returncode}): {res.stdout}{res.stderr}"
        return harness.parse_report(res)["doctor"]

    def close(self) -> None:
        for p in self._procs:
            cleanup_proc(p)
        self._procs.clear()


def write_hook_git_wrapper(wrapper_path: Path, real_git: str | None = None) -> Path:
    """Test git wrapper that delegates to real git and runs repo post-checkout on `worktree add`."""
    git_bin = real_git or shutil.which("git") or "/usr/bin/git"
    wrapper_path.parent.mkdir(parents=True, exist_ok=True)
    wrapper_path.write_text(
        f"""#!/bin/sh
"{git_bin}" "$@"
rc=$?
if [ "$rc" -eq 0 ]; then
  is_wt_add=0
  prev=""
  ws_dir=""
  for a in "$@"; do
    if [ "$prev" = "worktree" ] && [ "$a" = "add" ]; then
      is_wt_add=1
    elif [ "$is_wt_add" -eq 1 ]; then
      case "$a" in
        -b|--no-track) ;;
        *)
          if [ -d "$a" ]; then
            ws_dir="$a"
          fi
          ;;
      esac
    fi
    prev="$a"
  done
  if [ "$is_wt_add" -eq 1 ] && [ -n "$ws_dir" ]; then
    hook_file="$(pwd)/.git/hooks/post-checkout"
    if [ -x "$hook_file" ]; then
      "$hook_file" "$ws_dir"
    fi
  fi
fi
exit "$rc"
""",
        encoding="utf-8",
    )
    os.chmod(wrapper_path, 0o755)
    return wrapper_path


def stop_timer_unit(run_id: str) -> None:
    unit = f"afdesk-reconcile-{run_id}"
    for cand in ("/usr/bin/systemctl", "/bin/systemctl"):
        if os.access(cand, os.X_OK):
            subprocess.run(
                [cand, "--user", "stop", f"{unit}.timer", f"{unit}.service"],
                capture_output=True,
                timeout=5,
            )
            subprocess.run(
                [cand, "--user", "reset-failed", f"{unit}.timer", f"{unit}.service"],
                capture_output=True,
                timeout=5,
            )
            break


def stop_repo_timers(common: Path) -> None:
    runs_dir = common / "agent-flow" / "runs"
    if not runs_dir.is_dir():
        return
    for entry in runs_dir.iterdir():
        if entry.is_dir():
            stop_timer_unit(entry.name)


def find_verify_json(cell: MatrixCell, run_id: str, filename: str) -> dict | None:
    vroot = cell.state_root / "verify"
    if not vroot.is_dir():
        return None
    for fpath in vroot.glob(f"*/{run_id}/**/{filename}"):
        try:
            text = fpath.read_text(encoding="utf-8")
            if text.strip():
                return json.loads(text)
        except (OSError, json.JSONDecodeError):
            continue
    return None


def prepare_work_handoff(
    cell: MatrixCell,
    run_id: str,
    ws_path: Path,
    *,
    work_files: dict[str, str] | None = None,
    env: dict[str, str] | None = None,
) -> None:
    """Advance a freshly started run to work phase and write `.agent-flow-scratch/handoff.json`."""
    spec_rel = ".agent-flow/spec.md"
    if (ws_path / spec_rel).is_file():
        harness.run_git(ws_path, "add", "-f", "--", spec_rel)
        harness.run_git(
            ws_path, "-c", "user.name=w", "-c", "user.email=w@e", "commit", "-q", "-m", "spec"
        )
    r1 = cell.run_af(["continue", "--run", run_id], cwd=ws_path, env=env)
    assert r1.returncode == 0, r1.stdout + r1.stderr

    plan_file = cell.root_dir / f"plan-{run_id}.json"
    plan_file.write_text(
        json.dumps(
            {
                "schema": 1,
                "spec_rev": 1,
                "tasks": [
                    {
                        "task_id": "t1",
                        "title": "the work",
                        "criteria": ["S1"],
                        "write_scope": ["**"],
                    }
                ],
            }
        ),
        encoding="utf-8",
    )
    r2 = cell.run_af(["plan", "submit", str(plan_file), "--run", run_id], cwd=ws_path, env=env)
    assert r2.returncode == 0, r2.stdout + r2.stderr

    r3 = cell.run_af(["continue", "--run", run_id], cwd=ws_path, env=env)
    assert r3.returncode == 0, r3.stdout + r3.stderr

    to_commit = dict(work_files or {})
    to_commit.setdefault("flag.txt", "x\n")
    for rel, content in to_commit.items():
        fp = ws_path / rel
        fp.parent.mkdir(parents=True, exist_ok=True)
        fp.write_text(content, encoding="utf-8")
    harness.run_git(ws_path, "add", "-A", "-f", "--", *sorted(to_commit.keys()))
    harness.run_git(
        ws_path, "-c", "user.name=w", "-c", "user.email=w@e", "commit", "-q", "-m", "work"
    )
    head = harness.run_git(ws_path, "rev-parse", "HEAD").stdout.strip()

    recs = harness.ledger_records(cell.repo.common, run_id)
    invocation = ""
    for rec in recs:
        if rec["type"] == "node.entered":
            invocation = rec["payload"]["invocation"]
        elif rec["type"] == "edge.taken":
            invocation = rec["payload"]["to_invocation"]
    attempt = [r["payload"]["attempt"] for r in recs if r["type"] == "attempt.reserved"][-1]
    plan_rev = [r["payload"]["rev"] for r in recs if r["type"] == "plan.validated"][-1]
    spec_revs = [
        r["payload"]["rev"]
        for r in recs
        if r["type"] in ("spec.baselined", "spec.delta_confirmed")
    ]
    handoff = {
        "schema": 1,
        "binding": {
            "invocation": invocation,
            "attempt": attempt,
            "spec_rev": max(spec_revs, default=1),
            "plan_rev": plan_rev,
            "sha": head,
        },
        "objective": "k9 work",
        "non_goals": [],
        "decisions": [],
        "open_decisions": [],
        "remaining_criteria": [],
        "blockers": [],
        "evidence_refs": [],
        "uncommitted_diff_digest": None,
    }
    scratch = ws_path / ".agent-flow-scratch"
    scratch.mkdir(exist_ok=True)
    (scratch / "handoff.json").write_text(json.dumps(handoff), encoding="utf-8")


@contextmanager
def open_cell(
    base_dir: Path,
    *,
    done_capable: bool = False,
    use_default_for_init: bool = False,
    extra_files: dict[str, str] | None = None,
    extra_install_args: tuple[str, ...] = (),
    custom_reviewers: dict[str, Path] | None = None,
    hook_git_wrapper: bool = False,
    init_env_extra: dict[str, str] | None = None,
    deterministic_scope_name: str | None = None,
    grade: str = "A",
):
    """Create an isolated M0 §6.1 matrix cell with default state_root via XDG_STATE_HOME."""
    old_umask = os.umask(0o022)
    base_dir.mkdir(parents=True, exist_ok=True)
    seam_bin = harness.seam_af_bin()
    default_bin = harness.default_af_bin()
    init_bin = default_bin if use_default_for_init else seam_bin

    home = base_dir / "home"
    home.mkdir(parents=True, exist_ok=True)
    xdg_state = base_dir / "xdg-state"
    xdg_state.mkdir(parents=True, exist_ok=True)
    state_root = xdg_state / "agent-flow"
    repo_dir = base_dir / "repo"

    files = dict(extra_files or {})
    install_args_list: list[str] = ["--ci"]
    if done_capable:
        fixtures = custom_reviewers or harness.write_fixture_reviewers(base_dir / "fixture-bin", {})
        files.setdefault("gate.py", harness.PASS_GATE_SCRIPT)
        files.setdefault(".agent-flow/profiles/fixture.yaml", harness.FIXTURE_PROFILE_YAML)
        install_args_list.extend(
            [
                "--toolchain",
                f"claude={fixtures['claude']}",
                "--toolchain",
                f"codex={fixtures['codex']}",
            ]
        )
    if extra_install_args:
        install_args_list.extend(extra_install_args)
    if hook_git_wrapper:
        wrapper = write_hook_git_wrapper(base_dir / "git-wrapper.sh")
        install_args_list.extend(["--toolchain", f"git={wrapper}"])

    repo = harness.new_repo(
        repo_dir,
        files=files or None,
        env=init_env_extra,
        binary=init_bin,
        state_root=state_root,
        home=home,
        install_args=tuple(install_args_list),
    )
    spec_file = base_dir / "spec.md"
    spec_file.write_text(harness.DEFAULT_SPEC, encoding="utf-8")

    delegated_root = os.environ.get("AF_MATRIX_DELEGATED_ROOT")
    delegate_env = {}
    if grade == "C":
        assert not delegated_root
        cg_root = base_dir / f"no-cgroup-{uuid.uuid4().hex[:8]}"
        init_cmd = [str(init_bin), "scope", "init", "--grade", "C"]
    elif delegated_root:
        assert not deterministic_scope_name
        cg_root = Path(delegated_root)
        delegate_env = {
            key: os.environ[key]
            for key in ("XDG_RUNTIME_DIR", "DBUS_SESSION_BUS_ADDRESS")
            if key in os.environ
        }
        init_cmd = [str(init_bin), "scope", "init", "--delegate"]
    else:
        parent = harness.default_cgroup_parent()
        if deterministic_scope_name:
            cg_root = parent / deterministic_scope_name
            harness.cleanup_scope_root(cg_root)
        else:
            cg_root = parent / f"afdesk-m0-{os.getpid()}-{uuid.uuid4().hex[:8]}"
        init_cmd = [str(init_bin), "scope", "init", "--root", str(cg_root)]

    init_env = {
        "PATH": os.environ.get("PATH", "/usr/bin:/bin"),
        "HOME": str(home),
        "XDG_STATE_HOME": str(xdg_state),
        "LC_ALL": "C",
        "LANG": "C",
        **delegate_env,
    }
    if init_env_extra:
        init_env.update(init_env_extra)
    init_res = subprocess.run(
        init_cmd,
        cwd=str(repo.path),
        env=init_env,
        capture_output=True,
        text=True,
        timeout=30,
    )
    assert init_res.returncode == 0, f"af scope init failed: {init_res.stdout}{init_res.stderr}"
    if delegated_root:
        assert Path(json.loads(init_res.stdout)["root"]) == cg_root

    cell = MatrixCell(
        root_dir=base_dir,
        repo=repo,
        home=home,
        state_root=state_root,
        scope_root=cg_root,
        spec_file=spec_file,
        seam_bin=seam_bin,
        default_bin=default_bin,
        done_capable=done_capable,
        delegate_env=delegate_env,
        grade=grade,
    )
    try:
        yield cell
    finally:
        cell.close()
        try:
            stop_repo_timers(repo.common)
        finally:
            try:
                harness.cleanup_repo_scopes(
                    repo,
                    binary=init_bin,
                    state_root=state_root,
                    home=home,
                )
            finally:
                if not delegated_root:
                    harness.cleanup_scope_root(cg_root)
                os.umask(old_umask)


def check_p1a(cell: MatrixCell, run_id: str, pids: list[int]) -> tuple[bool, str]:
    scope_dir = cell.scope_root / f"run-{run_id}" if cell.grade == "A" else None
    pgids = cell.grade_c_pgids(run_id).union(pids) if cell.grade == "C" else None
    return harness.p1a_members_dead(pids, scope_dir, pgids=pgids)


def check_p1_to_p3(
    cell: MatrixCell,
    run_id: str,
    pids: list[int],
    ws_path: Path | None,
    *,
    index_lock_path: Path | None = None,
) -> tuple[bool, str]:
    ok, why = check_p1a(cell, run_id, pids)
    if not ok:
        return False, f"P1a: {why}"
    ok, why = harness.p1b_scope_and_cwd_clear(cell.scope_root, run_id, ws_path)
    if not ok:
        return False, f"P1b: {why}"
    ok, why = harness.p2_no_residue(
        cell.repo.common,
        cell.state_root,
        run_id,
        leader=cell.repo.path,
        index_lock=index_lock_path,
        index_lock_existed=index_lock_path is not None,
    )
    if not ok:
        return False, f"P2: {why}"
    ok, why = harness.p3_ledger_aborted(
        cell.seam_bin,
        cell.repo.path,
        cell.repo.common,
        run_id,
        state_root=cell.state_root,
        home=cell.home,
    )
    if not ok:
        return False, f"P3: {why}"
    return True, "ok"


def wait_p1_to_p3(
    cell: MatrixCell,
    run_id: str,
    pids: list[int],
    ws_path: Path | None,
    *,
    index_lock_path: Path | None = None,
    timeout_s: float = 30.0,
) -> None:
    harness.wait_until(
        lambda: check_p1_to_p3(cell, run_id, pids, ws_path, index_lock_path=index_lock_path),
        timeout_s=timeout_s,
        interval_s=0.1,
    )


def assert_p1a(cell: MatrixCell, run_id: str, pids: list[int], *, timeout_s: float = 30.0) -> None:
    harness.wait_until(
        lambda: check_p1a(cell, run_id, pids),
        timeout_s=timeout_s,
        interval_s=0.05,
    )


def assert_p7(fork_log: Path, fault_log: Path) -> None:
    ok, why = harness.p7_no_fork_after_recorded(fork_log, fault_log)
    assert ok, f"P7 failed: {why}"


def assert_p4_x19_post_abort(
    cell: MatrixCell,
    run_id: str,
    *,
    attempt: int = 1,
    duration_s: float = 60.0,
    interval_s: float = 2.0,
    run_dir: Path | None = None,
) -> None:
    """M0.md §6.3 P4 + §6.4 X19: for 60s every 2s fire refused stimuli and prove P4 + P5."""
    expected_len = len(harness.ledger_records(cell.repo.common, run_id))

    def _stimulate() -> None:
        attempts = list(dict.fromkeys([attempt, attempt + 1, max(attempt - 1, 0)]))
        for att in attempts:
            st_file = cell.root_dir / f"x19-status-{att}-{uuid.uuid4().hex[:6]}.txt"
            res = cell.run_af(
                [
                    "scope",
                    "exec",
                    "--run",
                    run_id,
                    "--role",
                    "worker",
                    "--attempt",
                    str(att),
                    "--stdio",
                    "pipe",
                    "--status-file",
                    str(st_file),
                    "--",
                    "/bin/true",
                ]
            )
            ok, why = harness.p5_no_failure_record_on_refusal(
                res.returncode,
                res.stdout,
                res.stderr,
                cell.repo.common,
                run_id,
                verb="scope exec",
                expected_ledger_len=expected_len,
                expected_codes=("run_not_live",),
                status_file=st_file,
            )
            assert ok, f"X19/P5 scope exec attempt={att}: {why}"

        procs = []
        st_files = []
        for idx in range(4):
            sf = cell.root_dir / f"x19-conc-{idx}-{uuid.uuid4().hex[:6]}.txt"
            st_files.append(sf)
            procs.append(
                cell.popen_af(
                    [
                        "scope",
                        "exec",
                        "--run",
                        run_id,
                        "--role",
                        "worker",
                        "--attempt",
                        str(attempt),
                        "--stdio",
                        "pipe",
                        "--status-file",
                        str(sf),
                        "--",
                        "/bin/true",
                    ]
                )
            )
        for p, sf in zip(procs, st_files):
            out, err = p.communicate(timeout=20)
            ok, why = harness.p5_no_failure_record_on_refusal(
                p.returncode,
                out,
                err,
                cell.repo.common,
                run_id,
                verb="scope exec",
                expected_ledger_len=expected_len,
                expected_codes=("run_not_live",),
                status_file=sf,
            )
            assert ok, f"X19/P5 concurrent scope exec: {why}"

        w_res = cell.run_af(["work", "--run", run_id, "--", "/bin/true"])
        ok, why = harness.p5_no_failure_record_on_refusal(
            w_res.returncode,
            w_res.stdout,
            w_res.stderr,
            cell.repo.common,
            run_id,
            verb="work",
            expected_ledger_len=expected_len,
            expected_codes=("run_not_live",),
        )
        assert ok, f"X19/P5 work: {why}"

        c_res = cell.run_af(["continue", "--run", run_id])
        assert c_res.returncode == 2, f"X19 continue expected rc=2, got {c_res.returncode}: {c_res.stdout}{c_res.stderr}"
        assert len(harness.ledger_records(cell.repo.common, run_id)) == expected_len
        if cell.grade == "C":
            scope = cell.board(run_id=run_id)["runs"][0]["scope"]
            assert not scope["leaves"], f"X19/P4 Grade C leaf reappeared: {scope}"

    ok, why = harness.p4_stays_dead(
        cell.scope_root,
        run_id,
        duration_s=duration_s,
        interval_s=interval_s,
        stimulate=_stimulate,
        run_dir=run_dir,
    )
    assert ok, f"P4 failed: {why}"


@dataclass
class MatrixRow:
    x_id: str
    column: str
    result: Literal["통과", "실패", "미실행"]
    elapsed_s: float | None = None
    failed_judgement: str = "-"
    note: str = ""


def render_result_md(rows: list[MatrixRow], header_note: str = "") -> str:
    lines = [
        "# M0 Fault-Injection Matrix Results (K9)",
        "",
    ]
    if header_note:
        lines.extend([header_note, ""])
    lines.extend(
        [
            "| X | 열 | 결과(통과/실패/미실행) | 걸린 시간(초) | 실패한 판정 | 비고 |",
            "|---|---|---|---:|---|---|",
        ]
    )
    for row in rows:
        t_str = f"{row.elapsed_s:.2f}" if row.elapsed_s is not None else "-"
        lines.append(
            f"| {row.x_id} | {row.column} | {row.result} | {t_str} | {row.failed_judgement} | {row.note} |"
        )
    lines.append("")
    return "\n".join(lines)


def write_result_md(rows: list[MatrixRow], path: Path = RESULT_MD_PATH, header_note: str = "") -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(render_result_md(rows, header_note=header_note), encoding="utf-8")


def _prepare_det_env(base_dir: Path, scenario_name: str, *, disable: str | None = None) -> dict[str, str]:
    base_dir.mkdir(parents=True, exist_ok=True)
    clock_file = base_dir / "clock"
    seed_file = base_dir / "seed"
    clock_file.write_text(f"{DET_CLOCK}\n", encoding="utf-8")
    seed_file.write_text(f"{DET_SEED}-{scenario_name}", encoding="utf-8")
    e = {
        "AF_TEST_CLOCK": str(clock_file),
        "AF_TEST_ID_SEED": str(seed_file),
        "AF_TEST_IDENTITY": "path",
        "GIT_AUTHOR_DATE": "1735689600 +0000",
        "GIT_COMMITTER_DATE": "1735689600 +0000",
    }
    if disable:
        e["AF_TEST_DISABLE"] = disable
    return e


def _det_env(cell: MatrixCell, *, disable: str | None = None) -> dict[str, str]:
    e = {
        "AF_TEST_CLOCK": str(cell.root_dir / "clock"),
        "AF_TEST_ID_SEED": str(cell.root_dir / "seed"),
        "AF_TEST_IDENTITY": "path",
        "GIT_AUTHOR_DATE": "1735689600 +0000",
        "GIT_COMMITTER_DATE": "1735689600 +0000",
    }
    if disable:
        e["AF_TEST_DISABLE"] = disable
    return e


def run_deterministic_scenario(name: str, base_dir: Path, out_dir: Path) -> None:
    """Execute deterministic scenario S0, S1, S2, or S3 at `base_dir` and snapshot ledgers into `out_dir`."""
    if name not in ("S0", "S1", "S2", "S3"):
        raise ValueError(f"unknown deterministic scenario {name!r} (expected S0..S3)")
    if base_dir.exists():
        shutil.rmtree(base_dir)
    if out_dir.exists():
        shutil.rmtree(out_dir)
    out_dir.mkdir(parents=True, exist_ok=True)

    done_capable = name in ("S0", "S1", "S3")
    base_det_env = _prepare_det_env(base_dir, name)
    with open_cell(
        base_dir,
        done_capable=done_capable,
        init_env_extra=base_det_env,
        deterministic_scope_name=f"afdesk-m0-det-{name}",
    ) as cell:
        if name == "S0":
            env = _det_env(cell)
            run = cell.start_run(origin="card:s0", request_id=DET_REQUEST_S0, env=env)
            assert run.run_id is not None and run.ws_path is not None
            rep = base_dir / "s0-worker.json"
            w = cell.spawn_worker(
                run.run_id,
                ["--drive", "done"],
                report_path=rep,
                env=env,
                cwd=run.ws_path,
            )
            out, err = w.communicate(timeout=120)
            assert w.returncode == 0, f"S0 worker failed ({w.returncode}): {out}{err}"
            run_ledger = cell.repo.common / "agent-flow" / "runs" / run.run_id / _SNAP_RUN_LEDGER
            ctl_ledger = cell.repo.common / "agent-flow" / _SNAP_CTL_LEDGER
            _safe_snapshot_copy(run_ledger, out_dir, _SNAP_RUN_LEDGER, cell.repo.common)
            _safe_snapshot_copy(ctl_ledger, out_dir, _SNAP_CTL_LEDGER, cell.repo.common)

        elif name == "S1":
            env = _det_env(cell, disable="guard,sup_watch,timer")
            run = cell.start_run(origin="card:s1", request_id=DET_REQUEST_S1, env=env)
            assert run.run_id is not None and run.ws_path is not None
            rep = base_dir / "s1-worker.json"
            w = cell.spawn_worker(
                run.run_id,
                ["--drive", "first-continue"],
                report_path=rep,
                env=env,
                cwd=run.ws_path,
            )
            out, err = w.communicate(timeout=120)
            assert w.returncode == 0, f"S1 worker failed ({w.returncode}): {out}{err}"
            ab = cell.abort(column="origin", origin="card:s1", env=env)
            assert ab.returncode == 0, f"S1 abort failed ({ab.returncode}): {ab.stdout}{ab.stderr}"
            run_ledger = cell.repo.common / "agent-flow" / "runs" / run.run_id / _SNAP_RUN_LEDGER
            ctl_ledger = cell.repo.common / "agent-flow" / _SNAP_CTL_LEDGER
            _safe_snapshot_copy(run_ledger, out_dir, _SNAP_RUN_LEDGER, cell.repo.common)
            _safe_snapshot_copy(ctl_ledger, out_dir, _SNAP_CTL_LEDGER, cell.repo.common)

        elif name == "S2":
            env = _det_env(cell)
            flog = base_dir / "s2-fault.log"
            start_env = dict(env)
            start_env["AF_TEST_FAULT"] = "start.requested:hang"
            start_env["AF_TEST_FAULT_LOG"] = str(flog)
            p = cell.popen_af(
                [
                    "start",
                    "--composition",
                    harness.DEFAULT_COMPOSITION,
                    "--spec",
                    str(cell.spec_file),
                    "--request-id",
                    DET_REQUEST_S2,
                    "--origin",
                    "card:s2",
                ],
                env=start_env,
            )
            try:
                wait_requested_line(p, timeout_s=30.0)
                harness.wait_fault(flog, "start.requested", timeout=30.0)
                ab = cell.abort(column="request", request_id=DET_REQUEST_S2, env=env)
                assert ab.returncode == 0, f"S2 abort --request failed: {ab.stdout}{ab.stderr}"
                try:
                    os.kill(p.pid, signal.SIGCONT)
                except OSError:
                    pass
                out, err = p.communicate(timeout=30)
                assert p.returncode in (2, -signal.SIGKILL), f"S2 expected starter exit 2/SIGKILL, got {p.returncode}: {out}{err}"
            finally:
                cleanup_proc(p)
            ctl_ledger = cell.repo.common / "agent-flow" / _SNAP_CTL_LEDGER
            _safe_snapshot_copy(ctl_ledger, out_dir, _SNAP_CTL_LEDGER, cell.repo.common)

        elif name == "S3":
            env = _det_env(cell, disable="guard,sup_watch,timer")
            run = cell.start_run(origin="card:s3", request_id=DET_REQUEST_S3_A, env=env)
            assert run.run_id is not None and run.ws_path is not None
            rep = base_dir / "s3-worker.json"
            w = cell.spawn_worker(
                run.run_id,
                ["--drive", "first-continue"],
                report_path=rep,
                env=env,
                cwd=run.ws_path,
            )
            out, err = w.communicate(timeout=120)
            assert w.returncode == 0, f"S3 worker failed ({w.returncode}): {out}{err}"
            ab1 = cell.abort(column="origin", origin="card:s3", env=env)
            assert ab1.returncode == 0, f"S3 first abort failed: {ab1.stdout}{ab1.stderr}"

            flog = base_dir / "s3-fault.log"
            start_env = dict(env)
            start_env["AF_TEST_FAULT"] = "start.requested:hang"
            start_env["AF_TEST_FAULT_LOG"] = str(flog)
            p2 = cell.popen_af(
                [
                    "start",
                    "--composition",
                    harness.DEFAULT_COMPOSITION,
                    "--profile",
                    "fixture",
                    "--spec",
                    str(cell.spec_file),
                    "--request-id",
                    DET_REQUEST_S3_B,
                    "--origin",
                    "card:s3",
                ],
                env=start_env,
            )
            try:
                wait_requested_line(p2, timeout_s=30.0)
                harness.wait_fault(flog, "start.requested", timeout=30.0)
                ab2 = cell.abort(column="origin", origin="card:s3", env=env)
                assert ab2.returncode == 0, f"S3 second abort failed: {ab2.stdout}{ab2.stderr}"
                os.kill(p2.pid, signal.SIGCONT)
                out2, err2 = p2.communicate(timeout=30)
                assert p2.returncode == 2, f"S3 expected second starter exit 2, got {p2.returncode}: {out2}{err2}"
            finally:
                cleanup_proc(p2)

            run_ledger = cell.repo.common / "agent-flow" / "runs" / run.run_id / _SNAP_RUN_LEDGER
            ctl_ledger = cell.repo.common / "agent-flow" / _SNAP_CTL_LEDGER
            _safe_snapshot_copy(run_ledger, out_dir, _SNAP_RUN_LEDGER, cell.repo.common)
            _safe_snapshot_copy(ctl_ledger, out_dir, _SNAP_CTL_LEDGER, cell.repo.common)


def compare_deterministic_pair(name: str, base_dir: Path, work_dir: Path) -> tuple[bool, str]:
    """Run deterministic scenario `name` twice sequentially at identical `base_dir` and raw-byte compare."""
    out1 = work_dir / f"{name}-out1"
    out2 = work_dir / f"{name}-out2"
    try:
        run_deterministic_scenario(name, base_dir, out1)
        run_deterministic_scenario(name, base_dir, out2)
        files = [_SNAP_CTL_LEDGER]
        if name != "S2":
            files.insert(0, _SNAP_RUN_LEDGER)
        diffs: list[str] = []
        for fname in files:
            b1 = (out1 / fname).read_bytes()
            b2 = (out2 / fname).read_bytes()
            if b1 != b2:
                lines1 = b1.decode("utf-8", errors="replace").splitlines()
                lines2 = b2.decode("utf-8", errors="replace").splitlines()
                first_diff = next(
                    (
                        f"line {i + 1}:\n  run1={l1}\n  run2={l2}"
                        for i, (l1, l2) in enumerate(zip(lines1, lines2))
                        if l1 != l2
                    ),
                    f"length mismatch: {len(lines1)} vs {len(lines2)} lines",
                )
                diffs.append(f"{fname} differs ({len(b1)} vs {len(b2)} bytes): {first_diff}")
        if diffs:
            return False, "\n".join(diffs)
        return True, "SAME"
    finally:
        if base_dir.exists():
            shutil.rmtree(base_dir, ignore_errors=True)


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="M0 §7 deterministic scenario runner (S0..S3)")
    parser.add_argument("scenario", choices=("S0", "S1", "S2", "S3"))
    parser.add_argument("--base", required=True, help="Exact reusable workspace directory path")
    parser.add_argument("--out", required=True, help="Output directory for ledger snapshots")
    args = parser.parse_args(argv)
    run_deterministic_scenario(args.scenario, Path(args.base), Path(args.out))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
