from __future__ import annotations

import contextlib
import ctypes
from dataclasses import dataclass, field
import errno
import fcntl
import json
import os
from pathlib import Path
import pty
import shlex
import shutil
import signal
import subprocess
import sys
import termios
import threading
import time
import uuid

import pytest

TESTS_ROOT = Path(__file__).resolve().parent.parent
if str(TESTS_ROOT) not in sys.path:
    sys.path.insert(0, str(TESTS_ROOT))

from afdesk import harness
from afdesk.matrix import scenario

FAKE_WORKER = Path(__file__).resolve().parent / "fake_worker.py"


def _fresh_uuid() -> str:
    ts_ms = int(time.time() * 1000) & 0xFFFFFFFFFFFF
    rand = uuid.uuid4().bytes
    raw = bytearray(16)
    raw[0:6] = ts_ms.to_bytes(6, "big")
    raw[6:16] = rand[6:16]
    raw[6] = (raw[6] & 0x0F) | 0x70
    raw[8] = (raw[8] & 0x3F) | 0x80
    return str(uuid.UUID(bytes=bytes(raw)))


def _cleanup_proc(proc: subprocess.Popen | None) -> None:
    if proc is None:
        return
    if proc.poll() is None:
        try:
            proc.kill()
        except OSError:
            pass
    try:
        proc.wait(timeout=5)
    except subprocess.TimeoutExpired:
        pass


def _kill_pid_best_effort(pid: int | None) -> None:
    if pid is None or pid <= 0:
        return
    try:
        os.kill(pid, signal.SIGKILL)
    except OSError:
        pass


def _fixture_pid_version(pid: int) -> int | None:
    if pid <= 1:
        return None
    lib = ctypes.CDLL("/usr/lib/libSystem.B.dylib")
    # proc_bsdinfowithuniqid: PID at byte 12 and PID version at byte 168.
    info = ctypes.create_string_buffer(192)
    if lib.proc_pidinfo(pid, 18, 0, info, ctypes.sizeof(info)) != ctypes.sizeof(info):
        return None
    if ctypes.c_uint32.from_buffer(info, 12).value != pid:
        return None
    return ctypes.c_uint32.from_buffer(info, 168).value


def _wait_report(path: Path, timeout_s: float = 30.0) -> dict:
    dl = time.monotonic() + timeout_s
    while time.monotonic() < dl:
        if path.is_file():
            try:
                data = json.loads(path.read_text(encoding="utf-8"))
                if isinstance(data, dict) and "pid" in data:
                    return data
            except json.JSONDecodeError:
                pass
        time.sleep(0.02)
    raise TimeoutError(f"worker report not written to {path} within {timeout_s}s")


def _wait_proc_state(pid: int, states: tuple[str, ...], timeout_s: float = 15.0) -> None:
    dl = time.monotonic() + timeout_s
    while time.monotonic() < dl:
        st = harness._proc_state(pid)
        if st in states:
            return
        time.sleep(0.02)
    raise TimeoutError(f"pid {pid} did not reach state {states!r} (last={harness._proc_state(pid)!r})")


def _wait_dead(pids: list[int], timeout_s: float = 15.0) -> None:
    harness.wait_until(
        lambda: harness.p1a_members_dead(pids),
        timeout_s=timeout_s,
        interval_s=0.05,
    )


def _board(cell: GradeDCell, run_id: str | None = None) -> dict:
    args = ["status", "--board"]
    if run_id is not None:
        args.extend(["--run", run_id])
    res = cell.run_af(args, binary=cell.default_bin)
    assert res.returncode == 0, res.stdout + res.stderr
    return harness.parse_report(res)


@dataclass
class GradeDCell:
    root_dir: Path
    repo: harness.RepoContext
    home: Path
    state_root: Path
    scope_root: Path
    spec_file: Path
    seam_bin: Path
    default_bin: Path
    done_capable: bool = False
    grade: str = "D"
    _procs: list[subprocess.Popen] = field(default_factory=list)
    _extra_pids: dict[int, int] = field(default_factory=dict)
    origins: dict[str, str] = field(default_factory=dict)
    worker_pgids: dict[str, set[int]] = field(default_factory=dict)

    def abort_args(self, run_id: str, selector: str) -> list[str]:
        return ["abort", selector, self.origins[run_id] if selector == "--origin" else run_id]

    def record_worker_group(self, run_id: str, pid: int) -> None:
        receipt = next(r for r in self.receipts(run_id) if (r.get("child") or {}).get("pid") == pid)
        assert receipt["pgid"] == pid == os.getpgid(pid), receipt
        assert receipt["pgid_leader_start_time"] == receipt["child"]["start_time"], receipt
        self.worker_pgids.setdefault(run_id, set()).add(receipt["pgid"])

    def receipts(self, run_id: str) -> list[dict]:
        scope = self.repo.common / "agent-flow" / "runs" / run_id / "scope"
        return [json.loads(path.read_text(encoding="utf-8")) for path in scope.glob("*.json")]

    def env(self, extra: dict[str, str] | None = None) -> dict[str, str]:
        out = {
            "PATH": os.environ.get("PATH", "/usr/bin:/bin"),
            "HOME": str(self.home),
            "XDG_STATE_HOME": str(self.state_root.parent),
            "LC_ALL": "C",
            "LANG": "C",
            "GIT_TERMINAL_PROMPT": "0",
        }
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
        bin_path = binary or self.default_bin
        return subprocess.run(
            [str(bin_path), *args],
            cwd=str(cwd or self.repo.path),
            env=self.env(env),
            capture_output=True,
            text=True,
            timeout=timeout,
            check=False,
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

    def start_args(self, origin: str, request_id: str, profile: str | None = None) -> list[str]:
        args = [
            "start", "--composition", harness.DEFAULT_COMPOSITION,
            "--spec", str(self.spec_file), "--request-id", request_id, "--origin", origin,
        ]
        selected_profile = profile or ("fixture" if self.done_capable else None)
        if selected_profile is not None:
            args.extend(["--profile", selected_profile])
        return args

    def start_run(
        self,
        *,
        origin: str = "card:k18",
        request_id: str | None = None,
        profile: str | None = None,
        binary: Path | None = None,
    ) -> harness.RunResult:
        cmd = self.start_args(origin, request_id or _fresh_uuid(), profile)
        res = self.run_af(cmd, binary=binary)
        assert res.returncode == 0, f"af start failed: {res.stdout}{res.stderr}"
        rep = harness.parse_report(res)
        run_id = rep.get("run")
        assert isinstance(run_id, str) and run_id, rep
        self.origins[run_id] = origin
        ws_raw = rep.get("workspace") or rep.get("ws_path")
        ws_path = Path(ws_raw) if ws_raw else None
        if ws_path is None:
            for rec in harness.ledger_records(self.repo.common, run_id):
                if rec.get("type") == "ws.allocated":
                    p = rec.get("payload", {}).get("path")
                    if p:
                        ws_path = Path(p)
                        break
        return harness.RunResult(
            run_id=run_id,
            ws_path=ws_path,
            report=rep,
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
        report_path: Path | None = None,
        status_file: Path | None = None,
        env: dict[str, str] | None = None,
        cwd: Path | None = None,
        binary: Path | None = None,
        attempt: str = "1",
    ) -> subprocess.Popen[str]:
        resolved_cwd = cwd
        if resolved_cwd is None:
            for rec in harness.ledger_records(self.repo.common, run_id):
                if rec.get("type") == "ws.allocated":
                    p = rec.get("payload", {}).get("path")
                    if p:
                        resolved_cwd = Path(p)
                        break
        cmd = ["scope", "exec", "--run", run_id, "--role", "worker", "--attempt", attempt]
        if status_file is not None:
            cmd.extend(["--status-file", str(status_file)])
        cmd.extend(["--", sys.executable, str(FAKE_WORKER), *worker_args])
        if report_path is not None and "--report" not in worker_args:
            cmd.extend(["--report", str(report_path)])
        return self.popen_af(cmd, cwd=resolved_cwd, env=env, binary=binary or self.default_bin)

    def track_fixture_pids(self, *pids: int) -> None:
        for pid in pids:
            version = _fixture_pid_version(pid)
            if version is not None:
                self._extra_pids.setdefault(pid, version)

    def kill_fixture_pid(self, pid: int) -> None:
        if pid in self._extra_pids:
            lib = ctypes.CDLL("/usr/lib/libSystem.B.dylib")
            signal_with_token = getattr(lib, "proc_signal_with_audittoken", None)
            if signal_with_token is not None:
                token = (ctypes.c_uint32 * 8)()
                token[5], token[7] = pid, self._extra_pids[pid]
                signal_with_token(ctypes.byref(token), signal.SIGKILL)

    def close(self) -> None:
        for pid in self._extra_pids:
            self.kill_fixture_pid(pid)
        for p in self._procs:
            _cleanup_proc(p)
        self._procs.clear()


def _fixture_python() -> Path:
    clt = Path("/Library/Developer/CommandLineTools/usr/bin/python3")
    return clt if os.access(clt, os.X_OK) else Path(sys.executable).resolve()


def _age_index_lock(cell: GradeDCell, run_id: str, lock: Path) -> None:
    policy = next(
        r["payload"]
        for r in harness.ledger_records(cell.repo.common, run_id)
        if r["type"] == "policy.pinned"
    )
    min_age = policy.get("stale_lock_min_age_s")
    if min_age is None:
        min_age = 30
    old = time.time() - min_age - 2
    os.utime(lock, (old, old))


@contextlib.contextmanager
def open_grade_d_cell(
    base_dir: Path,
    *,
    done_capable: bool = False,
    hook_git_wrapper: bool = False,
    extra_files: dict[str, str] | None = None,
    toolchain: dict[str, Path] | None = None,
    binary: Path | None = None,
):
    base_dir.mkdir(parents=True, exist_ok=True)
    seam_bin = harness.seam_af_bin()
    default_bin = binary or harness.default_af_bin()

    home = base_dir / "home"
    home.mkdir(parents=True, exist_ok=True)
    xdg_state = base_dir / "xdg-state"
    xdg_state.mkdir(parents=True, exist_ok=True)
    state_root = xdg_state / "agent-flow"
    repo_dir = base_dir / "repo"

    files = dict(extra_files or {})
    install_args_list: list[str] = ["--ci"]
    tools = dict(toolchain or {})
    if done_capable:
        fixtures = harness.write_fixture_reviewers(base_dir / "fixture-bin", {})
        files.setdefault("gate.py", harness.PASS_GATE_SCRIPT)
        files.setdefault(".agent-flow/profiles/fixture.yaml", harness.FIXTURE_PROFILE_YAML)
        tools.setdefault("python", _fixture_python())
        for name, path in fixtures.items():
            tools.setdefault(name, path)
    for name, path in tools.items():
        install_args_list.extend(["--toolchain", f"{name}={path}"])

    if hook_git_wrapper:
        wrapper = scenario.write_hook_git_wrapper(base_dir / "git-wrapper.sh")
        install_args_list.extend(["--toolchain", f"git={wrapper}"])

    repo = harness.new_repo(
        repo_dir,
        files=files or None,
        binary=default_bin,
        state_root=state_root,
        home=home,
        install_args=tuple(install_args_list),
    )
    spec_file = base_dir / "spec.md"
    spec_file.write_text(harness.DEFAULT_SPEC, encoding="utf-8")

    sc_root = harness.scope_root(binary=default_bin, state_root=state_root, home=home, grade="D")

    cell = GradeDCell(
        root_dir=base_dir,
        repo=repo,
        home=home,
        state_root=state_root,
        scope_root=sc_root,
        spec_file=spec_file,
        seam_bin=seam_bin,
        default_bin=default_bin,
        done_capable=done_capable,
    )
    try:
        yield cell
    finally:
        cell.close()
        harness.cleanup_repo_scopes(repo, binary=default_bin, state_root=state_root, home=home)


def _prepare_work_handoff_d(cell: GradeDCell, run_id: str, ws_path: Path) -> None:
    spec_rel = ".agent-flow/spec.md"
    if (ws_path / spec_rel).is_file():
        harness.run_git(ws_path, "add", "-f", "--", spec_rel)
        harness.run_git(
            ws_path, "-c", "user.name=w", "-c", "user.email=w@e", "commit", "-q", "-m", "spec"
        )
    r1 = cell.run_af(["continue", "--run", run_id], cwd=ws_path)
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
    r2 = cell.run_af(["plan", "submit", str(plan_file), "--run", run_id], cwd=ws_path)
    assert r2.returncode == 0, r2.stdout + r2.stderr

    r3 = cell.run_af(["continue", "--run", run_id], cwd=ws_path)
    assert r3.returncode == 0, r3.stdout + r3.stderr

    flag_file = ws_path / "flag.txt"
    flag_file.write_text("x\n", encoding="utf-8")
    harness.run_git(ws_path, "add", "-f", "--", "flag.txt")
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
        "objective": "k18 work",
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


@contextlib.contextmanager
def _hold_flock_readonly(lock_path: Path):
    fd = os.open(lock_path, os.O_RDONLY)
    child = None
    try:
        child = subprocess.Popen(
            [
                sys.executable,
                "-c",
                "import fcntl, os, sys, time; fd = int(sys.argv[1]); fcntl.flock(fd, fcntl.LOCK_EX); os.write(1, b'LOCKED\\n'); time.sleep(60)",
                str(fd),
            ],
            stdin=subprocess.DEVNULL,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            pass_fds=(fd,),
        )
    finally:
        os.close(fd)
    try:
        assert child.stdout is not None
        ready = child.stdout.readline()
        assert ready == b"LOCKED\n", (ready, child.stderr.read() if child.stderr else b"")
        yield child
    finally:
        _cleanup_proc(child)


def _start_worker_and_wait(
    cell: GradeDCell,
    run_id: str,
    worker_args: list[str],
    *,
    tag: str,
    env: dict[str, str] | None = None,
    cwd: Path | None = None,
    binary: Path | None = None,
) -> tuple[subprocess.Popen[str], dict]:
    rep_path = cell.root_dir / f"{tag}-report.json"
    st_file = cell.root_dir / f"{tag}.status"
    proc = cell.spawn_worker(
        run_id,
        worker_args,
        report_path=rep_path,
        status_file=st_file,
        env=env,
        cwd=cwd,
        binary=binary,
    )
    rep = _wait_report(rep_path)
    cell.record_worker_group(run_id, rep["pid"])
    return proc, rep


def _assert_p1_to_p3(
    cell: GradeDCell,
    run_id: str,
    pids: list[int],
    ws_path: Path | None,
    *,
    index_lock_path: Path | None = None,
    deadline: float | None = None,
) -> None:
    if deadline is None:
        deadline = time.monotonic() + 30.0

    def remaining() -> float:
        return max(0.0, deadline - time.monotonic())

    harness.wait_until(
        lambda: harness.p1a_members_dead(pids, worker_pgids=tuple(cell.worker_pgids.get(run_id, ()))),
        timeout_s=remaining(),
    )
    run_dir = cell.repo.common / "agent-flow" / "runs" / run_id
    harness.wait_until(
        lambda: harness.p1b_scope_and_cwd_clear(cell.scope_root, run_id, ws_path, run_dir=run_dir),
        timeout_s=remaining(),
    )
    harness.wait_until(
        lambda: harness.p2_no_residue(
            cell.repo.common,
            cell.state_root,
            run_id,
            leader=cell.repo.path,
            index_lock=index_lock_path,
            index_lock_existed=index_lock_path is not None,
        ),
        timeout_s=remaining(),
        interval_s=0.05,
    )
    ok, why = harness.p3_ledger_aborted(
        cell.default_bin,
        cell.repo.path,
        cell.repo.common,
        run_id,
        state_root=cell.state_root,
        home=cell.home,
    )
    assert ok, f"P3 failed: {why}"
    assert time.monotonic() <= deadline, "P1–P3 exceeded the cell deadline"


def test_group_kill_ends_known_processes(tmp_path: Path) -> None:
    with open_grade_d_cell(tmp_path) as cell:
        run = cell.start_run(origin="card:group-kill")
        assert run.run_id is not None and run.ws_path is not None
        proc, rep = _start_worker_and_wait(
            cell,
            run.run_id,
            ["--ignore-term", "--nohup-child"],
            tag="gk",
        )
        all_pids = [rep["pid"], *rep["child_pids"]]
        cell.track_fixture_pids(*all_pids)
        b = _board(cell, run.run_id)
        assert b["scope"]["grade"] == "D"
        assert b["scope"]["guarantee"] == "best_effort"
        assert b["runs"][0]["scope"]["guarantee"] == "best_effort"
        assert b["runs"][0]["card_state"] == "WORKING"

        started = time.monotonic()
        ab = cell.run_af(["abort", "--run", run.run_id])
        assert ab.returncode == 0, ab.stdout + ab.stderr
        assert time.monotonic() - started >= 2
        ab_rep = harness.parse_report(ab)
        assert ab_rep.get("guarantee") == "best_effort"
        _cleanup_proc(proc)
        _assert_p1_to_p3(cell, run.run_id, all_pids, run.ws_path)


def test_setsid_child_with_cwd_in_worktree_is_found(tmp_path: Path) -> None:
    with open_grade_d_cell(tmp_path) as cell:
        run = cell.start_run(origin="card:setsid-wt")
        assert run.run_id is not None and run.ws_path is not None
        proc, rep = _start_worker_and_wait(
            cell,
            run.run_id,
            ["--ignore-term", "--setsid-children", "2"],
            tag="sw",
        )
        assert len(rep["child_pids"]) == 2
        all_pids = [rep["pid"], *rep["child_pids"]]
        cell.track_fixture_pids(*all_pids)

        ab = cell.run_af(["abort", "--run", run.run_id])
        assert ab.returncode == 0, ab.stdout + ab.stderr
        assert harness.parse_report(ab).get("guarantee") == "best_effort"
        _cleanup_proc(proc)
        _assert_p1_to_p3(cell, run.run_id, all_pids, run.ws_path)


def test_setsid_child_moved_out_is_limit(tmp_path: Path) -> None:
    escaped_pids: list[int] = []
    try:
        with open_grade_d_cell(tmp_path) as cell:
            run = cell.start_run(origin="card:setsid-out")
            assert run.run_id is not None and run.ws_path is not None
            proc, rep = _start_worker_and_wait(
                cell,
                run.run_id,
                ["--ignore-term", "--chdir-child", "/tmp"],
                tag="limit",
            )
            escaped_pids = list(rep["child_pids"])
            assert len(escaped_pids) == 1
            escaped = escaped_pids[0]

            ab = cell.run_af(["abort", "--run", run.run_id])
            assert ab.returncode == 0, ab.stdout + ab.stderr
            ab_rep = harness.parse_report(ab)
            assert ab_rep.get("guarantee") == "best_effort"

            _cleanup_proc(proc)
            _wait_dead([rep["pid"]], timeout_s=10.0)
            assert harness._proc_state(escaped) not in (None, "Z"), (
                f"expected escaped setsid+chdir child {escaped} to survive on Grade D"
            )

            board = _board(cell, run.run_id)
            assert board["scope"]["grade"] == "D"
            assert board["scope"]["guarantee"] == "best_effort"
            assert board["runs"][0]["scope"]["guarantee"] == "best_effort"

            _assert_p1_to_p3(cell, run.run_id, [rep["pid"]], run.ws_path)
    finally:
        for pid in escaped_pids:
            _kill_pid_best_effort(pid)


def test_human_shell_survives(tmp_path: Path) -> None:
    human_shell = None
    try:
        with open_grade_d_cell(tmp_path) as cell:
            run = cell.start_run(origin="card:human-shell")
            assert run.run_id is not None and run.ws_path is not None

            human_shell = subprocess.Popen(
                ["/bin/sh"],
                cwd=str(run.ws_path),
                start_new_session=True,
                stdin=subprocess.PIPE,
                stdout=subprocess.DEVNULL,
                stderr=subprocess.DEVNULL,
            )

            proc, rep = _start_worker_and_wait(
                cell,
                run.run_id,
                ["--ignore-term", "--setsid-children", "1"],
                tag="hs",
            )
            worker_pids = [rep["pid"], *rep["child_pids"]]
            cell.track_fixture_pids(*worker_pids)

            ab = cell.run_af(["abort", "--run", run.run_id])
            assert ab.returncode == 0, ab.stdout + ab.stderr
            assert harness.parse_report(ab).get("guarantee") == "best_effort"

            _cleanup_proc(proc)
            _wait_dead(worker_pids, timeout_s=10.0)
            assert human_shell.poll() is None
            assert harness._proc_state(human_shell.pid) not in (None, "Z")

            ok, why = harness.p1b_scope_and_cwd_clear(
                cell.scope_root,
                run.run_id,
                run.ws_path,
                ignore_pids={human_shell.pid},
            )
            assert ok, why
            ok, why = harness.p3_ledger_aborted(
                cell.default_bin,
                cell.repo.path,
                cell.repo.common,
                run.run_id,
                state_root=cell.state_root,
                home=cell.home,
            )
            assert ok, why
    finally:
        if human_shell is not None and human_shell.stdin is not None:
            try:
                human_shell.stdin.close()
            except OSError:
                pass
        _cleanup_proc(human_shell)


def test_gate_and_intent_work_without_cgroup(tmp_path: Path) -> None:
    with open_grade_d_cell(tmp_path) as cell:
        run = cell.start_run(origin="card:gate-intent")
        assert run.run_id is not None and run.ws_path is not None
        flog = tmp_path / "gate-intent.log"
        ab_mid = cell.run_af(
            ["abort", "--run", run.run_id],
            binary=cell.seam_bin,
            env={
                "AF_TEST_FAULT": "abort.intent_written:kill",
                "AF_TEST_FAULT_LOG": str(flog),
            },
        )
        assert ab_mid.returncode != 0
        run_dir = cell.repo.common / "agent-flow" / "runs" / run.run_id
        assert (run_dir / "abort.intent").is_file()

        st_file = tmp_path / "gate-refuse.status"
        before_len = len(harness.ledger_records(cell.repo.common, run.run_id))
        ref = cell.run_af(
            [
                "scope",
                "exec",
                "--run",
                run.run_id,
                "--role",
                "worker",
                "--attempt",
                "1",
                "--status-file",
                str(st_file),
                "--",
                sys.executable,
                str(FAKE_WORKER),
                "--exit-after",
                "1",
            ]
        )
        ok, why = harness.p5_no_failure_record_on_refusal(
            ref.returncode,
            ref.stdout,
            ref.stderr,
            cell.repo.common,
            run.run_id,
            verb="exec",
            expected_ledger_len=before_len,
            expected_codes=("run_not_live",),
            status_file=st_file,
            allow_promotion=True,
        )
        assert ok, why

        ab_fin = cell.run_af(["abort", "--run", run.run_id])
        assert ab_fin.returncode == 0, ab_fin.stdout + ab_fin.stderr
        assert harness.parse_report(ab_fin).get("guarantee") == "best_effort"
        _assert_p1_to_p3(cell, run.run_id, [], run.ws_path)


@pytest.mark.parametrize("selector", ["--run", "--origin"], ids=["run", "origin"])
@pytest.mark.parametrize("point", [
    "abort.start", "abort.guard", "abort.intent_written",
    "abort.frozen", "abort.killed", "abort.locked", "abort.recorded",
])
def test_grade_d_abort_crash(tmp_path: Path, selector: str, point: str) -> None:
    with open_grade_d_cell(tmp_path / "cell", binary=harness.seam_af_bin()) as cell:
        run = cell.start_run(origin="card:abort-crash")
        assert run.run_id is not None and run.ws_path is not None
        before_intent = point in ("abort.start", "abort.guard")
        worker_args = ["--ignore-term", "--setsid-children", "2"]
        fork_log = tmp_path / "fork.log"
        if before_intent or point == "abort.recorded":
            worker_args += ["--fork-loop", "--fork-log", str(fork_log)]
        if point == "abort.recorded":
            # D's P7 covers the known worker group. The fork loop stays in it.
            worker_args = ["--ignore-term", "--fork-loop", "--fork-log", str(fork_log)]
        _, rep = _start_worker_and_wait(
            cell, run.run_id, worker_args, tag="worker",
            env={"AF_TEST_DISABLE": "sup_watch"} if point == "abort.recorded" else None,
        )
        pids = [rep["pid"], *rep["child_pids"]]
        cell.track_fixture_pids(*pids)
        if before_intent or point == "abort.recorded":
            harness.wait_until(
                lambda: (fork_log.is_file() and fork_log.stat().st_size > 0, "waiting for fork"),
                timeout_s=10,
            )

        fault_log = tmp_path / "abort.log"
        env = {"AF_TEST_FAULT": f"{point}:kill", "AF_TEST_FAULT_LOG": str(fault_log)}
        if point == "abort.recorded":
            env["AF_TEST_DISABLE"] = "pre_record_kill"
            env["AF_TEST_FAULT"] += ",freeze.confirmed:hang"
        before = harness.ledger_records(cell.repo.common, run.run_id)
        abort = cell.popen_af(cell.abort_args(run.run_id, selector), env=env)
        if point == "abort.recorded":
            frozen = harness.wait_fault(fault_log, "freeze.confirmed", timeout=15)
            assert frozen.pid == abort.pid
            _wait_proc_state(abort.pid, ("T", "t"))
            assert harness._proc_state(rep["pid"]) == "T", "known fork-loop worker must still be stopped"
            os.kill(abort.pid, signal.SIGCONT)
        hit = harness.wait_fault(fault_log, point, timeout=25.0)
        assert hit.pid == abort.pid
        assert abort.wait(timeout=5) == -signal.SIGKILL
        deadline = time.monotonic() + 30.0 - (
            time.clock_gettime_ns(time.CLOCK_MONOTONIC) - hit.monotonic_ns
        ) / 1_000_000_000

        if before_intent:
            size_after_crash = fork_log.stat().st_size
            harness.wait_until(
                lambda: (fork_log.stat().st_size > size_after_crash, "worker stopped forking after X1"),
                timeout_s=max(0.0, deadline - time.monotonic()),
            )
            row = _board(cell, run.run_id)["runs"][0]
            assert row["desired"] == "live" and row["intent_pending"] is False, row
            assert row["card_state"] == "WORKING", row
            assert any(leaf["leaf"].startswith("worker-") and leaf["members"] > 0
                       for leaf in row["scope"]["leaves"]), row
            assert "rmdir" not in row["cleanup"]["pending"], row
            assert not (cell.repo.common / "agent-flow" / "runs" / run.run_id / "abort.intent").exists()
            assert harness.ledger_records(cell.repo.common, run.run_id) == before
            assert all(harness._proc_state(pid) not in (None, "Z", "T", "t") for pid in pids)
            retry_started = time.monotonic()
            retry = cell.run_af(cell.abort_args(run.run_id, selector), timeout=30)
            assert retry.returncode == 0, retry.stdout + retry.stderr
            assert harness.parse_report(retry)["guarantee"] == "best_effort"
            deadline = retry_started + 30.0

        _assert_p1_to_p3(cell, run.run_id, pids, run.ws_path, deadline=deadline)
        if point == "abort.recorded":
            points = [line.split()[0] for line in fault_log.read_text().splitlines()]
            assert points.index("freeze.confirmed") < points.index("abort.recorded"), points
            ok, why = harness.p7_no_fork_after_recorded(fork_log, fault_log, ("abort.recorded",))
            assert ok, why


@pytest.mark.parametrize("selector", ["--run", "--origin"], ids=["run", "origin"])
@pytest.mark.parametrize("case", ["x16a", "x16b", "x17"])
def test_grade_d_abort_ledger_fault(tmp_path: Path, selector: str, case: str) -> None:
    with open_grade_d_cell(tmp_path) as cell:
        run = cell.start_run(origin="card:abort-ledger-fault")
        assert run.run_id is not None and run.ws_path is not None
        _, rep = _start_worker_and_wait(
            cell, run.run_id, ["--ignore-term", "--setsid-children", "2"],
            tag="worker", env={"AF_TEST_DISABLE": "sup_watch,timer"}, binary=cell.seam_bin,
        )
        pids = [rep["pid"], *rep["child_pids"]]
        cell.track_fixture_pids(*pids)
        run_dir = cell.repo.common / "agent-flow" / "runs" / run.run_id
        ledger = run_dir / "ledger.jsonl"
        before = ledger.read_bytes()
        args = cell.abort_args(run.run_id, selector)
        env = {"AF_TEST_DISABLE": "guard,timer"}
        started = time.monotonic()
        if case == "x16a":
            fault_log = tmp_path / "abort.log"
            point = "ledger.corrupt_on_read"
            fault_env = {**env, "AF_TEST_FAULT": f"{point}:fail", "AF_TEST_FAULT_LOG": str(fault_log)}
            abort = cell.run_af(
                args,
                binary=cell.seam_bin,
                env=fault_env,
                timeout=25,
            )
            assert harness.wait_fault(fault_log, point, timeout=0).point == point
        else:
            operation = "file-read-data" if case == "x16b" else "file-write*"
            profile = f'(version 1) (allow default) (deny {operation} (literal (param "LEDGER")))'
            abort = subprocess.run(
                [
                    "/usr/bin/sandbox-exec", "-D", f"LEDGER={ledger.resolve(strict=True)}",
                    "-p", profile, "--", str(cell.seam_bin), *args,
                ],
                cwd=cell.repo.path,
                env=cell.env(env),
                capture_output=True,
                text=True,
                timeout=25,
                check=False,
            )
        assert abort.returncode == (0 if case == "x16a" else 4), abort.stdout + abort.stderr
        body = harness.parse_report(abort)
        assert body["run"] == run.run_id, body
        assert body["guarantee"] == "best_effort", body
        ok, why = harness.p1a_members_dead(pids, worker_pgids=(rep["pid"],))
        assert ok, why
        if case == "x16a":
            ok, why = harness.p1b_scope_and_cwd_clear(
                cell.scope_root, run.run_id, run.ws_path, run_dir=run_dir,
            )
            assert ok, why
            assert not cell.receipts(run.run_id)
            assert (run_dir / "aborted.json").is_file()
            status = cell.run_af(["status", "--run", run.run_id])
            assert status.returncode == 0, status.stdout + status.stderr
            assert any(row["run"] == run.run_id and row["abort_marker"]
                       for row in harness.parse_report(status)["runs"])
            assert time.monotonic() <= started + 30
        else:
            assert body["accepted"] is True, body
            if case == "x16b":
                assert "ledger_unreadable" in body["pending"], body
            else:
                append_errors = {
                    f"cannot append promoted run.aborted: {os.strerror(error)} (os error {error})"
                    for error in (errno.EPERM, errno.EACCES)
                }
                assert any(
                    isinstance(item, dict) and item.get("what") == "promote"
                    and item.get("why") in append_errors
                    for item in body["pending"]
                ), body
            assert (run_dir / "abort.intent").is_file()
            assert ledger.read_bytes() == before
            assert _board(cell, run.run_id)["runs"][0]["intent_pending"] is True
            rec = cell.run_af(["reconcile", "--run", run.run_id], timeout=25)
            assert rec.returncode == 0, rec.stdout + rec.stderr
            _assert_p1_to_p3(cell, run.run_id, pids, run.ws_path, deadline=started + 30)


@pytest.mark.parametrize("selector", ["--run", "--origin"], ids=["run", "origin"])
def test_x19_grade_d_retries(tmp_path: Path, selector: str) -> None:
    with open_grade_d_cell(tmp_path) as cell:
        run = cell.start_run(origin="card:x19")
        assert run.run_id is not None and run.ws_path is not None
        _, rep = _start_worker_and_wait(cell, run.run_id, ["--setsid-children", "1"], tag="x19")
        pids = [rep["pid"], *rep["child_pids"]]
        cell.track_fixture_pids(*pids)
        run_dir = cell.repo.common / "agent-flow" / "runs" / run.run_id

        def leaves() -> list[dict]:
            return _board(cell, run.run_id)["runs"][0]["scope"]["leaves"]

        before = leaves()
        workers = [leaf for leaf in before if leaf["leaf"].startswith("worker-")]
        assert len(workers) == 1 and workers[0]["members"] == len(pids), before

        def request(attempt: int, status_file: Path) -> list[str]:
            return ["scope", "exec", "--run", run.run_id, "--role", "worker",
                    "--attempt", str(attempt), "--status-file", str(status_file),
                    "--", "/bin/true"]

        def refused(rc: int, status_file: Path, code: str) -> None:
            assert rc == 2
            status = json.loads(status_file.read_text().splitlines()[-1])
            assert status["scope"] == "refused" and status["code"] == code, status

        for attempt, code in [(1, "already_running"), (2, "stale_attempt"), (0, "stale_attempt")]:
            status = tmp_path / f"live-{attempt}.status"
            result = cell.run_af(request(attempt, status))
            refused(result.returncode, status, code)
        status_files = [tmp_path / f"live-concurrent-{n}.status" for n in range(4)]
        for proc, status in zip([cell.popen_af(request(1, path)) for path in status_files], status_files):
            proc.communicate(timeout=20)
            refused(proc.returncode, status, "already_running")
        work = cell.run_af(["work", "--run", run.run_id, "--", "/bin/true"], cwd=run.ws_path)
        assert work.returncode == 2 and "af: already_running" in work.stderr, work
        cont = cell.run_af(["continue", "--run", run.run_id], cwd=run.ws_path)
        assert cont.returncode == 0, cont.stdout + cont.stderr
        assert [leaf for leaf in leaves() if leaf["leaf"].startswith("worker-")] == workers
        assert all(harness._proc_state(pid) not in (None, "Z") for pid in pids)

        started = time.monotonic()
        abort = cell.run_af(cell.abort_args(run.run_id, selector), timeout=25)
        assert abort.returncode == 0, abort.stdout + abort.stderr
        assert harness.parse_report(abort)["guarantee"] == "best_effort"
        _assert_p1_to_p3(cell, run.run_id, pids, run.ws_path, deadline=started + 30)
        scenario.assert_p4_x19_post_abort(cell, run.run_id, run_dir=run_dir)
        assert not leaves()


@pytest.mark.parametrize("selector", ["--run", "--origin"], ids=["run", "origin"])
@pytest.mark.parametrize(
    "actor", ["guard", "supervisor", "sweep", "handover", "explicit"],
    ids=["x28a-guard", "x28a-supervisor", "x28b", "x28b-prime", "x28c"],
)
def test_x28_grade_d_recovery_actor(tmp_path: Path, selector: str, actor: str) -> None:
    with open_grade_d_cell(tmp_path, binary=harness.seam_af_bin()) as cell:
        run = cell.start_run(origin="card:x28")
        assert run.run_id is not None and run.ws_path is not None
        sibling = cell.start_run(origin="card:x28-sibling") if actor in ("sweep", "handover") else None
        worker_env = {} if actor == "supervisor" else {"AF_TEST_DISABLE": "sup_watch,timer"}
        supervisor, rep = _start_worker_and_wait(
            cell, run.run_id, ["--setsid-children", "2"], tag="x28", env=worker_env,
        )
        pids = [rep["pid"], *rep["child_pids"]]
        cell.track_fixture_pids(*pids)
        holder = None
        if actor == "handover":
            lock_log = tmp_path / "lock.log"
            holder = cell.popen_af(
                ["continue", "--run", run.run_id], cwd=run.ws_path,
                env={
                    "AF_TEST_FAULT": "continue.locked:hang",
                    "AF_TEST_FAULT_LOG": str(lock_log),
                },
            )
            assert harness.wait_fault(lock_log, "continue.locked", timeout=15).pid == holder.pid
            _wait_proc_state(holder.pid, ("T", "t"))
            pids.append(holder.pid)

        fault_log = tmp_path / "intent.log"
        fault = "abort.intent_written:kill"
        if actor != "guard":
            fault += ",guard.started:hang"
        abort = cell.popen_af(
            cell.abort_args(run.run_id, selector),
            env={
                "AF_TEST_DISABLE": "timer,sweep",
                "AF_TEST_FAULT": fault,
                "AF_TEST_FAULT_LOG": str(fault_log),
            },
        )
        old_guard = None
        if actor != "guard":
            old_guard = harness.wait_fault(fault_log, "guard.started", timeout=15).pid
            _wait_proc_state(old_guard, ("T", "t"))
            cell.track_fixture_pids(old_guard)
        intent = harness.wait_fault(fault_log, "abort.intent_written", timeout=25)
        assert intent.pid == abort.pid
        assert abort.wait(timeout=5) == -signal.SIGKILL
        deadline = time.monotonic() + 30.0 - (
            time.clock_gettime_ns(time.CLOCK_MONOTONIC) - intent.monotonic_ns
        ) / 1_000_000_000
        if old_guard is not None:
            cell.kill_fixture_pid(old_guard)
            _wait_dead([old_guard], timeout_s=5)
            pids.append(old_guard)
        if sibling is not None:
            follow_log = tmp_path / "follow.log"
            deadline = time.monotonic() + 30
            cont = cell.run_af(
                ["continue", "--run", sibling.run_id],
                env={"AF_TEST_DISABLE": "sup_watch,timer", "AF_TEST_FAULT_LOG": str(follow_log)},
                timeout=25,
            )
            assert cont.returncode in (0, 2), cont.stdout + cont.stderr
            if holder is not None:
                replacement = harness.wait_fault(follow_log, "guard.started", timeout=5)
                assert replacement.pid != old_guard
                cell.track_fixture_pids(replacement.pid)
                pids.append(replacement.pid)
        if actor == "explicit":
            supervisor.kill()
            assert supervisor.wait(timeout=5) == -signal.SIGKILL
            time.sleep(30.0)
            row = _board(cell, run.run_id)["runs"][0]
            assert row["card_state"] == "ABORTING", row
            assert row["cleanup"]["pending"] and not row["cleanup"]["recovery"], row
            doctor = cell.run_af(["doctor"])
            assert doctor.returncode in (0, 1, 2), doctor.stdout + doctor.stderr
            diagnosis = harness.parse_report(doctor)["doctor"]
            assert diagnosis["recovery"]["timer"] is False
            assert any(item["run"] == run.run_id for item in diagnosis["pending_cleanup"])
            deadline = time.monotonic() + 30
            rec = cell.run_af(["reconcile", "--all"], timeout=25)
            assert rec.returncode == 0, rec.stdout + rec.stderr
        _assert_p1_to_p3(cell, run.run_id, pids, run.ws_path, deadline=deadline)


@pytest.mark.parametrize("selector", ["--run", "--origin"], ids=["run", "origin"])
def test_x28d_grade_d_replaces_stopped_guard(tmp_path: Path, selector: str) -> None:
    with open_grade_d_cell(tmp_path, binary=harness.seam_af_bin()) as cell:
        run = cell.start_run(origin="card:x28d")
        sibling = cell.start_run(origin="card:x28d-followup")
        assert run.run_id is not None and run.ws_path is not None and sibling.run_id is not None
        disabled = "sup_watch,timer"
        _, rep = _start_worker_and_wait(
            cell, run.run_id, ["--setsid-children", "2"], tag="x28d",
            env={"AF_TEST_DISABLE": disabled}, binary=cell.seam_bin,
        )
        pids = [rep["pid"], *rep["child_pids"]]
        cell.track_fixture_pids(*pids)
        fault_log = tmp_path / "guard.log"
        abort = cell.popen_af(
            cell.abort_args(run.run_id, selector),
            env={
                "AF_TEST_FAULT": "abort.intent_written:kill,guard.promoting:hang",
                "AF_TEST_DISABLE": disabled,
                "AF_TEST_FAULT_LOG": str(fault_log),
            },
        )
        intent = harness.wait_fault(fault_log, "abort.intent_written", timeout=20)
        assert abort.wait(timeout=5) == -signal.SIGKILL
        hit = harness.wait_fault(fault_log, "guard.promoting", timeout=10)
        _wait_proc_state(hit.pid, ("T", "t"))
        cell.track_fixture_pids(hit.pid)
        run_dir = cell.repo.common / "agent-flow" / "runs" / run.run_id
        holder = json.loads((run_dir / "guard.pid").read_text())
        assert holder["pid"] == hit.pid and holder["start_time"] > 0
        guard_expires = (holder["since_boottime_ns"] / 1_000_000_000) + 150.0
        deadline = time.monotonic() + 180.0 - (
            time.clock_gettime_ns(time.CLOCK_MONOTONIC) - intent.monotonic_ns
        ) / 1_000_000_000
        age_wait = max(0.0, guard_expires - time.clock_gettime(time.CLOCK_MONOTONIC))
        assert time.monotonic() + age_wait < deadline
        time.sleep(age_wait)
        assert harness._proc_state(hit.pid) in ("T", "t")
        row = _board(cell, run.run_id)["runs"][0]
        assert row["intent_pending"] is True and "guard" not in row["cleanup"]["recovery"], row

        replacement_log = tmp_path / "replacement.log"
        cont = cell.run_af(
            ["continue", "--run", sibling.run_id], binary=cell.seam_bin,
            env={
                "AF_TEST_DISABLE": disabled,
                "AF_TEST_FAULT": "reconcile.promoted:fail",
                "AF_TEST_FAULT_LOG": str(replacement_log),
            },
            timeout=max(1, deadline - time.monotonic()),
        )
        assert cont.returncode in (0, 2), cont.stdout + cont.stderr
        harness.wait_fault(replacement_log, "reconcile.promoted", timeout=5)
        replacement = harness.wait_fault(replacement_log, "guard.started", timeout=5)
        assert replacement.pid != hit.pid
        _assert_p1_to_p3(
            cell, run.run_id, [*pids, hit.pid, replacement.pid], run.ws_path, deadline=deadline,
        )


@pytest.mark.parametrize("selector", ["--run", "--origin"], ids=["run", "origin"])
def test_x8b_grade_d_supervisor_dies_during_abort(tmp_path: Path, selector: str) -> None:
    with open_grade_d_cell(tmp_path, binary=harness.seam_af_bin()) as cell:
        run = cell.start_run(origin="card:x8b")
        assert run.run_id is not None and run.ws_path is not None
        supervisor, rep = _start_worker_and_wait(
            cell, run.run_id, ["--ignore-term", "--setsid-children", "3"], tag="x8b",
            env={"AF_TEST_DISABLE": "sup_watch"},
        )
        pids = [rep["pid"], *rep["child_pids"]]
        cell.track_fixture_pids(*pids)
        fault_log = tmp_path / "abort.log"
        abort = cell.popen_af(
            cell.abort_args(run.run_id, selector),
            env={
                "AF_TEST_DISABLE": "guard,timer",
                "AF_TEST_FAULT": "abort.frozen:hang",
                "AF_TEST_FAULT_LOG": str(fault_log),
            },
        )
        assert harness.wait_fault(fault_log, "abort.frozen", timeout=15).pid == abort.pid
        _wait_proc_state(abort.pid, ("T", "t"))
        deadline = time.monotonic() + 30
        supervisor.kill()
        assert supervisor.wait(timeout=5) == -signal.SIGKILL
        os.kill(abort.pid, signal.SIGCONT)
        out, err = abort.communicate(timeout=25)
        assert abort.returncode == 0, out + err
        assert json.loads(out.splitlines()[-1])["guarantee"] == "best_effort"
        _assert_p1_to_p3(cell, run.run_id, pids, run.ws_path, deadline=deadline)


@pytest.mark.parametrize("selector", ["--run", "--origin"], ids=["run", "origin"])
def test_x18_grade_d_silent_worker(tmp_path: Path, selector: str) -> None:
    with open_grade_d_cell(tmp_path) as cell:
        run = cell.start_run(origin="card:x18")
        assert run.run_id is not None and run.ws_path is not None
        _, rep = _start_worker_and_wait(cell, run.run_id, ["--silent", "--ignore-term"], tag="x18")
        cell.track_fixture_pids(rep["pid"])
        deadline = time.monotonic() + 30
        abort = cell.run_af(cell.abort_args(run.run_id, selector), timeout=25)
        assert abort.returncode == 0, abort.stdout + abort.stderr
        assert harness.parse_report(abort)["guarantee"] == "best_effort"
        _assert_p1_to_p3(cell, run.run_id, [rep["pid"]], run.ws_path, deadline=deadline)


@pytest.mark.parametrize("selector", ["--run", "--origin"], ids=["run", "origin"])
@pytest.mark.parametrize("round_number", range(1, 11))
def test_x23_grade_d_concurrent_abort(tmp_path: Path, selector: str, round_number: int) -> None:
    with open_grade_d_cell(tmp_path) as cell:
        run = cell.start_run(origin=f"card:x23-{round_number}")
        assert run.run_id is not None and run.ws_path is not None
        _, rep = _start_worker_and_wait(cell, run.run_id, ["--setsid-children", "2"], tag="x23")
        pids = [rep["pid"], *rep["child_pids"]]
        cell.track_fixture_pids(*pids)
        deadline = time.monotonic() + 30
        command = cell.abort_args(run.run_id, selector)
        pair = [cell.popen_af(command, binary=cell.default_bin) for _ in range(2)]
        outcomes = []
        for abort in pair:
            out, err = abort.communicate(timeout=max(1, deadline - time.monotonic()))
            assert abort.returncode in (0, 3, 4), (out, err)
            outcomes.append(abort.returncode)
        assert 0 in outcomes, outcomes
        _assert_p1_to_p3(cell, run.run_id, pids, run.ws_path, deadline=deadline)


def _assert_grade_d_x15(cell: GradeDCell, selector: str, *, lock_evidence: bool) -> None:
    tag = "x15a" if lock_evidence else "x15b"
    disabled = "sweep" if lock_evidence else "sweep,lock_evidence"
    run = cell.start_run(origin=f"card:{tag}")
    assert run.run_id is not None and run.ws_path is not None
    spec_rel = ".agent-flow/spec.md"
    if (run.ws_path / spec_rel).is_file():
        harness.run_git(run.ws_path, "add", "-f", "--", spec_rel)
        harness.run_git(run.ws_path, "-c", "user.name=w", "-c", "user.email=w@e", "commit", "-q", "-m", "spec")
    supervisor, report = _start_worker_and_wait(
        cell, run.run_id, ["--setsid-children", "2"], tag=tag,
        env={"AF_TEST_DISABLE": disabled}, binary=cell.seam_bin,
    )
    pids = report["all_pids"]
    cell.track_fixture_pids(*pids)
    assert len(pids) == 3
    fault_log = cell.root_dir / f"{tag}-fault.log"
    holder = cell.popen_af(
        ["continue", "--run", run.run_id], cwd=run.ws_path,
        env={"AF_TEST_FAULT": "continue.locked:hang", "AF_TEST_FAULT_LOG": str(fault_log)},
    )
    assert harness.wait_fault(fault_log, "continue.locked", timeout=15).pid == holder.pid
    _wait_proc_state(holder.pid, ("T", "t"))
    run_dir = cell.repo.common / "agent-flow" / "runs" / run.run_id
    owner = json.loads((run_dir / "ledger.lock.owner").read_text(encoding="utf-8"))
    assert owner["pid"] == holder.pid and owner["start_time"] > 0, owner
    assert supervisor.poll() is None
    assert all(harness._proc_state(pid) not in (None, "Z") for pid in pids)
    ledger_before = harness.ledger_records(cell.repo.common, run.run_id)
    env = {"AF_TEST_DISABLE": disabled, "AF_TEST_LOCK_DEADLINE_S": "1"}
    abort_args = cell.abort_args(run.run_id, selector)
    expected_codes = ("busy", "run_not_live") if lock_evidence else ("busy",)

    def probe(index: int) -> None:
        status = cell.root_dir / f"{tag}-probe-{index}.status"
        result = cell.run_af(
            ["scope", "exec", "--run", run.run_id, "--role", "worker", "--attempt", "1",
             "--status-file", str(status), "--", "/usr/bin/true"],
            binary=cell.seam_bin, env=env,
        )
        ok, why = harness.p5_no_failure_record_on_refusal(
            result.returncode, result.stdout, result.stderr, cell.repo.common, run.run_id,
            verb="scope exec", expected_ledger_len=len(ledger_before), expected_codes=expected_codes,
            status_file=status, allow_promotion=lock_evidence,
        )
        assert ok, why

    if lock_evidence:
        started = time.monotonic()
        abort = cell.popen_af(abort_args, env=env)
        index = 0
        while abort.poll() is None or index == 0:
            probe(index)
            index += 1
            if abort.poll() is None:
                time.sleep(2)
        out, err = abort.communicate(timeout=25)
        assert abort.returncode == 0, out + err
        result = json.loads(out.splitlines()[-1])
        assert holder.wait(timeout=5) == -signal.SIGKILL
        deadline = started + 30
    else:
        abort = cell.run_af(abort_args, env=env, binary=cell.seam_bin)
        assert abort.returncode == 4, abort.stdout + abort.stderr
        ok, why = harness.p1a_members_dead(pids, worker_pgids=tuple(cell.worker_pgids[run.run_id]))
        assert ok, f"X15b P1a immediately after exit 4: {why}"
        result = harness.parse_report(abort)
        assert "lock_holder" in result["pending"], result
        assert harness._proc_state(holder.pid) in ("T", "t")
        assert cell.receipts(run.run_id), "scope receipts must remain before promotion"
        assert harness.ledger_records(cell.repo.common, run.run_id) == ledger_before
        probe(0)
        assert harness.ledger_records(cell.repo.common, run.run_id) == ledger_before
        deadline = time.monotonic() + 30
        holder.send_signal(signal.SIGCONT)
        out, err = holder.communicate(timeout=15)
        assert holder.returncode == 2 and err.startswith("af: run_not_live:"), out + err
    assert result["guarantee"] == "best_effort", result
    _assert_p1_to_p3(cell, run.run_id, [*pids, holder.pid], run.ws_path, deadline=deadline)


def _assert_grade_d_x24(cell: GradeDCell, selector: str) -> None:
    run = cell.start_run(origin="card:x24")
    assert run.run_id is not None and run.ws_path is not None
    disabled = "guard,timer,sweep"
    out_path = cell.root_dir / "x24-out.txt"
    report_path = cell.root_dir / "x24-report.json"
    started = time.monotonic()
    supervisor = cell.spawn_worker(
        run.run_id,
        ["--setsid-children", "2", "--call",
         f"{shlex.join([str(cell.seam_bin), *cell.abort_args(run.run_id, selector)])} > {shlex.quote(str(out_path))}"],
        report_path=report_path, binary=cell.seam_bin, env={"AF_TEST_DISABLE": disabled},
    )
    report = _wait_report(report_path)
    cell.record_worker_group(run.run_id, report["pid"])
    cell.track_fixture_pids(*report["all_pids"])
    harness.wait_until(
        lambda: (
            json.loads(report_path.read_text(encoding="utf-8")).get("call_exit_code") is not None,
            "waiting for in-scope abort call exit code",
        ),
        timeout_s=max(0, started + 30 - time.monotonic()),
    )
    result = json.loads(report_path.read_text(encoding="utf-8"))
    assert result["call_exit_code"] == 4, result
    reply = json.loads(out_path.read_text(encoding="utf-8").splitlines()[-1])
    assert reply["accepted"] is True and reply["guarantee"] == "best_effort", reply
    assert reply["recovery"] == ["supervisor"], reply
    supervisor.wait(timeout=max(0, started + 30 - time.monotonic()))
    _assert_p1_to_p3(cell, run.run_id, report["all_pids"], run.ws_path, deadline=started + 30)


@pytest.mark.parametrize("selector", ["--run", "--origin"], ids=["run", "origin"])
def test_matrix_grade_d(tmp_path: Path, selector: str) -> None:
    with open_grade_d_cell(tmp_path / "cell", binary=harness.seam_af_bin()) as cell:
        r8a = cell.start_run(origin="card:x08a")
        assert r8a.run_id is not None and r8a.ws_path is not None
        p8a, rep8a = _start_worker_and_wait(cell, r8a.run_id, ["--setsid-children", "1"], tag="x08a")
        all8a = [rep8a["pid"], *rep8a["child_pids"]]
        cell.track_fixture_pids(*all8a)
        _cleanup_proc(p8a)
        ab8a = cell.run_af(cell.abort_args(r8a.run_id, selector))
        assert ab8a.returncode == 0, ab8a.stdout + ab8a.stderr
        _assert_p1_to_p3(cell, r8a.run_id, all8a, r8a.ws_path)

        _assert_grade_d_x15(cell, selector, lock_evidence=True)
        _assert_grade_d_x15(cell, selector, lock_evidence=False)
        _assert_grade_d_x24(cell, selector)

        r26 = cell.start_run(origin="card:x26")
        assert r26.run_id is not None and r26.ws_path is not None
        p26, rep26 = _start_worker_and_wait(cell, r26.run_id, ["--setsid-children", "2"], tag="x26")
        for victim in (rep26["pid"], p26.pid):
            _kill_pid_best_effort(victim)
        p26.wait(timeout=10)
        p26_new, rep26_new = _start_worker_and_wait(cell, r26.run_id, ["--silent", "--exit-after", "60"], tag="x26n")
        _wait_dead(rep26["child_pids"], timeout_s=10.0)
        ab26 = cell.run_af(cell.abort_args(r26.run_id, selector))
        assert ab26.returncode == 0
        _cleanup_proc(p26_new)
        _assert_p1_to_p3(cell, r26.run_id, [rep26_new["pid"], *rep26["child_pids"]], r26.ws_path)

        r42 = cell.start_run(origin="card:x42")
        assert r42.run_id is not None and r42.ws_path is not None
        flog42 = cell.root_dir / "x42-old.log"
        old42 = cell.spawn_worker(
            r42.run_id,
            ["--exit-after", "1"],
            env={"AF_TEST_FAULT": "sup.child_exited:hang", "AF_TEST_FAULT_LOG": str(flog42)},
            binary=cell.seam_bin,
        )
        hit42 = harness.wait_fault(flog42, "sup.child_exited", timeout=15.0)
        _wait_proc_state(hit42.pid, ("T", "t"))
        ref42 = cell.run_af(
            ["scope", "exec", "--run", r42.run_id, "--role", "worker", "--attempt", "1", "--", "true"]
        )
        assert ref42.returncode == 2
        rep42_new_path = cell.root_dir / "x42-new.json"
        new42 = cell.spawn_worker(
            r42.run_id,
            ["--silent", "--exit-after", "15"],
            report_path=rep42_new_path,
            env={"AF_TEST_DISABLE": "gate_live_sup"},
            binary=cell.seam_bin,
        )
        rep42_new = _wait_report(rep42_new_path)
        cell.record_worker_group(r42.run_id, rep42_new["pid"])
        os.kill(hit42.pid, signal.SIGCONT)
        old42.wait(timeout=15)
        assert old42.returncode == 0
        time.sleep(0.4)
        assert harness._proc_state(rep42_new["pid"]) not in (None, "Z")
        ab42 = cell.run_af(cell.abort_args(r42.run_id, selector))
        assert ab42.returncode == 0
        _cleanup_proc(new42)
        _assert_p1_to_p3(cell, r42.run_id, [rep42_new["pid"]], r42.ws_path)

        r_esc = cell.start_run(origin="card:x11-limit")
        assert r_esc.run_id is not None and r_esc.ws_path is not None
        p_esc, rep_esc = _start_worker_and_wait(
            cell,
            r_esc.run_id,
            ["--ignore-term", "--setsid-children", "1", "--chdir-child", "/tmp"],
            tag="x11lim",
        )
        assert len(rep_esc["child_pids"]) == 2
        in_wt_lim = rep_esc["child_pids"][0]
        escaped_lim = rep_esc["child_pids"][1]
        try:
            ab_esc = cell.run_af(cell.abort_args(r_esc.run_id, selector))
            assert ab_esc.returncode == 0
            assert harness.parse_report(ab_esc).get("guarantee") == "best_effort"
            _cleanup_proc(p_esc)
            _wait_dead([rep_esc["pid"], in_wt_lim])
            assert harness._proc_state(escaped_lim) not in (None, "Z")
        finally:
            _kill_pid_best_effort(in_wt_lim)
            _kill_pid_best_effort(escaped_lim)

        r_unrec = cell.start_run(origin="card:x15-limit")
        assert r_unrec.run_id is not None and r_unrec.ws_path is not None
        run_dir_unrec = cell.repo.common / "agent-flow" / "runs" / r_unrec.run_id
        with _hold_flock_readonly(run_dir_unrec / "ledger.lock"):
            ab_unrec = cell.run_af(
                cell.abort_args(r_unrec.run_id, selector),
                binary=cell.seam_bin,
                env={"AF_TEST_LOCK_DEADLINE_S": "1"},
            )
            assert ab_unrec.returncode == 4, ab_unrec.stdout + ab_unrec.stderr
            unrec_rep = harness.parse_report(ab_unrec)
            assert "lock_holder" in unrec_rep.get("pending", [])
            assert unrec_rep.get("guarantee") == "best_effort"
        _assert_p1_to_p3(cell, r_unrec.run_id, [], r_unrec.ws_path)


@pytest.mark.parametrize("selector", ["--run", "--origin"], ids=["run", "origin"])
@pytest.mark.parametrize(
    ("cell_id", "fault"),
    [("x5", "reconcile.killed"), ("x6", "reconcile.claim"), ("x7", "reconcile.residue")],
    ids=["x5", "x6", "x7"],
)
def test_grade_d_reconcile_crash(
    tmp_path: Path, selector: str, cell_id: str, fault: str,
) -> None:
    with open_grade_d_cell(tmp_path, binary=harness.seam_af_bin()) as cell:
        run = cell.start_run(origin=f"card:{cell_id}")
        assert run.run_id is not None and run.ws_path is not None
        worker_args = ["--hold-index-lock"] if cell_id == "x7" else ["--setsid-children", "2"]
        _, report = _start_worker_and_wait(cell, run.run_id, worker_args, tag=cell_id)
        cell.track_fixture_pids(*report["all_pids"])
        index_lock = Path(report["index_lock"]) if cell_id == "x7" else None
        if index_lock is not None:
            assert index_lock.is_file()
            _age_index_lock(cell, run.run_id, index_lock)
        fault_log = tmp_path / "abort.log"
        started = time.monotonic()
        abort = cell.popen_af(
            cell.abort_args(run.run_id, selector),
            env={"AF_TEST_FAULT": f"{fault}:kill", "AF_TEST_FAULT_LOG": str(fault_log)},
        )
        assert abort.wait(timeout=30) == -signal.SIGKILL
        assert harness.wait_fault(fault_log, fault, timeout=5).pid == abort.pid
        _assert_p1_to_p3(
            cell, run.run_id, report["all_pids"], run.ws_path,
            deadline=started + 30.0, index_lock_path=index_lock,
        )


SLOW_LEAF_FIXTURE = """import json, os, pathlib, subprocess, sys, time
if sys.argv[1:] == ["--version"]:
    print("k18-fixture 1.0.0")
    raise SystemExit(0)
child = subprocess.Popen(
    ["/bin/sleep", "120"],
    start_new_session=True,
    stdin=subprocess.DEVNULL,
    stdout=subprocess.DEVNULL,
    stderr=subprocess.DEVNULL,
)
home = pathlib.Path(os.environ["HOME"])
tmp = home / "leaf.tmp"
tmp.write_text(json.dumps({"pid": os.getpid(), "child": child.pid}), encoding="utf-8")
tmp.replace(home / "leaf.json")
time.sleep(120)
"""


def _wait_slow_leaf(
    cell: GradeDCell, run_id: str, role: str, driver: subprocess.Popen,
) -> tuple[int, int, int]:
    data = None

    def ready() -> tuple[bool, str]:
        nonlocal data
        data = scenario.find_verify_json(cell, run_id, "leaf.json")
        if data is None and driver.poll() is not None:
            out, err = driver.communicate()
            raise AssertionError(f"driver exited before {role}: {driver.returncode}: {out}{err}")
        return data is not None, f"waiting for {role} fixture"

    harness.wait_until(ready, timeout_s=45.0)
    assert data is not None
    pid, descendant = data["pid"], data["child"]
    cell.track_fixture_pids(pid, descendant)
    cell.record_worker_group(run_id, pid)
    receipt = next(r for r in cell.receipts(run_id) if (r.get("child") or {}).get("pid") == pid)
    assert receipt["state"] == "admitted" and receipt["role"] == role, receipt
    assert os.getpgid(descendant) == descendant
    return pid, descendant, receipt["supervisor"]["pid"]


@pytest.mark.parametrize("selector", ["--run", "--origin"], ids=["run", "origin"])
@pytest.mark.parametrize("in_worker_leaf", [True, False], ids=["in-worker", "outside"])
def test_x12_grade_d_verify_owner_killed(
    tmp_path: Path, selector: str, in_worker_leaf: bool,
) -> None:
    with open_grade_d_cell(
        tmp_path, done_capable=True, extra_files={"gate.py": SLOW_LEAF_FIXTURE},
    ) as cell:
        run = cell.start_run(origin="card:x12")
        assert run.run_id is not None and run.ws_path is not None
        pids = []
        if in_worker_leaf:
            driver, report = _start_worker_and_wait(
                cell,
                run.run_id,
                ["--drive", "first-continue", "--exit-after", "120", "--af-bin", str(cell.seam_bin)],
                tag="x12",
                cwd=run.ws_path,
            )
            cell.track_fixture_pids(*report["all_pids"])
            pids.extend(report["all_pids"])
        else:
            _prepare_work_handoff_d(cell, run.run_id, run.ws_path)
            driver = cell.popen_af(["continue", "--run", run.run_id], cwd=run.ws_path)

        gate, descendant, owner = _wait_slow_leaf(cell, run.run_id, "verify", driver)
        if in_worker_leaf:
            assert os.getpgid(owner) == report["pid"]
        else:
            assert owner == driver.pid
        started = time.monotonic()
        os.kill(owner, signal.SIGKILL)
        _wait_dead([owner])
        assert harness._proc_state(descendant) not in (None, "Z")
        abort = cell.run_af(cell.abort_args(run.run_id, selector))
        assert abort.returncode == 0, abort.stdout + abort.stderr
        assert harness.parse_report(abort)["guarantee"] == "best_effort"
        _assert_p1_to_p3(cell, run.run_id, [*pids, gate, descendant, owner], run.ws_path)
        assert time.monotonic() - started <= 30.0


@pytest.mark.parametrize("selector", ["--run", "--origin"], ids=["run", "origin"])
@pytest.mark.parametrize("role", ["review", "provision"])
@pytest.mark.parametrize("kill_owner", [False, True], ids=["abort-live", "owner-killed"])
def test_x13_grade_d_auxiliary_leaf(
    tmp_path: Path, selector: str, role: str, kill_owner: bool,
) -> None:
    files = {}
    toolchain = {}
    names = ("claude", "codex") if role == "review" else ("uv",)
    fixture_bin = tmp_path / "fixture-bin"
    fixture_bin.mkdir()
    for name in names:
        exe = fixture_bin / name
        script = SLOW_LEAF_FIXTURE.replace("k18-fixture", f"k18-{name}-fixture")
        exe.write_text(f"#!{_fixture_python()} -I\n{script}", encoding="utf-8")
        exe.chmod(0o755)
        toolchain[name] = exe
    if role == "provision":
        files = {
            "pyproject.toml": '[project]\nname = "k18-provision"\nversion = "0.0.0"\n',
            "uv.lock": "version = 1\n",
        }
    with open_grade_d_cell(
        tmp_path / "cell", done_capable=True, extra_files=files, toolchain=toolchain,
    ) as cell:
        run = cell.start_run(origin=f"card:x13-{role}")
        assert run.run_id is not None and run.ws_path is not None
        _prepare_work_handoff_d(cell, run.run_id, run.ws_path)
        driver = cell.popen_af(["continue", "--run", run.run_id], cwd=run.ws_path)
        pid, descendant, owner = _wait_slow_leaf(cell, run.run_id, role, driver)
        assert owner == driver.pid
        started = time.monotonic()
        if kill_owner:
            driver.kill()
            assert driver.wait(timeout=10) == -signal.SIGKILL
            assert harness._proc_state(descendant) not in (None, "Z")
        abort = cell.run_af(cell.abort_args(run.run_id, selector))
        assert abort.returncode == 0, abort.stdout + abort.stderr
        assert harness.parse_report(abort)["guarantee"] == "best_effort"
        _assert_p1_to_p3(cell, run.run_id, [pid, descendant, owner], run.ws_path)
        assert time.monotonic() - started <= 30.0


@pytest.mark.parametrize("selector", ["--run", "--origin"], ids=["run", "origin"])
@pytest.mark.parametrize(
    "fault", ["verify.provisioned", "verify.unlocked", "control.checked"],
    ids=["x27-provision", "x27-residue", "x27b-before-join"],
)
def test_grade_d_cancel_stopped_continue(tmp_path: Path, selector: str, fault: str) -> None:
    with open_grade_d_cell(tmp_path, done_capable=True, binary=harness.seam_af_bin()) as cell:
        run = cell.start_run(origin="card:x27")
        assert run.run_id is not None and run.ws_path is not None
        _prepare_work_handoff_d(cell, run.run_id, run.ws_path)
        fault_log = tmp_path / "continue.log"
        driver = cell.popen_af(
            ["continue", "--run", run.run_id],
            cwd=run.ws_path,
            env={"AF_TEST_FAULT": f"{fault}:hang", "AF_TEST_FAULT_LOG": str(fault_log)},
        )
        assert harness.wait_fault(fault_log, fault, timeout=30).pid == driver.pid
        _wait_proc_state(driver.pid, ("T",))
        control = f"control-{driver.pid}"
        assert (any(r["leaf"] == control for r in cell.receipts(run.run_id))) == (
            fault != "control.checked"
        )
        verify_root = cell.state_root / "verify"
        cache = cell.repo.common / "agent-flow" / "cache" / run.run_id
        if fault == "verify.unlocked":
            assert not list(verify_root.glob(f"*/{run.run_id}/*"))
            assert not cache.exists()

        started = time.monotonic()
        abort = cell.run_af(
            cell.abort_args(run.run_id, selector),
            binary=cell.seam_bin,
            env={"AF_TEST_LOCK_DEADLINE_S": "1"},
        )
        assert abort.returncode == 0, abort.stdout + abort.stderr
        assert harness.parse_report(abort)["guarantee"] == "best_effort"
        assert driver.wait(timeout=10) == -signal.SIGKILL
        _assert_p1_to_p3(cell, run.run_id, [driver.pid], run.ws_path)
        assert time.monotonic() - started <= 30.0

        if fault == "verify.unlocked":
            deadline = time.monotonic() + 60.0
            while time.monotonic() < deadline:
                assert not list(verify_root.glob(f"*/{run.run_id}"))
                assert not cache.exists()
                assert not cell.receipts(run.run_id)
                time.sleep(0.5)


def test_grade_d_joined_continue_does_not_promote_abort(tmp_path: Path) -> None:
    profile = harness.FIXTURE_PROFILE_YAML.split("gates:", 1)[0] + "gates: []\n"
    with open_grade_d_cell(
        tmp_path,
        done_capable=True,
        binary=harness.seam_af_bin(),
        extra_files={".agent-flow/profiles/fixture.yaml": profile},
    ) as cell:
        run = cell.start_run(origin="card:joined-abort")
        assert run.run_id is not None and run.ws_path is not None
        _prepare_work_handoff_d(cell, run.run_id, run.ws_path)
        run_dir = cell.repo.common / "agent-flow" / "runs" / run.run_id
        driver_log = tmp_path / "continue.log"
        no_takeover = "guard,timer,sup_watch"
        driver = cell.popen_af(
            ["continue", "--run", run.run_id],
            cwd=run.ws_path,
            env={
                "AF_TEST_FAULT": "verify.provisioned:hang",
                "AF_TEST_FAULT_LOG": str(driver_log),
                "AF_TEST_DISABLE": no_takeover,
            },
        )
        assert harness.wait_fault(driver_log, "verify.provisioned", timeout=30).pid == driver.pid
        _wait_proc_state(driver.pid, ("T",))
        receipt = next(r for r in cell.receipts(run.run_id) if r["leaf"] == f"control-{driver.pid}")
        assert receipt["run"] == run.run_id and receipt["role"] == "control"
        assert receipt["child"] == receipt["supervisor"] and receipt["child"]["pid"] == driver.pid
        before = (run_dir / "ledger.jsonl").read_bytes()

        abort_log = tmp_path / "abort.log"
        abort = cell.popen_af(
            cell.abort_args(run.run_id, "--run"),
            env={
                "AF_TEST_FAULT": "abort.intent_written:hang",
                "AF_TEST_FAULT_LOG": str(abort_log),
                "AF_TEST_DISABLE": no_takeover,
            },
        )
        assert harness.wait_fault(abort_log, "abort.intent_written", timeout=15).pid == abort.pid
        _wait_proc_state(abort.pid, ("T",))
        intent = (run_dir / "abort.intent").read_bytes()
        assert json.loads(intent)["pid"] == abort.pid
        os.kill(driver.pid, signal.SIGCONT)
        out, err = driver.communicate(timeout=15)
        assert driver.returncode == 2 and "run_not_live" in err, (out, err)
        assert (run_dir / "abort.intent").read_bytes() == intent
        assert (run_dir / "ledger.jsonl").read_bytes() == before
        assert not (run_dir / "aborted.json").exists()

        os.kill(abort.pid, signal.SIGCONT)
        out, err = abort.communicate(timeout=20)
        assert abort.returncode == 0, (out, err)
        _assert_p1_to_p3(cell, run.run_id, [driver.pid], run.ws_path)


@pytest.mark.parametrize("desired", ["aborted", "done"])
def test_grade_d_index_lock_respects_minimum_age(tmp_path: Path, desired: str) -> None:
    with open_grade_d_cell(
        tmp_path, done_capable=desired == "done", binary=harness.seam_af_bin(),
    ) as cell:
        run = cell.start_run(origin="card:lock-age")
        assert run.run_id is not None and run.ws_path is not None
        if desired == "done":
            _prepare_work_handoff_d(cell, run.run_id, run.ws_path)
            done = cell.run_af(["continue", "--run", run.run_id], cwd=run.ws_path)
            assert done.returncode == 0, done.stdout + done.stderr
            assert harness.ledger_records(cell.repo.common, run.run_id)[-1]["type"] == "run.done"

        location = harness.run_git(run.ws_path, "rev-parse", "--absolute-git-dir")
        assert location.returncode == 0, location.stderr
        index_lock = Path(location.stdout.strip()) / "index.lock"
        index_lock.write_text("grade D index lock", encoding="utf-8")

        reconcile = ["reconcile", "--run", run.run_id]
        if desired == "done":
            first = cell.run_af([*reconcile, "--end-workers"])
            assert any(
                item["what"] == "index_lock" and item["why"] == "lock_too_young_unscoped"
                for item in harness.parse_report(first)["pending"]
            ), first.stdout
        else:
            first = cell.run_af(
                [*cell.abort_args(run.run_id, "--run"), "--budget", "7"],
                env={"AF_TEST_DISABLE": "guard,timer"},
            )
            assert any("index_lock" in str(item) for item in harness.parse_report(first)["pending"])
        assert first.returncode == 4, first.stdout + first.stderr
        assert index_lock.read_text(encoding="utf-8") == "grade D index lock"

        _age_index_lock(cell, run.run_id, index_lock)
        later = cell.run_af(reconcile)
        assert later.returncode == 0, later.stdout + later.stderr
        assert not index_lock.exists()


@pytest.mark.parametrize("selector", ["--run", "--origin"], ids=["run", "origin"])
def test_grade_d_keeps_index_lock_while_outside_git_references_it(tmp_path: Path, selector: str) -> None:
    with open_grade_d_cell(tmp_path) as cell:
        run = cell.start_run(origin="card:outside-git")
        assert run.run_id is not None and run.ws_path is not None
        _, rep = _start_worker_and_wait(
            cell, run.run_id, ["--hold-index-lock"], tag="index-lock",
            env={"AF_TEST_DISABLE": "sup_watch,timer"}, binary=cell.seam_bin,
        )
        pids = [rep["pid"], *rep["child_pids"]]
        cell.track_fixture_pids(*pids)
        index_lock = Path(rep["index_lock"])
        _age_index_lock(cell, run.run_id, index_lock)
        outside_git = {"what": "index_lock", "why": "git_running_outside_scope"}
        unreadable_git = {"what": "index_lock", "why": "proc_git_args_env_unreadable"}
        with subprocess.Popen(
            ["git", "cat-file", "--batch-check"], cwd=tmp_path,
            env=cell.env({"GIT_DIR": str(index_lock.parent)}),
            stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
        ) as git:
            try:
                assert git.stdin is not None and git.stdout is not None
                git.stdin.write(b"HEAD\n")
                git.stdin.flush()
                head = git.stdout.readline()
                assert b" commit " in head, head
                abort = cell.run_af(
                    cell.abort_args(run.run_id, selector), binary=cell.seam_bin,
                    env={"AF_TEST_DISABLE": "guard,timer"},
                )
                assert abort.returncode == 4, abort.stdout + abort.stderr
                body = harness.parse_report(abort)
                assert body["accepted"] is True and body["guarantee"] == "best_effort", body
                assert outside_git in body["pending"] or unreadable_git in body["pending"], body
                assert index_lock.is_file()
                assert git.poll() is None

                def detected_outside_git() -> tuple[bool, str]:
                    rec = cell.run_af(["reconcile", "--run", run.run_id], timeout=10)
                    assert rec.returncode == 4, rec.stdout + rec.stderr
                    assert index_lock.is_file() and git.poll() is None
                    pending = harness.parse_report(rec)["pending"]
                    assert outside_git in pending or unreadable_git in pending, pending
                    return outside_git in pending, rec.stdout

                harness.wait_until(detected_outside_git, timeout_s=10.0, interval_s=0.1)
            finally:
                _cleanup_proc(git)
        rec = cell.run_af(["reconcile", "--run", run.run_id])
        assert rec.returncode == 0, rec.stdout + rec.stderr
        _assert_p1_to_p3(cell, run.run_id, pids, run.ws_path, index_lock_path=index_lock)


@pytest.mark.parametrize("selector", ["--run", "--origin"], ids=["run", "origin"])
@pytest.mark.parametrize("detached", [False, True], ids=["same-pgid", "setsid"])
def test_grade_d_untraceable_group_blocks_admission_and_cleanup(
    tmp_path: Path, selector: str, detached: bool,
) -> None:
    middle_code = """import os, subprocess, sys, time
child = subprocess.Popen(["/bin/sleep", "120"], start_new_session=sys.argv[2] == "True")
with open(sys.argv[1], "w", encoding="utf-8") as report:
    report.write(f"{os.getppid()} {os.getpid()} {child.pid}")
time.sleep(120)
"""
    worker_code = """import subprocess, sys, time
subprocess.Popen([sys.executable, "-c", sys.argv[1], *sys.argv[2:]]).wait()
time.sleep(120)
"""
    with open_grade_d_cell(tmp_path) as cell:
        run = cell.start_run(origin="card:untraceable")
        assert run.run_id is not None and run.ws_path is not None
        report = tmp_path / "pids"
        supervisor = cell.popen_af(
            ["scope", "exec", "--run", run.run_id, "--role", "worker", "--attempt", "1",
             "--", sys.executable, "-c", worker_code, middle_code, str(report), str(detached)],
            cwd=run.ws_path,
            binary=cell.default_bin,
        )
        harness.wait_until(
            lambda: (report.is_file() and len(report.read_text().split()) == 3, "waiting for process tree"),
            timeout_s=15.0,
        )
        worker, middle, descendant = map(int, report.read_text().split())
        cell.track_fixture_pids(worker, middle, descendant)
        cell.record_worker_group(run.run_id, worker)
        assert os.getpgid(middle) == worker
        assert os.getpgid(descendant) == (descendant if detached else worker)
        assert descendant in dict(harness._macos_pids_with_cwd_under(str(run.ws_path.resolve()), set()))
        supervisor.kill()
        assert supervisor.wait(timeout=10) == -signal.SIGKILL
        cell.kill_fixture_pid(middle)
        harness.wait_until(
            lambda: (harness._proc_state(middle) is None, "waiting for middle process to be reaped"),
            timeout_s=10.0,
        )
        os.kill(worker, signal.SIGSTOP)
        _wait_proc_state(worker, ("T", "t"))
        row = _board(cell, run.run_id)["runs"][0]
        worker_leaf, = row["scope"]["leaves"]
        assert worker_leaf["members"] == 1 and worker_leaf["membership_complete"] is False, row
        assert row["scope"]["membership_complete"] is False and row["scope"]["frozen"] is False, row
        assert row["card_state"] == "WORKING" and "rmdir" not in row["cleanup"]["pending"], row

        cell.kill_fixture_pid(worker)
        harness.wait_until(
            lambda: (all(harness._proc_state(pid) is None for pid in (worker, middle)),
                     "waiting for both ancestors to be reaped"),
            timeout_s=10.0,
        )
        row = _board(cell, run.run_id)["runs"][0]
        worker_leaf, = row["scope"]["leaves"]
        assert worker_leaf["members"] == 0 and worker_leaf["membership_complete"] is False, row
        assert row["scope"]["membership_complete"] is False and row["scope"]["frozen"] is False, row

        refused = cell.run_af(
            ["scope", "exec", "--run", run.run_id, "--role", "worker", "--attempt", "1", "--", "/usr/bin/true"],
        )
        assert refused.returncode == 1 and "unconfirmed worker group membership" in refused.stderr
        assert len(cell.receipts(run.run_id)) == 1

        pending = cell.run_af([*cell.abort_args(run.run_id, selector), "--budget", "7"])
        assert pending.returncode == 4, pending.stdout + pending.stderr
        result = harness.parse_report(pending)
        assert result["accepted"] is True and result["pending"], result
        assert len(cell.receipts(run.run_id)) == 1
        assert harness._proc_state(descendant) not in (None, "Z", "T")
        cell.kill_fixture_pid(descendant)
        _wait_dead([descendant])

        final = cell.run_af(["reconcile", "--run", run.run_id])
        assert final.returncode == 0, final.stdout + final.stderr
        _assert_p1_to_p3(cell, run.run_id, [worker, middle, descendant], run.ws_path)


@pytest.mark.parametrize("fault", [
    "start.requested:hang",
    "start.worktree:hang",
    "start.worktree:kill",
    "start.genesis:kill",
])
def test_x14_grade_d_origin_cancels_the_request(tmp_path: Path, fault: str) -> None:
    with open_grade_d_cell(tmp_path, binary=harness.seam_af_bin()) as cell:
        origin, request_id = "card:x14", _fresh_uuid()
        start = cell.start_args(origin, request_id)
        log = tmp_path / "fault.log"
        starter = cell.popen_af(start, env={"AF_TEST_FAULT": fault, "AF_TEST_FAULT_LOG": str(log)})
        requested = scenario.wait_requested_line(starter)
        assert requested["requested"] == request_id, requested
        run_id = requested["run"]
        harness.wait_fault(log, fault.split(":")[0])
        if fault.endswith(":hang"):
            _wait_proc_state(starter.pid, ("T", "t"))
            if fault == "start.worktree:hang":
                retry = cell.popen_af(start, env={"AF_TEST_LOCK_DEADLINE_S": "1,60"})
                out, err = retry.communicate(timeout=15)
                assert retry.returncode == 3, out + err
                _wait_proc_state(starter.pid, ("T", "t"))
        else:
            starter.wait(timeout=15)
            assert starter.returncode == -signal.SIGKILL

        abort_args = ["abort", "--origin", origin]
        abort_env = {"AF_TEST_DISABLE": "guard,timer"}
        aborted = cell.run_af(abort_args, env=abort_env)
        assert aborted.returncode in (0, 4), aborted.stdout + aborted.stderr
        report = harness.parse_report(aborted)
        assert report["guarantee"] == "best_effort", report
        if starter.poll() is None:
            os.kill(starter.pid, signal.SIGCONT)
            starter.wait(timeout=15)
        if aborted.returncode == 4:
            assert report["accepted"] is True and "start_journal" in report["pending"], report
            completed = cell.run_af(abort_args, env=abort_env)
            assert completed.returncode == 0, completed.stdout + completed.stderr

        retried = cell.run_af(start)
        board = _board(cell)
        runs = [entry for entry in board["runs"] if entry["request_id"] == request_id]
        assert len(runs) <= 1, runs
        if runs:
            assert runs[0]["run"] == run_id and runs[0]["desired"] == "aborted", runs
            assert retried.returncode == 0, retried.stdout + retried.stderr
            replay = harness.parse_report(retried)
            assert replay["run"] == run_id and replay["idempotent"] is True, replay
        else:
            assert retried.returncode == 2, retried.stdout + retried.stderr
            row = next(r for r in board["requests"] if r["request_id"] == request_id)
            assert row["state"] == "cancelled" and row["cleanup"]["pending"] == [], row
            worktrees = harness.run_git(cell.repo.path, "worktree", "list", "--porcelain")
            assert worktrees.returncode == 0, worktrees.stderr
            assert f"int-{run_id}" not in worktrees.stdout
        assert not (cell.repo.common / "agent-flow" / "starts" / f"{run_id}.json").exists()


def test_x14b_grade_d_origin_converges_without_waking_starter(tmp_path: Path) -> None:
    with open_grade_d_cell(tmp_path, hook_git_wrapper=True, binary=harness.seam_af_bin()) as cell:
        origin, request_id = "card:x14b", _fresh_uuid()
        hook = cell.repo.common / "hooks" / "post-checkout"
        hook.parent.mkdir(exist_ok=True)
        marker = tmp_path / "hook-child.pid"
        hook.write_text(
            f"#!{sys.executable}\n"
            "import pathlib, subprocess, sys\n"
            "child = subprocess.Popen(['/bin/sleep', '60'], cwd=sys.argv[1], "
            "start_new_session=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)\n"
            f"pathlib.Path({str(marker)!r}).write_text(str(child.pid))\n",
            encoding="utf-8",
        )
        hook.chmod(0o755)
        log = tmp_path / "fault.log"
        starter = cell.popen_af(
            cell.start_args(origin, request_id),
            env={"AF_TEST_FAULT": "start.worktree:hang", "AF_TEST_FAULT_LOG": str(log)},
        )
        requested = scenario.wait_requested_line(starter)
        run_id = requested["run"]
        harness.wait_fault(log, "start.worktree")
        _wait_proc_state(starter.pid, ("T", "t"))
        hook_pid = int(marker.read_text(encoding="utf-8"))
        cell.track_fixture_pids(hook_pid)
        assert harness._proc_state(hook_pid) not in (None, "Z")

        aborted = cell.run_af(["abort", "--origin", origin], env={"AF_TEST_DISABLE": "guard,timer"})
        assert aborted.returncode == 0, aborted.stdout + aborted.stderr
        assert harness.parse_report(aborted)["guarantee"] == "best_effort"
        starter.wait(timeout=15)
        assert starter.returncode == -signal.SIGKILL
        board = _board(cell)
        assert not any(r["run"] == run_id for r in board["runs"])
        request = next(r for r in board["requests"] if r["request_id"] == request_id)
        assert request["state"] == "cancelled" and request["cleanup"]["pending"] == [], request
        assert f"int-{run_id}" not in harness.run_git(cell.repo.path, "worktree", "list").stdout
        assert not (cell.repo.common / "agent-flow" / "starts" / f"{run_id}.json").exists()


def test_x25_grade_d_origin_targets_the_latest_request(tmp_path: Path) -> None:
    with open_grade_d_cell(tmp_path, binary=harness.seam_af_bin()) as cell:
        origin = "card:x25"
        original = cell.start_run(origin=origin)
        aborted = cell.run_af(["abort", "--origin", origin], env={"AF_TEST_DISABLE": "guard,timer"})
        assert aborted.returncode == 0, aborted.stdout + aborted.stderr
        assert harness.parse_report(aborted)["guarantee"] == "best_effort"
        records = harness.ledger_records(cell.repo.common, original.run_id)

        request_id = _fresh_uuid()
        log = tmp_path / "fault.log"
        starter = cell.popen_af(
            cell.start_args(origin, request_id),
            env={"AF_TEST_FAULT": "start.requested:hang", "AF_TEST_FAULT_LOG": str(log)},
        )
        requested = scenario.wait_requested_line(starter)
        assert requested["requested"] == request_id, requested
        harness.wait_fault(log, "start.requested")
        _wait_proc_state(starter.pid, ("T", "t"))
        aborted = cell.run_af(["abort", "--origin", origin], env={"AF_TEST_DISABLE": "guard,timer"})
        assert aborted.returncode == 0, aborted.stdout + aborted.stderr
        assert harness.parse_report(aborted)["guarantee"] == "best_effort"
        os.kill(starter.pid, signal.SIGCONT)
        starter.wait(timeout=15)
        assert starter.returncode == 2
        board = _board(cell)
        assert [r["run"] for r in board["runs"]] == [original.run_id], board["runs"]
        assert harness.ledger_records(cell.repo.common, original.run_id) == records
        request = next(r for r in board["requests"] if r["request_id"] == request_id)
        assert request["state"] == "cancelled" and request["cleanup"]["pending"] == [], request


@pytest.fixture(scope="module")
def darwin_io_probe(tmp_path_factory: pytest.TempPathFactory) -> Path:
    library = tmp_path_factory.mktemp("darwin-io") / "probe.dylib"
    source = r"""
#include <errno.h>
#include <fcntl.h>
#include <limits.h>
#include <signal.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

static int observe_fsync(int fd)
{
    char path[PATH_MAX];
    const char *expected = getenv("AF_K18_FSYNC_DIR");
    if (!expected || fcntl(fd, F_GETPATH, path) < 0 || strcmp(path, expected) != 0)
        return fsync(fd);
    if (getenv("AF_K18_FSYNC_EIO")) {
        errno = EIO;
        return -1;
    }
    int rc = fsync(fd);
    const char *log = getenv("AF_K18_FSYNC_LOG");
    if (rc == 0 && log) {
        int trace = open(log, O_WRONLY | O_CREAT | O_APPEND, 0600);
        if (trace >= 0) {
            (void)write(trace, "fsync\n", 6);
            (void)close(trace);
        }
    }
    return rc;
}

__attribute__((used, section("__DATA,__interpose")))
static const struct { int (*replacement)(int); int (*original)(int); }
interpose_fsync = { observe_fsync, fsync };

static int observe_renameat(int from_fd, const char *from, int to_fd, const char *to)
{
    int rc = renameat(from_fd, from, to_fd, to);
    const char *expected = getenv("AF_K18_OWNER_DIR");
    char path[PATH_MAX];
    if (rc == 0 && expected && strcmp(to, "ledger.lock.owner") == 0
        && fcntl(to_fd, F_GETPATH, path) == 0 && strcmp(path, expected) == 0)
        raise(SIGSTOP);
    return rc;
}

__attribute__((used, section("__DATA,__interpose")))
static const struct {
    int (*replacement)(int, const char *, int, const char *);
    int (*original)(int, const char *, int, const char *);
} interpose_renameat = { observe_renameat, renameat };
"""
    build = subprocess.run(
        ["/usr/bin/cc", "-x", "c", "-dynamiclib", "-o", str(library), "-"],
        input=source,
        capture_output=True,
        text=True,
        check=False,
    )
    assert build.returncode == 0, build.stdout + build.stderr
    return library


@pytest.mark.parametrize("selector", ["--run", "--origin"], ids=["run", "origin"])
def test_x30_grade_d_default_lock_holder(tmp_path: Path, darwin_io_probe: Path, selector: str) -> None:
    with open_grade_d_cell(tmp_path) as cell:
        assert cell.default_bin.read_bytes() != cell.seam_bin.read_bytes()
        run = cell.start_run(origin="card:x30")
        assert run.run_id is not None and run.ws_path is not None
        _, rep = _start_worker_and_wait(cell, run.run_id, ["--setsid-children", "2"], tag="x30")
        pids = [rep["pid"], *rep["child_pids"]]
        cell.track_fixture_pids(*pids)
        run_dir = (cell.repo.common / "agent-flow" / "runs" / run.run_id).resolve()
        holder = cell.popen_af(
            ["continue", "--run", run.run_id], cwd=run.ws_path, binary=cell.default_bin,
            env={"DYLD_INSERT_LIBRARIES": str(darwin_io_probe), "AF_K18_OWNER_DIR": str(run_dir)},
        )
        _wait_proc_state(holder.pid, ("T", "t"))
        owner = json.loads((run_dir / "ledger.lock.owner").read_text())
        assert owner["pid"] == holder.pid and owner["start_time"] > 0
        deadline = time.monotonic() + 30
        abort = cell.run_af(
            cell.abort_args(run.run_id, selector), binary=cell.seam_bin,
            env={"AF_TEST_LOCK_DEADLINE_S": "1"}, timeout=25,
        )
        assert abort.returncode == 0, abort.stdout + abort.stderr
        assert harness.parse_report(abort)["guarantee"] == "best_effort"
        assert holder.wait(timeout=5) == -signal.SIGKILL
        _assert_p1_to_p3(cell, run.run_id, [*pids, holder.pid], run.ws_path, deadline=deadline)


@pytest.mark.parametrize("selector", ["--run", "--origin"], ids=["run", "origin"])
def test_x43_grade_d(tmp_path: Path, darwin_io_probe: Path, selector: str) -> None:
    for inject_eio in (False, True):
        base = tmp_path / ("eio" if inject_eio else "order")
        with open_grade_d_cell(base, binary=harness.seam_af_bin()) as cell:
            run = cell.start_run(origin="card:x43")
            worker, rep = _start_worker_and_wait(
                cell,
                run.run_id,
                ["--ignore-term", "--setsid-children", "2"],
                tag="x43",
                env={"AF_TEST_DISABLE": "sup_watch"},
            )
            pids = [rep["pid"], *rep["child_pids"]]
            cell.track_fixture_pids(*pids)
            run_dir = (cell.repo.common / "agent-flow" / "runs" / run.run_id).resolve()
            fault_log = base / "fault.log"
            sync_log = base / "fsync.log"
            env = {
                "AF_TEST_DISABLE": "guard,timer",
                "AF_TEST_FAULT_LOG": str(fault_log),
                "DYLD_INSERT_LIBRARIES": str(darwin_io_probe),
                "AF_K18_FSYNC_DIR": str(run_dir),
                "AF_K18_FSYNC_LOG": str(sync_log),
            }
            args = cell.abort_args(run.run_id, selector)
            if inject_eio:
                env["AF_K18_FSYNC_EIO"] = "1"
                result = cell.run_af(args, env=env)
                assert result.returncode == 4, result.stdout + result.stderr
                report = harness.parse_report(result)
                assert report["accepted"] is True and report["guarantee"] == "best_effort", report
                assert any("intent_durability" in str(item) for item in report["pending"]), report
                assert harness.p1a_members_dead(
                    pids, worker_pgids=tuple(cell.worker_pgids[run.run_id])
                )[0]
                reconciled = cell.run_af(["reconcile", "--run", run.run_id])
                assert reconciled.returncode == 0, reconciled.stdout + reconciled.stderr
            else:
                env["AF_TEST_FAULT"] = "abort.intent_linked:hang,abort.intent_synced:hang"
                abort = cell.popen_af(args, env=env)
                harness.wait_fault(fault_log, "abort.intent_linked", timeout=15.0)
                with (run_dir / "commit.gate").open("rb") as gate:
                    for point in ("abort.intent_linked", "abort.intent_synced"):
                        harness.wait_fault(fault_log, point, timeout=15.0)
                        _wait_proc_state(abort.pid, ("T", "t"))
                        assert (run_dir / "abort.intent").is_file()
                        synced = point == "abort.intent_synced"
                        assert sync_log.exists() == synced
                        if synced:
                            assert "fsync" in sync_log.read_text(encoding="utf-8").splitlines()
                        assert all(harness._proc_state(pid) not in (None, "Z", "T", "t") for pid in pids)
                        with pytest.raises(BlockingIOError):
                            fcntl.flock(gate, fcntl.LOCK_EX | fcntl.LOCK_NB)
                        os.kill(abort.pid, signal.SIGCONT)
                stdout, stderr = abort.communicate(timeout=30)
                assert abort.returncode == 0, stdout + stderr
                report = json.loads(stdout.splitlines()[-1])
                assert report["guarantee"] == "best_effort", report
            worker.wait(timeout=15)
            _assert_p1_to_p3(cell, run.run_id, pids, run.ws_path)


def _spawn_pty_shell_with_work(
    cell: GradeDCell,
    run_id: str,
    info_path: Path,
    rep_path: Path,
    *,
    worker_args: list[str],
    binary: Path,
    env_extra: dict[str, str] | None = None,
    spawn_sibling: bool = True,
):
    master, slave = pty.openpty()
    output = bytearray()
    stop_reader = threading.Event()

    def _drain() -> None:
        while not stop_reader.is_set():
            try:
                chunk = os.read(master, 4096)
            except OSError:
                break
            if not chunk:
                break
            output.extend(chunk)

    reader = threading.Thread(target=_drain, daemon=True)
    reader.start()

    child_script = (
        "import fcntl, json, os, pathlib, signal, subprocess, sys, termios, time\n"
        "def publish(path, data):\n"
        "    path = pathlib.Path(path)\n"
        "    tmp = path.with_suffix('.tmp')\n"
        "    tmp.write_text(json.dumps(data), encoding='utf-8')\n"
        "    tmp.replace(path)\n"
        "fcntl.ioctl(0, termios.TIOCSCTTY, 0)\n"
        "pgid = os.getpgrp()\n"
        "signal.signal(signal.SIGTTOU, signal.SIG_IGN)\n"
        "os.tcsetpgrp(0, pgid)\n"
        "signal.signal(signal.SIGTTOU, signal.SIG_DFL)\n"
        "sib = None\n"
        "if sys.argv[4] == '1':\n"
        "    sib = subprocess.Popen(['/bin/sleep', '60'])\n"
        "info = {'shell_pid': os.getpid(), 'shell_pgid': pgid, 'sibling_pid': sib.pid if sib else None}\n"
        "publish(sys.argv[1], info)\n"
        "work_cmd = json.loads(sys.argv[5])\n"
        "res = subprocess.run(work_cmd, check=False)\n"
        "fg_after = os.tcgetpgrp(0)\n"
        "publish(sys.argv[2], {'rc': res.returncode, 'shell_pgid': pgid, 'fg_after': fg_after, 'sib_alive': (sib is not None and sib.poll() is None)})\n"
        "if sys.argv[4] == '1':\n"
        "    time.sleep(30)\n"
        "if sib is not None and sib.poll() is None:\n"
        "    sib.terminate()\n"
        "    try:\n"
        "        sib.wait(timeout=3)\n"
        "    except subprocess.TimeoutExpired:\n"
        "        sib.kill()\n"
    )
    after_path = info_path.with_suffix(".after.json")
    work_cmd = [
        str(binary),
        "work",
        "--run",
        run_id,
        "--",
        sys.executable,
        str(FAKE_WORKER),
        *worker_args,
        "--report",
        str(rep_path),
    ]
    proc = subprocess.Popen(
        [
            sys.executable,
            "-c",
            child_script,
            str(info_path),
            str(after_path),
            "unused",
            "1" if spawn_sibling else "0",
            json.dumps(work_cmd),
        ],
        cwd=str(cell.repo.path),
        env=cell.env(env_extra),
        stdin=slave,
        stdout=slave,
        stderr=slave,
        start_new_session=True,
        close_fds=True,
    )
    os.close(slave)
    return proc, master, stop_reader, reader, after_path


def test_inherit_mode_group_kill_spares_supervisor_and_shell(tmp_path: Path) -> None:
    with open_grade_d_cell(tmp_path / "pos") as cell:
        run = cell.start_run(origin="card:inherit-pos")
        assert run.run_id is not None and run.ws_path is not None
        info_path = tmp_path / "pos-info.json"
        rep_path = tmp_path / "pos-rep.json"
        shell_proc, master, stop_reader, reader, after_path = _spawn_pty_shell_with_work(
            cell,
            run.run_id,
            info_path,
            rep_path,
            worker_args=["--silent", "--exit-after", "30"],
            binary=cell.default_bin,
            spawn_sibling=True,
        )
        info: dict = {}
        try:
            harness.wait_until(lambda: (info_path.is_file(), "waiting shell info"), timeout_s=15.0)
            info = json.loads(info_path.read_text(encoding="utf-8"))
            rep = _wait_report(rep_path, timeout_s=20.0)
            assert os.getpgid(rep["pid"]) != info["shell_pgid"], (rep, info)
            assert os.tcgetpgrp(master) == os.getpgid(rep["pid"])

            ab = cell.run_af(["abort", "--run", run.run_id])
            assert ab.returncode == 0, ab.stdout + ab.stderr
            _wait_dead([rep["pid"]], timeout_s=10.0)

            harness.wait_until(lambda: (after_path.is_file(), "waiting shell after info"), timeout_s=15.0)
            after = json.loads(after_path.read_text(encoding="utf-8"))
            assert after["fg_after"] == info["shell_pgid"], after
            assert after["sib_alive"] is True, after
            assert harness._proc_state(info["shell_pid"]) not in (None, "Z")
            assert harness._proc_state(info["sibling_pid"]) not in (None, "Z")
        finally:
            if info.get("sibling_pid"):
                _kill_pid_best_effort(info["sibling_pid"])
            _cleanup_proc(shell_proc)
            stop_reader.set()
            os.close(master)
            reader.join(timeout=2)

    with open_grade_d_cell(tmp_path / "neg", binary=harness.seam_af_bin()) as cell_neg:
        run_neg = cell_neg.start_run(origin="card:inherit-neg", binary=cell_neg.seam_bin)
        assert run_neg.run_id is not None
        info_neg_path = tmp_path / "neg-info.json"
        rep_neg_path = tmp_path / "neg-rep.json"
        shell_neg, master_neg, stop_neg, reader_neg, _ = _spawn_pty_shell_with_work(
            cell_neg,
            run_neg.run_id,
            info_neg_path,
            rep_neg_path,
            worker_args=["--silent", "--exit-after", "30"],
            binary=cell_neg.seam_bin,
            env_extra={"AF_TEST_DISABLE": "worker_dedicated_pgrp"},
            spawn_sibling=True,
        )
        info_neg: dict = {}
        try:
            harness.wait_until(lambda: (info_neg_path.is_file(), "waiting neg shell info"), timeout_s=15.0)
            info_neg = json.loads(info_neg_path.read_text(encoding="utf-8"))
            rep_neg = _wait_report(rep_neg_path, timeout_s=20.0)
            assert os.getpgid(rep_neg["pid"]) == info_neg["shell_pgid"]

            ab_neg = cell_neg.run_af(["abort", "--run", run_neg.run_id], binary=cell_neg.seam_bin)
            assert ab_neg.returncode == 0, ab_neg.stdout + ab_neg.stderr
            _wait_dead([rep_neg["pid"]], timeout_s=10.0)
            assert harness._proc_state(info_neg["sibling_pid"]) not in (None, "Z")
        finally:
            if info_neg.get("sibling_pid"):
                _kill_pid_best_effort(info_neg["sibling_pid"])
            _cleanup_proc(shell_neg)
            stop_neg.set()
            os.close(master_neg)
            reader_neg.join(timeout=2)


def test_tty_foreground_is_returned(tmp_path: Path) -> None:
    with open_grade_d_cell(tmp_path / "exit") as cell:
        run = cell.start_run(origin="card:tty-exit")
        assert run.run_id is not None
        info_path = tmp_path / "tty-exit-info.json"
        rep_path = tmp_path / "tty-exit-rep.json"
        shell_proc, master, stop_reader, reader, after_path = _spawn_pty_shell_with_work(
            cell,
            run.run_id,
            info_path,
            rep_path,
            worker_args=["--silent", "--exit-after", "0.6"],
            binary=cell.default_bin,
            spawn_sibling=False,
        )
        try:
            rep = _wait_report(rep_path, timeout_s=20.0)
            assert os.tcgetpgrp(master) == os.getpgid(rep["pid"])
            shell_proc.wait(timeout=20)
            assert shell_proc.returncode == 0
            after = json.loads(after_path.read_text(encoding="utf-8"))
            assert after["rc"] == 0
            assert after["fg_after"] == after["shell_pgid"], after
        finally:
            _cleanup_proc(shell_proc)
            stop_reader.set()
            os.close(master)
            reader.join(timeout=2)

    with open_grade_d_cell(tmp_path / "abort") as cell2:
        run2 = cell2.start_run(origin="card:tty-abort")
        assert run2.run_id is not None
        info2_path = tmp_path / "tty-abort-info.json"
        rep2_path = tmp_path / "tty-abort-rep.json"
        shell2, master2, stop2, reader2, after2_path = _spawn_pty_shell_with_work(
            cell2,
            run2.run_id,
            info2_path,
            rep2_path,
            worker_args=["--silent", "--exit-after", "30"],
            binary=cell2.default_bin,
            spawn_sibling=False,
        )
        try:
            rep = _wait_report(rep2_path, timeout_s=20.0)
            assert os.tcgetpgrp(master2) == os.getpgid(rep["pid"])
            ab = cell2.run_af(["abort", "--run", run2.run_id])
            assert ab.returncode == 0, ab.stdout + ab.stderr
            shell2.wait(timeout=20)
            after2 = json.loads(after2_path.read_text(encoding="utf-8"))
            assert after2["fg_after"] == after2["shell_pgid"], after2
        finally:
            _cleanup_proc(shell2)
            stop2.set()
            os.close(master2)
            reader2.join(timeout=2)


def test_gate_unavailable_is_not_accepted(tmp_path: Path) -> None:
    with open_grade_d_cell(tmp_path, done_capable=True, binary=harness.seam_af_bin()) as cell:
        run = cell.start_run(origin="card:gate-unavail")
        assert run.run_id is not None and run.ws_path is not None
        _prepare_work_handoff_d(cell, run.run_id, run.ws_path)

        flog = tmp_path / "append-hang.log"
        run_dir = cell.repo.common / "agent-flow" / "runs" / run.run_id
        cont = cell.popen_af(
            ["continue", "--run", run.run_id],
            cwd=run.ws_path,
            env={
                "AF_TEST_FAULT": "append.checked:hang",
                "AF_TEST_FAULT_LOG": str(flog),
                "AF_TEST_STALE_OWNER_START_DELTA": "1",
            },
        )
        occ = 0
        hit = None
        while True:
            occ += 1
            hit = harness.wait_fault(flog, "append.checked", timeout=30.0, occurrence=occ)
            _wait_proc_state(hit.pid, ("T", "t"))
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
            os.kill(hit.pid, signal.SIGCONT)
        assert hit is not None
        assert not any(
            r["type"] == "run.done" for r in harness.ledger_records(cell.repo.common, run.run_id)
        )

        ab = cell.run_af(
            ["abort", "--run", run.run_id],
            binary=cell.seam_bin,
            env={"AF_TEST_LOCK_DEADLINE_S": "1"},
        )
        assert ab.returncode == 3, ab.stdout + ab.stderr
        refused = harness.parse_report(ab)
        assert refused["accepted"] is False and refused["error"] == "busy", refused
        assert refused["run"] == run.run_id and refused["guarantee"] == "best_effort", refused
        assert not (run_dir / "abort.intent").exists()
        assert harness._proc_state(hit.pid) in ("T", "t")

        os.kill(hit.pid, signal.SIGCONT)
        cont.wait(timeout=30)
        assert cont.returncode == 0, (cont.stdout.read() if cont.stdout else "") + (
            cont.stderr.read() if cont.stderr else ""
        )
        assert not (run_dir / "abort.intent").exists()
        recs = harness.ledger_records(cell.repo.common, run.run_id)
        assert recs[-1]["type"] == "run.done"

        ab_after = cell.run_af(["abort", "--run", run.run_id])
        assert ab_after.returncode == 0, ab_after.stdout + ab_after.stderr
        rep = harness.parse_report(ab_after)
        assert rep == {"already": "done", "guarantee": "best_effort"}, rep
        recs_after = harness.ledger_records(cell.repo.common, run.run_id)
        assert recs_after[-1]["type"] == "run.done"
        assert not any(r["type"] == "run.aborted" for r in recs_after)


def test_lock_holder_by_record_only(tmp_path: Path) -> None:
    with open_grade_d_cell(tmp_path, binary=harness.seam_af_bin()) as cell:
        r1 = cell.start_run(origin="card:unrecorded")
        assert r1.run_id is not None and r1.ws_path is not None
        run_dir1 = cell.repo.common / "agent-flow" / "runs" / r1.run_id
        with _hold_flock_readonly(run_dir1 / "ledger.lock") as holder1:
            ab1 = cell.run_af(
                ["abort", "--run", r1.run_id],
                binary=cell.seam_bin,
                env={"AF_TEST_LOCK_DEADLINE_S": "1"},
            )
            assert ab1.returncode == 4, ab1.stdout + ab1.stderr
            rep1 = harness.parse_report(ab1)
            assert "lock_holder" in rep1.get("pending", []), rep1
            assert rep1.get("guarantee") == "best_effort", rep1
            assert holder1.poll() is None
            assert harness._proc_state(holder1.pid) not in (None, "Z")

        ab1_fin = cell.run_af(["abort", "--run", r1.run_id])
        assert ab1_fin.returncode == 0, ab1_fin.stdout + ab1_fin.stderr
        _assert_p1_to_p3(cell, r1.run_id, [], r1.ws_path)

        r2 = cell.start_run(origin="card:recorded")
        assert r2.run_id is not None and r2.ws_path is not None
        spec_rel = ".agent-flow/spec.md"
        if (r2.ws_path / spec_rel).is_file():
            harness.run_git(r2.ws_path, "add", "-f", "--", spec_rel)
            harness.run_git(r2.ws_path, "-c", "user.name=w", "-c", "user.email=w@e", "commit", "-q", "-m", "spec")
        flog2 = tmp_path / "rec-hang.log"
        cont2 = cell.popen_af(
            ["continue", "--run", r2.run_id],
            cwd=r2.ws_path,
            env={"AF_TEST_FAULT": "continue.locked:hang", "AF_TEST_FAULT_LOG": str(flog2)},
        )
        hit2 = harness.wait_fault(flog2, "continue.locked", timeout=15.0)
        _wait_proc_state(hit2.pid, ("T", "t"))

        ab2 = cell.run_af(
            ["abort", "--run", r2.run_id],
            binary=cell.seam_bin,
            env={"AF_TEST_LOCK_DEADLINE_S": "1"},
        )
        assert ab2.returncode == 0, ab2.stdout + ab2.stderr
        assert harness.parse_report(ab2).get("guarantee") == "best_effort"
        _cleanup_proc(cont2)
        _assert_p1_to_p3(cell, r2.run_id, [hit2.pid], r2.ws_path)


def test_stale_holder_record_is_not_killed(tmp_path: Path) -> None:
    with open_grade_d_cell(tmp_path, done_capable=True, binary=harness.seam_af_bin()) as cell:
        r_runlock = cell.start_run(origin="card:stale-runlock")
        assert r_runlock.run_id is not None and r_runlock.ws_path is not None
        spec_rel = ".agent-flow/spec.md"
        if (r_runlock.ws_path / spec_rel).is_file():
            harness.run_git(r_runlock.ws_path, "add", "-f", "--", spec_rel)
            harness.run_git(r_runlock.ws_path, "-c", "user.name=w", "-c", "user.email=w@e", "commit", "-q", "-m", "spec")
        flog_rl = tmp_path / "stale-rl.log"
        cont_rl = cell.popen_af(
            ["continue", "--run", r_runlock.run_id],
            cwd=r_runlock.ws_path,
            env={
                "AF_TEST_FAULT": "continue.locked:hang",
                "AF_TEST_FAULT_LOG": str(flog_rl),
                "AF_TEST_STALE_OWNER_START_DELTA": "1",
            },
        )
        hit_rl = harness.wait_fault(flog_rl, "continue.locked", timeout=15.0)
        _wait_proc_state(hit_rl.pid, ("T", "t"))

        ab_rl = cell.run_af(
            ["abort", "--run", r_runlock.run_id],
            binary=cell.seam_bin,
            env={"AF_TEST_LOCK_DEADLINE_S": "1"},
        )
        assert ab_rl.returncode == 4, ab_rl.stdout + ab_rl.stderr
        rep_rl = harness.parse_report(ab_rl)
        assert "lock_holder" in rep_rl.get("pending", []), rep_rl
        assert rep_rl.get("guarantee") == "best_effort"
        assert harness._proc_state(hit_rl.pid) in ("T", "t"), "stale run.lock holder must NOT be killed"

        os.kill(hit_rl.pid, signal.SIGKILL)
        _cleanup_proc(cont_rl)
        ab_rl_fin = cell.run_af(["abort", "--run", r_runlock.run_id])
        assert ab_rl_fin.returncode == 0, ab_rl_fin.stdout + ab_rl_fin.stderr
        _assert_p1_to_p3(cell, r_runlock.run_id, [hit_rl.pid], r_runlock.ws_path)

        r_gate = cell.start_run(origin="card:stale-gate")
        assert r_gate.run_id is not None and r_gate.ws_path is not None
        _prepare_work_handoff_d(cell, r_gate.run_id, r_gate.ws_path)
        flog_gt = tmp_path / "stale-gt.log"
        cont_gt = cell.popen_af(
            ["continue", "--run", r_gate.run_id],
            cwd=r_gate.ws_path,
            env={
                "AF_TEST_FAULT": "append.checked:hang",
                "AF_TEST_FAULT_LOG": str(flog_gt),
                "AF_TEST_STALE_OWNER_START_DELTA": "1",
            },
        )
        hit_gt = harness.wait_fault(flog_gt, "append.checked", timeout=30.0)
        _wait_proc_state(hit_gt.pid, ("T", "t"))

        ab_gt = cell.run_af(
            ["abort", "--run", r_gate.run_id],
            binary=cell.seam_bin,
            env={"AF_TEST_LOCK_DEADLINE_S": "1"},
        )
        assert ab_gt.returncode == 3, ab_gt.stdout + ab_gt.stderr
        assert not (cell.repo.common / "agent-flow" / "runs" / r_gate.run_id / "abort.intent").exists()
        assert harness._proc_state(hit_gt.pid) in ("T", "t"), "stale commit.gate holder must NOT be killed"

        os.kill(hit_gt.pid, signal.SIGKILL)
        _cleanup_proc(cont_gt)
        ab_gt_fin = cell.run_af(["abort", "--run", r_gate.run_id])
        assert ab_gt_fin.returncode == 0, ab_gt_fin.stdout + ab_gt_fin.stderr
        _assert_p1_to_p3(cell, r_gate.run_id, [hit_gt.pid], r_gate.ws_path)


def test_doctor_shows_gate_openers(tmp_path: Path) -> None:
    with open_grade_d_cell(tmp_path) as cell:
        run = cell.start_run(origin="card:doc-gate")
        assert run.run_id is not None and run.ws_path is not None
        spec_rel = ".agent-flow/spec.md"
        if (run.ws_path / spec_rel).is_file():
            harness.run_git(run.ws_path, "add", "-f", "--", spec_rel)
            harness.run_git(run.ws_path, "-c", "user.name=w", "-c", "user.email=w@e", "commit", "-q", "-m", "spec")
        c1 = cell.run_af(["continue", "--run", run.run_id], cwd=run.ws_path)
        assert c1.returncode == 0, c1.stdout + c1.stderr

        run_dir = cell.repo.common / "agent-flow" / "runs" / run.run_id
        gate_path = run_dir / "commit.gate"
        assert gate_path.is_file()

        with _hold_flock_readonly(gate_path) as holder:
            ab = cell.run_af(
                ["abort", "--run", run.run_id],
                binary=cell.seam_bin,
                env={"AF_TEST_LOCK_DEADLINE_S": "1"},
            )
            assert ab.returncode == 3, ab.stdout + ab.stderr
            assert not (run_dir / "abort.intent").exists()

            doc_res = cell.run_af(["doctor"])
            doc = harness.parse_report(doc_res)["doctor"]
            assert doc["scope"]["grade"] == "D"
            assert doc["scope"]["guarantee"] == "best_effort"
            openers = [e for e in doc["gate_openers"] if e["run"] == run.run_id]
            assert openers and holder.pid in openers[0]["pids"], doc["gate_openers"]
            gate_checks = [c for c in doc["checks"] if c["id"] == "scope.gate_openers"]
            assert gate_checks and str(holder.pid) in gate_checks[0]["message"], gate_checks

        ab2 = cell.run_af(["abort", "--run", run.run_id])
        assert ab2.returncode == 0, ab2.stdout + ab2.stderr
        assert harness.parse_report(ab2).get("guarantee") == "best_effort"
        _assert_p1_to_p3(cell, run.run_id, [holder.pid], run.ws_path)
