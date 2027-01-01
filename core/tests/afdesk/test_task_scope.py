"""M2 K23: managed task workers inside task leaves, cancel --task emptiness, task gate, controller scope, and pause-cancels-tasks.

Covers the 10 runnable acceptance tests in design/SPEC/M2.md §3 K23 (with
test_hold_pause_cancels_running_tasks following M1 K11):
  1. test_task_worker_in_task_leaf
  2. test_cancel_task_stops_true_only_when_empty
  3. test_cancel_task_after_supervisor_death
  4. test_cancelled_attempt_cannot_relaunch
  5. test_cancel_crash_then_reconcile
  6. test_run_abort_kills_task_workers
  7. test_existing_managed_tests_pass
  8. test_run_tasks_refused_in_worker_leaf
  9. test_run_tasks_controller_in_control_leaf
 10. test_pause_cancels_running_tasks
"""

from __future__ import annotations

import json
import os
import signal
import subprocess
import sys
from pathlib import Path

from . import harness

PROVIDER_SCRIPT = """#!/usr/bin/python3 -I
import runpy, sys
if sys.argv[1:] == ["--version"]:
    print("fixture-managed-provider 1.0")
else:
    runpy.run_path("worker.py", run_name="__main__")
"""

FINISH_SNIPPET = """
def git(*args):
    return subprocess.check_output(
        ["/usr/bin/git", "-c", "user.name=w", "-c", "user.email=w@e", "-c", "commit.gpgsign=false", *args],
        text=True,
    ).strip()
Path("result.txt").write_text("first\\n")
git("add", "result.txt")
git("commit", "-q", "-m", "RED")
Path("result.txt").write_text("second\\n")
git("add", "result.txt")
git("commit", "-q", "-m", "GREEN")
sha = git("rev-parse", "HEAD")
binding = json.loads(os.environ["AF_MANAGED_BINDING"])
binding["sha"] = sha
Path(".agent-flow-scratch").mkdir(exist_ok=True)
Path(".agent-flow-scratch/handoff.json").write_text(
    json.dumps(
        {
            "schema": 1,
            "binding": binding,
            "objective": "fixture work",
            "open_decisions": [],
            "final": True,
        }
    )
)
"""

PRELUDE = "import errno, json, os, signal, subprocess, sys, time\nfrom pathlib import Path\n"

SLEEP_WITH_ORPHAN_SNIPPET = """
orphan = subprocess.Popen(
    [
        sys.executable,
        "-I",
        "-c",
        "import os, time; from pathlib import Path; Path('orphan.txt').write_text(str(os.getpid())); time.sleep(60)",
    ],
    start_new_session=True,
)
while not Path("orphan.txt").exists():
    time.sleep(0.02)
Path("ready.txt").write_text(str(os.getpid()))
time.sleep(60)
"""


def _af_in_repo(
    ctx: harness.RepoContext,
    args: list[str],
    *,
    env: dict[str, str] | None = None,
    binary: Path | None = None,
    timeout: float = 60.0,
) -> subprocess.CompletedProcess[str]:
    merged_env: dict[str, str | None] = {"AF_HUMAN_SURFACE": "1"}
    if env:
        merged_env.update(env)
    return harness.run_af_env(
        args,
        env=merged_env,
        cwd=ctx.path,
        timeout=timeout,
        binary=binary or ctx.binary,
        state_root=ctx.state_root,
        home=ctx.home,
    )


def _popen_af_in_repo(
    ctx: harness.RepoContext,
    args: list[str],
    *,
    env: dict[str, str] | None = None,
    binary: Path | None = None,
) -> subprocess.Popen[str]:
    merged_env: dict[str, str | None] = {"AF_HUMAN_SURFACE": "1"}
    if env:
        merged_env.update(env)
    return harness.popen_af_env(
        args,
        env=merged_env,
        cwd=ctx.path,
        binary=binary or ctx.binary,
        state_root=ctx.state_root,
        home=ctx.home,
        start_new_session=True,
    )


def _setup_managed_repo(
    tmp_path: Path,
    worker_program: str,
    *,
    binary: Path | None = None,
    name: str = "repo",
    scoped: bool = True,
    composition: str = "core-stage1",
    tasks: list[dict] | None = None,
    max_parallel: int | None = None,
) -> tuple[harness.RepoContext, Path | None, str, dict]:
    af_bin = binary or harness.default_af_bin()
    provider = tmp_path / f"{name}-provider.py"
    provider.write_text(PROVIDER_SCRIPT, encoding="utf-8")
    provider.chmod(0o755)
    repo_dir = tmp_path / name
    files: dict[str, str] = {"worker.py": PRELUDE + worker_program}
    ctx = harness.new_repo(
        repo_dir,
        files=files,
        binary=af_bin,
        home=tmp_path / f"{name}-home",
        state_root=tmp_path / f"{name}-state",
        install_args=("--ci", "--toolchain", f"codex={provider}"),
    )
    sroot = (
        harness.scope_root(home=ctx.home, state_root=ctx.state_root, binary=af_bin)
        if scoped
        else None
    )
    spec_path = tmp_path / f"{name}-spec.md"
    spec_text = "- S1: managed task change works (verify: manual)\n"
    spec_path.write_text(spec_text, encoding="utf-8")

    extra_start = [
        "--managed",
        "--profile",
        "generic",
        "--model",
        "worker=codex:gpt-6.1-sol",
    ]
    _ = max_parallel
    started = harness.start_run(
        ctx,
        spec=spec_path,
        composition=composition,
        extra_args=extra_start,
        binary=af_bin,
    )
    assert started.run_id and started.ws_path
    run_id = started.run_id
    ws = started.ws_path
    spec_rel = ".agent-flow/spec.md"
    if (ws / spec_rel).is_file():
        harness.run_git(ws, "add", "-f", "--", spec_rel)
        harness.run_git(
            ws,
            "-c",
            "user.name=w",
            "-c",
            "user.email=w@e",
            "commit",
            "-q",
            "-m",
            "spec",
        )
    res = _af_in_repo(ctx, ["continue", "--run", run_id], binary=af_bin)
    assert res.returncode == 0, res.stdout + res.stderr

    plan = {
        "schema": 1,
        "spec_rev": 1,
        "tasks": tasks
        or [
            {
                "task_id": "t1",
                "title": "managed work",
                "criteria": ["S1"],
                "write_scope": ["**"],
            }
        ],
    }
    plan_path = tmp_path / f"{name}-plan.json"
    plan_path.write_text(json.dumps(plan), encoding="utf-8")
    res = _af_in_repo(
        ctx,
        ["plan", "submit", str(plan_path), "--run", run_id],
        binary=af_bin,
    )
    assert res.returncode == 0, res.stdout + res.stderr
    res = _af_in_repo(ctx, ["continue", "--run", run_id], binary=af_bin)
    assert res.returncode == 0, res.stdout + res.stderr
    report = json.loads(res.stdout.splitlines()[0])
    assert report["decision"] == {"decision": "spawn"}, report
    return ctx, sroot, run_id, report


def _wait_allocated(ctx: harness.RepoContext, run_id: str, task: str | None = None) -> dict:
    found: list[dict] = []

    def _has() -> tuple[bool, str]:
        nonlocal found
        recs = harness.ledger_records(ctx.common, run_id)
        found = [
            r["payload"]
            for r in recs
            if r["type"] == "managed.allocated" and (task is None or r.get("task") == task)
        ]
        return bool(found), f"allocated records={len(found)}"

    harness.wait_until(_has, timeout_s=30.0)
    return found[0]


def _wait_file_text(path: Path, timeout_s: float = 30.0) -> str:
    content = ""

    def _ready() -> tuple[bool, str]:
        nonlocal content
        if path.is_file():
            data = path.read_text(encoding="utf-8", errors="replace").strip()
            if data:
                content = data
                return True, "ok"
        return False, f"waiting for {path}"

    harness.wait_until(_ready, timeout_s=timeout_s)
    return content


def _pid_alive(pid: int) -> bool:
    stat = Path(f"/proc/{pid}/stat")
    if not stat.exists():
        return False
    try:
        raw = stat.read_text(encoding="utf-8")
    except OSError:
        return False
    after = raw.rsplit(") ", 1)[-1]
    state = after.split()[0] if after.split() else ""
    return state not in ("Z", "X", "x")


def _kill_pid_best_effort(pid: int | None) -> None:
    if pid is None or pid <= 1:
        return
    try:
        os.kill(pid, signal.SIGKILL)
    except OSError:
        pass


def _cleanup(ctx: harness.RepoContext, sroot: Path | None) -> None:
    try:
        harness.cleanup_repo_scopes(ctx)
    finally:
        if sroot is not None:
            harness.cleanup_scope_root(sroot)


def test_task_worker_in_task_leaf(tmp_path: Path) -> None:
    worker = (
        """
go = [False]
signal.signal(signal.SIGUSR1, lambda *_: go.__setitem__(0, True))
cg_text = Path("/proc/self/cgroup").read_text(encoding="utf-8")
leaf = os.environ.get("AF_SCOPE_LEAF", "")
run_id = os.environ.get("AF_RUN", "")
cg_rel = ""
for line in cg_text.splitlines():
    if line.startswith("0::"):
        cg_rel = line[3:].strip()
cg_write_denied = False
probe_procs = Path("/sys/fs/cgroup") / cg_rel.lstrip("/") / "cgroup.procs"
try:
    with open(probe_procs, "w", encoding="utf-8") as f:
        f.write("0")
except OSError as exc:
    cg_write_denied = exc.errno in (errno.EACCES, errno.EPERM)
Path("probe.json").write_text(json.dumps({
    "pid": os.getpid(),
    "cgroup": cg_rel,
    "af_run": run_id,
    "af_scope_leaf": leaf,
    "cgroup_write_denied": cg_write_denied,
}))
while not go[0]:
    time.sleep(0.02)
"""
        + FINISH_SNIPPET
    )
    ctx, sroot, run_id, _ = _setup_managed_repo(tmp_path, worker, name="k23-t1")
    assert sroot is not None
    proc: subprocess.Popen[str] | None = None
    try:
        proc = _popen_af_in_repo(ctx, ["run-tasks", "--run", run_id, "--provider", "codex"])
        alloc = _wait_allocated(ctx, run_id, "t1")
        checkout = Path(alloc["path"])
        probe = json.loads(_wait_file_text(checkout / "probe.json"))
        assert f"/run-{run_id}/task-t1-1" in probe["cgroup"], probe
        assert probe["af_run"] == run_id, probe
        assert probe["af_scope_leaf"] == "task-t1-1", probe
        assert probe["cgroup_write_denied"] is True, probe

        leaf_dir = sroot / f"run-{run_id}" / "task-t1-1"
        assert leaf_dir.is_dir()
        procs_txt = (leaf_dir / "cgroup.procs").read_text(encoding="utf-8")
        assert str(probe["pid"]) in procs_txt.splitlines()

        receipt_path = ctx.common / "agent-flow" / "runs" / run_id / "scope" / "task-t1-1.json"
        assert receipt_path.is_file()
        receipt = json.loads(receipt_path.read_text(encoding="utf-8"))
        assert receipt["state"] == "admitted"
        assert receipt["role"] == "task"
        assert receipt["task"] == "t1"
        assert receipt["attempt"] == 1

        os.kill(probe["pid"], signal.SIGUSR1)
        out, err = proc.communicate(timeout=30)
        assert proc.returncode == 0, out + err

        assert not leaf_dir.exists()
        assert not receipt_path.exists()

        collect = _af_in_repo(ctx, ["run-tasks", "--collect", "--run", run_id])
        assert collect.returncode == 0, collect.stdout + collect.stderr
    finally:
        if proc is not None and proc.poll() is None:
            proc.kill()
            proc.communicate(timeout=10)
        _cleanup(ctx, sroot)


def test_cancel_task_stops_true_only_when_empty(tmp_path: Path) -> None:
    ctx1, sroot1, run1, _ = _setup_managed_repo(tmp_path, SLEEP_WITH_ORPHAN_SNIPPET, name="k23-t2-ok")
    assert sroot1 is not None
    proc1: subprocess.Popen[str] | None = None
    orphan1: int | None = None
    try:
        proc1 = _popen_af_in_repo(ctx1, ["run-tasks", "--run", run1, "--provider", "codex"])
        alloc1 = _wait_allocated(ctx1, run1, "t1")
        checkout1 = Path(alloc1["path"])
        _wait_file_text(checkout1 / "ready.txt")
        orphan1 = int(_wait_file_text(checkout1 / "orphan.txt"))

        cancel_res = _af_in_repo(ctx1, ["cancel", "--run", run1, "--task", "t1"])
        assert cancel_res.returncode == 0, cancel_res.stdout + cancel_res.stderr
        body = json.loads(cancel_res.stdout.splitlines()[0])
        assert body["result"] == "cancel_requested", body
        assert body["stopped"] is True, body

        harness.wait_until(lambda: (not _pid_alive(orphan1), f"orphan1={orphan1} still alive"), timeout_s=15.0)
        assert not (sroot1 / f"run-{run1}" / "task-t1-1").exists()
        assert not (ctx1.common / "agent-flow" / "runs" / run1 / "scope" / "task-t1-1.json").exists()
        assert any(
            r["type"] == "attempt.cancelled" and r.get("task") == "t1" and r.get("attempt") == 1
            for r in harness.ledger_records(ctx1.common, run1)
        )
        proc1.communicate(timeout=20)
    finally:
        _kill_pid_best_effort(orphan1)
        if proc1 is not None and proc1.poll() is None:
            proc1.kill()
            proc1.communicate(timeout=10)
        _cleanup(ctx1, sroot1)

    seam_bin = harness.seam_af_bin()
    ctx2, sroot2, run2, _ = _setup_managed_repo(
        tmp_path, SLEEP_WITH_ORPHAN_SNIPPET, binary=seam_bin, name="k23-t2-fail"
    )
    assert sroot2 is not None
    proc2: subprocess.Popen[str] | None = None
    orphan2: int | None = None
    try:
        proc2 = _popen_af_in_repo(
            ctx2,
            ["run-tasks", "--run", run2, "--provider", "codex"],
            env={"AF_TEST_DISABLE": "cgroup_kill"},
            binary=seam_bin,
        )
        alloc2 = _wait_allocated(ctx2, run2, "t1")
        checkout2 = Path(alloc2["path"])
        _wait_file_text(checkout2 / "ready.txt")
        orphan2 = int(_wait_file_text(checkout2 / "orphan.txt"))

        disabled_cancel = _af_in_repo(
            ctx2,
            ["cancel", "--run", run2, "--task", "t1"],
            env={"AF_TEST_DISABLE": "cgroup_kill"},
            binary=seam_bin,
        )
        assert disabled_cancel.returncode == 4, disabled_cancel.stdout + disabled_cancel.stderr
        body2 = json.loads(disabled_cancel.stdout.splitlines()[0])
        assert body2["stopped"] is False, body2
        assert _pid_alive(orphan2)
        assert (sroot2 / f"run-{run2}" / "task-t1-1").is_dir()
    finally:
        _kill_pid_best_effort(orphan2)
        if proc2 is not None and proc2.poll() is None:
            proc2.kill()
            proc2.communicate(timeout=10)
        _cleanup(ctx2, sroot2)


def test_cancel_task_after_supervisor_death(tmp_path: Path) -> None:
    ctx, sroot, run_id, _ = _setup_managed_repo(tmp_path, SLEEP_WITH_ORPHAN_SNIPPET, name="k23-t3")
    assert sroot is not None
    proc: subprocess.Popen[str] | None = None
    orphan_pid: int | None = None
    try:
        proc = _popen_af_in_repo(ctx, ["run-tasks", "--run", run_id, "--provider", "codex"])
        alloc = _wait_allocated(ctx, run_id, "t1")
        checkout = Path(alloc["path"])
        _wait_file_text(checkout / "ready.txt")
        orphan_pid = int(_wait_file_text(checkout / "orphan.txt"))

        os.kill(proc.pid, signal.SIGKILL)
        proc.communicate(timeout=10)
        harness.wait_until(lambda: (not _pid_alive(proc.pid), "supervisor still alive"), timeout_s=10.0)
        assert _pid_alive(orphan_pid)

        cancel_res = _af_in_repo(ctx, ["cancel", "--run", run_id, "--task", "t1"])
        assert cancel_res.returncode == 0, cancel_res.stdout + cancel_res.stderr
        body = json.loads(cancel_res.stdout.splitlines()[0])
        assert body["stopped"] is True, body

        harness.wait_until(lambda: (not _pid_alive(orphan_pid), f"orphan {orphan_pid} still alive"), timeout_s=15.0)
        assert not (sroot / f"run-{run_id}" / "task-t1-1").exists()
        assert not (ctx.common / "agent-flow" / "runs" / run_id / "scope" / "task-t1-1.json").exists()
        assert any(
            r["type"] == "attempt.cancelled" and r.get("task") == "t1" and r.get("attempt") == 1
            for r in harness.ledger_records(ctx.common, run_id)
        )
    finally:
        _kill_pid_best_effort(orphan_pid)
        if proc is not None and proc.poll() is None:
            proc.kill()
            proc.communicate(timeout=10)
        _cleanup(ctx, sroot)


def test_cancelled_attempt_cannot_relaunch(tmp_path: Path) -> None:
    seam_bin = harness.seam_af_bin()
    ctx, sroot, run_id, _ = _setup_managed_repo(
        tmp_path, SLEEP_WITH_ORPHAN_SNIPPET, binary=seam_bin, name="k23-t4"
    )
    assert sroot is not None
    proc: subprocess.Popen[str] | None = None
    orphan_pid: int | None = None
    try:
        proc = _popen_af_in_repo(
            ctx,
            ["run-tasks", "--run", run_id, "--provider", "codex"],
            binary=seam_bin,
        )
        alloc = _wait_allocated(ctx, run_id, "t1")
        checkout = Path(alloc["path"])
        _wait_file_text(checkout / "ready.txt")
        orphan_pid = int(_wait_file_text(checkout / "orphan.txt"))

        cancel_res = _af_in_repo(ctx, ["cancel", "--run", run_id, "--task", "t1"], binary=seam_bin)
        assert cancel_res.returncode == 0, cancel_res.stdout + cancel_res.stderr
        proc.communicate(timeout=20)
        started_before = len([r for r in harness.ledger_records(ctx.common, run_id) if r["type"] == "managed.started"])

        relaunch = _af_in_repo(ctx, ["run-tasks", "--run", run_id, "--provider", "codex"], binary=seam_bin)
        assert relaunch.returncode == 2, relaunch.stdout + relaunch.stderr
        started_after = len([r for r in harness.ledger_records(ctx.common, run_id) if r["type"] == "managed.started"])
        assert started_after == started_before

        marker = tmp_path / "gate_marker.txt"
        gate_refused = _af_in_repo(
            ctx,
            [
                "scope",
                "exec",
                "--run",
                run_id,
                "--role",
                "task",
                "--task",
                "t1",
                "--attempt",
                "1",
                "--",
                sys.executable,
                "-c",
                f"from pathlib import Path; Path({str(marker)!r}).write_text('ran')",
            ],
            binary=seam_bin,
        )
        assert gate_refused.returncode == 2, gate_refused.stdout + gate_refused.stderr
        assert "attempt_cancelled" in (gate_refused.stdout + gate_refused.stderr)
        assert not marker.exists()

        gate_disabled = _af_in_repo(
            ctx,
            [
                "scope",
                "exec",
                "--run",
                run_id,
                "--role",
                "task",
                "--task",
                "t1",
                "--attempt",
                "1",
                "--",
                sys.executable,
                "-c",
                f"from pathlib import Path; Path({str(marker)!r}).write_text('ran')",
            ],
            env={"AF_TEST_DISABLE": "task_gate"},
            binary=seam_bin,
        )
        assert gate_disabled.returncode == 0, gate_disabled.stdout + gate_disabled.stderr
        assert marker.read_text(encoding="utf-8") == "ran"
    finally:
        _kill_pid_best_effort(orphan_pid)
        if proc is not None and proc.poll() is None:
            proc.kill()
            proc.communicate(timeout=10)
        _cleanup(ctx, sroot)


def test_cancel_crash_then_reconcile(tmp_path: Path) -> None:
    seam_bin = harness.seam_af_bin()
    ctx, sroot, run_id, _ = _setup_managed_repo(
        tmp_path, SLEEP_WITH_ORPHAN_SNIPPET, binary=seam_bin, name="k23-t5"
    )
    assert sroot is not None
    proc: subprocess.Popen[str] | None = None
    orphan_pid: int | None = None
    try:
        proc = _popen_af_in_repo(
            ctx,
            ["run-tasks", "--run", run_id, "--provider", "codex"],
            binary=seam_bin,
        )
        alloc = _wait_allocated(ctx, run_id, "t1")
        checkout = Path(alloc["path"])
        _wait_file_text(checkout / "ready.txt")
        orphan_pid = int(_wait_file_text(checkout / "orphan.txt"))

        flog = tmp_path / "cancel_fault.log"
        crash_cancel = _af_in_repo(
            ctx,
            ["cancel", "--run", run_id, "--task", "t1"],
            env={
                "AF_TEST_FAULT": "cancel_task.recorded:kill",
                "AF_TEST_FAULT_LOG": str(flog),
            },
            binary=seam_bin,
        )
        assert crash_cancel.returncode != 0
        assert "cancel_task.recorded" in flog.read_text(encoding="utf-8")
        assert any(
            r["type"] == "attempt.cancelled" and r.get("task") == "t1" and r.get("attempt") == 1
            for r in harness.ledger_records(ctx.common, run_id)
        )
        leaf_dir = sroot / f"run-{run_id}" / "task-t1-1"
        assert leaf_dir.is_dir()
        assert _pid_alive(orphan_pid)

        board_res = _af_in_repo(ctx, ["status", "--board"], binary=seam_bin)
        assert board_res.returncode == 0, board_res.stdout + board_res.stderr
        board_doc = json.loads(board_res.stdout.splitlines()[0])
        run_rows = [r for r in board_doc["runs"] if r.get("run") == run_id]
        assert run_rows and "leaf:task-t1-1" in run_rows[0]["cleanup"]["pending"], run_rows

        doc_res = _af_in_repo(ctx, ["doctor"], binary=seam_bin)
        assert doc_res.returncode in (0, 1), doc_res.stdout + doc_res.stderr
        doc_pending = json.loads(doc_res.stdout.splitlines()[0])["doctor"]["pending_cleanup"]
        assert any(
            p.get("run") == run_id and "leaf:task-t1-1" in p.get("pending", [])
            for p in doc_pending
        ), doc_pending

        sweep_res = _af_in_repo(ctx, ["stack", "list"], binary=seam_bin)
        assert sweep_res.returncode == 0, sweep_res.stdout + sweep_res.stderr
        harness.wait_until(
            lambda: (not _pid_alive(orphan_pid), f"orphan {orphan_pid} alive after sweep"),
            timeout_s=15.0,
        )
        assert not leaf_dir.exists()
        assert not (ctx.common / "agent-flow" / "runs" / run_id / "scope" / "task-t1-1.json").exists()

        rec = _af_in_repo(ctx, ["reconcile", "--run", run_id], binary=seam_bin)
        assert rec.returncode == 0, rec.stdout + rec.stderr
        rec_doc = json.loads(rec.stdout.splitlines()[0])
        assert rec_doc["converged"] is True, rec_doc
        proc.communicate(timeout=20)
    finally:
        _kill_pid_best_effort(orphan_pid)
        if proc is not None and proc.poll() is None:
            proc.kill()
            proc.communicate(timeout=10)
        _cleanup(ctx, sroot)


def test_run_abort_kills_task_workers(tmp_path: Path) -> None:
    tasks = [
        {"task_id": "t1", "title": "task 1", "criteria": ["S1"], "write_scope": ["a/**"]},
        {"task_id": "t2", "title": "task 2", "criteria": ["S1"], "write_scope": ["b/**"]},
    ]
    ctx, sroot, run_id, _ = _setup_managed_repo(
        tmp_path,
        SLEEP_WITH_ORPHAN_SNIPPET,
        name="k23-t6",
        composition="parallel@1",
        tasks=tasks,
    )
    assert sroot is not None
    proc: subprocess.Popen[str] | None = None
    orphan_pids: list[int] = []
    try:
        proc = _popen_af_in_repo(ctx, ["run-tasks", "--run", run_id, "--provider", "codex"])
        alloc1 = _wait_allocated(ctx, run_id, "t1")
        alloc2 = _wait_allocated(ctx, run_id, "t2")
        c1, c2 = Path(alloc1["path"]), Path(alloc2["path"])
        worker1 = int(_wait_file_text(c1 / "ready.txt"))
        orphan1 = int(_wait_file_text(c1 / "orphan.txt"))
        worker2 = int(_wait_file_text(c2 / "ready.txt"))
        orphan2 = int(_wait_file_text(c2 / "orphan.txt"))
        orphan_pids = [orphan1, orphan2]

        abort_res = _af_in_repo(ctx, ["abort", "--run", run_id])
        assert abort_res.returncode == 0, abort_res.stdout + abort_res.stderr
        proc.communicate(timeout=20)

        for pid in (worker1, orphan1, worker2, orphan2):
            assert not _pid_alive(pid), pid
        assert not (sroot / f"run-{run_id}").exists()
        assert not (ctx.common / "agent-flow" / "runs" / run_id / "scope" / "task-t1-1.json").exists()
        assert not (ctx.common / "agent-flow" / "runs" / run_id / "scope" / "task-t2-1.json").exists()
        ok_aborted, why_aborted = harness.p3_ledger_aborted(
            ctx.binary,
            ctx.path,
            ctx.common,
            run_id,
            state_root=ctx.state_root,
            home=ctx.home,
        )
        assert ok_aborted, why_aborted
    finally:
        for pid in orphan_pids:
            _kill_pid_best_effort(pid)
        if proc is not None and proc.poll() is None:
            proc.kill()
            proc.communicate(timeout=10)
        _cleanup(ctx, sroot)


def test_existing_managed_tests_pass(tmp_path: Path) -> None:
    ctx, _, run_id, _ = _setup_managed_repo(
        tmp_path,
        "Path('ready.txt').write_text('ready')\ntime.sleep(60)\n",
        scoped=False,
        name="k23-t7-unscoped",
    )
    proc: subprocess.Popen[str] | None = None
    try:
        proc = _popen_af_in_repo(ctx, ["run-tasks", "--run", run_id, "--provider", "codex"])
        alloc = _wait_allocated(ctx, run_id, "t1")
        _wait_file_text(Path(alloc["path"]) / "ready.txt")
        cancel_res = _af_in_repo(ctx, ["cancel", "--run", run_id, "--task", "t1"])
        assert cancel_res.returncode == 0, cancel_res.stdout + cancel_res.stderr
        body = json.loads(cancel_res.stdout.splitlines()[0])
        assert body["result"] == "cancel_requested", body
        assert body["stopped"] is False, body
        proc.communicate(timeout=20)
    finally:
        if proc is not None and proc.poll() is None:
            proc.kill()
            proc.communicate(timeout=10)
        _cleanup(ctx, None)


def test_run_tasks_refused_in_worker_leaf(tmp_path: Path) -> None:
    seam_bin = harness.seam_af_bin()
    ctx, sroot, run_id, _ = _setup_managed_repo(
        tmp_path,
        FINISH_SNIPPET,
        binary=seam_bin,
        name="k23-t8",
    )
    assert sroot is not None
    try:
        probe_py = (
            "import json, subprocess, sys; "
            "r = subprocess.run([sys.argv[1], 'run-tasks', '--run', sys.argv[2], '--provider', 'codex'], capture_output=True, text=True); "
            "print(json.dumps({'rc': r.returncode, 'out': r.stdout, 'err': r.stderr}))"
        )
        res = _af_in_repo(
            ctx,
            [
                "scope",
                "exec",
                "--run",
                run_id,
                "--role",
                "worker",
                "--attempt",
                "1",
                "--stdio",
                "pipe",
                "--",
                sys.executable,
                "-c",
                probe_py,
                str(seam_bin),
                run_id,
            ],
            binary=seam_bin,
        )
        assert res.returncode == 0, res.stdout + res.stderr
        inner = json.loads(res.stdout.splitlines()[-1])
        assert inner["rc"] == 2, inner
        assert "forbidden_in_leaf" in inner["err"], inner
        assert f"범위 밖에서 afx run-tasks --run {run_id}을 부르라" in inner["err"], inner
        assert not [r for r in harness.ledger_records(ctx.common, run_id) if r["type"] == "managed.started"]

        res_disabled = _af_in_repo(
            ctx,
            [
                "scope",
                "exec",
                "--run",
                run_id,
                "--role",
                "worker",
                "--attempt",
                "1",
                "--stdio",
                "pipe",
                "--",
                sys.executable,
                "-c",
                probe_py,
                str(seam_bin),
                run_id,
            ],
            env={"AF_TEST_DISABLE": "runtasks_outside"},
            binary=seam_bin,
        )
        assert res_disabled.returncode == 0, res_disabled.stdout + res_disabled.stderr
        inner_dis = json.loads(res_disabled.stdout.splitlines()[-1])
        assert "forbidden_in_leaf" not in inner_dis["err"], inner_dis
    finally:
        _cleanup(ctx, sroot)


def test_run_tasks_controller_in_control_leaf(tmp_path: Path) -> None:
    worker = """
task_leaf = os.environ.get("AF_SCOPE_LEAF", "")
cg_text = Path("/proc/self/cgroup").read_text(encoding="utf-8")
cg_rel = ""
for line in cg_text.splitlines():
    if line.startswith("0::"):
        cg_rel = line[3:].strip()
Path("probe.json").write_text(json.dumps({"task_leaf": task_leaf, "cgroup": cg_rel, "pid": os.getpid()}))
signal.pause()
"""
    tasks = [
        {"task_id": "t1", "title": "task 1", "criteria": ["S1"], "write_scope": ["a/**"]},
        {"task_id": "t2", "title": "task 2", "criteria": ["S1"], "write_scope": ["b/**"]},
    ]
    ctx, sroot, run_id, _ = _setup_managed_repo(
        tmp_path,
        worker,
        name="k23-t9",
        composition="parallel@1",
        tasks=tasks,
    )
    assert sroot is not None
    proc: subprocess.Popen[str] | None = None
    try:
        proc = _popen_af_in_repo(ctx, ["run-tasks", "--run", run_id, "--provider", "codex"])
        alloc1 = _wait_allocated(ctx, run_id, "t1")
        alloc2 = _wait_allocated(ctx, run_id, "t2")
        c1, c2 = Path(alloc1["path"]), Path(alloc2["path"])
        p1 = json.loads(_wait_file_text(c1 / "probe.json"))
        p2 = json.loads(_wait_file_text(c2 / "probe.json"))
        assert f"/run-{run_id}/task-t1-1" in p1["cgroup"], p1
        assert f"/run-{run_id}/task-t2-1" in p2["cgroup"], p2

        ctrl_leaf = sroot / f"run-{run_id}" / f"control-{proc.pid}"
        assert ctrl_leaf.is_dir()
        ctrl_procs = (ctrl_leaf / "cgroup.procs").read_text(encoding="utf-8").splitlines()
        assert str(proc.pid) in ctrl_procs
        assert len(ctrl_procs) >= 3, ctrl_procs
        assert str(p1["pid"]) not in ctrl_procs
        assert str(p2["pid"]) not in ctrl_procs
        assert (ctx.common / "agent-flow" / "runs" / run_id / "scope" / f"control-{proc.pid}.json").is_file()

        other_started = harness.start_run(ctx)
        assert other_started.run_id
        cross_res = _af_in_repo(
            ctx,
            [
                "scope",
                "exec",
                "--run",
                other_started.run_id,
                "--role",
                "worker",
                "--attempt",
                "1",
                "--stdio",
                "pipe",
                "--",
                sys.executable,
                "-c",
                "import json, subprocess, sys; r = subprocess.run([sys.argv[1], 'run-tasks', '--run', sys.argv[2], '--provider', 'codex'], capture_output=True, text=True); print(json.dumps({'rc': r.returncode, 'err': r.stderr}))",
                str(ctx.binary),
                run_id,
            ],
        )
        assert cross_res.returncode == 0, cross_res.stdout + cross_res.stderr
        cross_inner = json.loads(cross_res.stdout.splitlines()[-1])
        assert cross_inner["rc"] == 2, cross_inner
        assert "forbidden_in_leaf" in cross_inner["err"], cross_inner

        sup_pids = [int(x) for x in ctrl_procs]
        abort_res = _af_in_repo(ctx, ["abort", "--run", run_id])
        assert abort_res.returncode == 0, abort_res.stdout + abort_res.stderr
        proc.communicate(timeout=20)
        for pid in [*sup_pids, p1["pid"], p2["pid"]]:
            assert not _pid_alive(pid), pid
        assert not (sroot / f"run-{run_id}").exists()
        assert not (ctx.common / "agent-flow" / "runs" / run_id / "scope" / f"control-{proc.pid}.json").exists()
    finally:
        if proc is not None and proc.poll() is None:
            proc.kill()
            proc.communicate(timeout=10)
        _cleanup(ctx, sroot)


def test_pause_cancels_running_tasks(tmp_path: Path) -> None:
    worker = """
binding = json.loads(os.environ["AF_MANAGED_BINDING"])
task_leaf = os.environ.get("AF_SCOPE_LEAF", "")
if binding["attempt"] == 1:
    Path("ready.txt").write_text(str(os.getpid()))
    signal.pause()
target_dir = "a" if "-t1-" in task_leaf else "b"
Path(target_dir).mkdir(exist_ok=True)
def git(*args):
    return subprocess.check_output(
        ["/usr/bin/git", "-c", "user.name=w", "-c", "user.email=w@e", "-c", "commit.gpgsign=false", *args],
        text=True,
    ).strip()
target = f"{target_dir}/result.txt"
Path(target).write_text("first\\n")
git("add", target)
git("commit", "-q", "-m", "RED")
Path(target).write_text("second\\n")
git("add", target)
git("commit", "-q", "-m", "GREEN")
binding["sha"] = git("rev-parse", "HEAD")
Path(".agent-flow-scratch").mkdir(exist_ok=True)
Path(".agent-flow-scratch/handoff.json").write_text(
    json.dumps(
        {
            "schema": 1,
            "binding": binding,
            "objective": "fixture work",
            "open_decisions": [],
            "final": True,
        }
    )
)
"""
    tasks = [
        {"task_id": "t1", "title": "task 1", "criteria": ["S1"], "write_scope": ["a/**"]},
        {"task_id": "t2", "title": "task 2", "criteria": ["S1"], "write_scope": ["b/**"]},
    ]
    ctx, sroot, run_id, _ = _setup_managed_repo(
        tmp_path,
        worker,
        name="k23-t10",
        composition="parallel@1",
        tasks=tasks,
    )
    assert sroot is not None
    proc: subprocess.Popen[str] | None = None
    try:
        proc = _popen_af_in_repo(ctx, ["run-tasks", "--run", run_id, "--provider", "codex"])
        alloc1 = _wait_allocated(ctx, run_id, "t1")
        alloc2 = _wait_allocated(ctx, run_id, "t2")
        _wait_file_text(Path(alloc1["path"]) / "ready.txt")
        _wait_file_text(Path(alloc2["path"]) / "ready.txt")

        pause_res = _af_in_repo(ctx, ["pause", "--run", run_id])
        assert pause_res.returncode == 0, pause_res.stdout + pause_res.stderr
        proc.communicate(timeout=20)
        assert not (sroot / f"run-{run_id}" / "task-t1-1").exists()
        assert not (sroot / f"run-{run_id}" / "task-t2-1").exists()

        records = harness.ledger_records(ctx.common, run_id)
        pause_idx = max(i for i, r in enumerate(records) if r["type"] == "run.paused")
        tail = records[pause_idx + 1 :]
        cancelled_pairs = {
            (r["payload"]["task"], r["payload"]["attempt"])
            for r in tail
            if r["type"] == "attempt.cancelled"
        }
        assert cancelled_pairs == {("t1", 1), ("t2", 1)}, tail

        resume_res = _af_in_repo(ctx, ["resume", "--run", run_id])
        assert resume_res.returncode == 0, resume_res.stdout + resume_res.stderr

        relaunch = _af_in_repo(ctx, ["run-tasks", "--run", run_id, "--provider", "codex"], timeout=90.0)
        assert relaunch.returncode == 0, relaunch.stdout + relaunch.stderr

        collect = _af_in_repo(ctx, ["run-tasks", "--collect", "--run", run_id], timeout=60.0)
        assert collect.returncode == 0, collect.stdout + collect.stderr

        final_records = harness.ledger_records(ctx.common, run_id)
        t1_attempts = [
            r["attempt"]
            for r in final_records
            if r["type"] == "managed.allocated" and r.get("task") == "t1"
        ]
        t2_attempts = [
            r["attempt"]
            for r in final_records
            if r["type"] == "managed.allocated" and r.get("task") == "t2"
        ]
        assert t1_attempts == [1, 2], t1_attempts
        assert t2_attempts == [1, 2], t2_attempts
        assert not any(
            r["type"] in {"task.failed", "task.unknown"} for r in final_records
        ), [r for r in final_records if r["type"] in {"task.failed", "task.unknown"}]

        status_res = _af_in_repo(ctx, ["status", "--run", run_id])
        assert status_res.returncode == 0, status_res.stdout + status_res.stderr
        status_doc = json.loads(status_res.stdout.splitlines()[0])
        run_row = next(r for r in status_doc["runs"] if r["run"] == run_id)
        assert run_row.get("recovery") is None, run_row
    finally:
        if proc is not None and proc.poll() is None:
            proc.kill()
            proc.communicate(timeout=10)
        _af_in_repo(ctx, ["abort", "--run", run_id])
        _cleanup(ctx, sroot)

    seam_bin = harness.seam_af_bin()
    ctx2, sroot2, run_id2, _ = _setup_managed_repo(
        tmp_path,
        worker,
        binary=seam_bin,
        name="k23-t10-disabled",
        composition="parallel@1",
        tasks=tasks,
    )
    assert sroot2 is not None
    proc2: subprocess.Popen[str] | None = None
    try:
        proc2 = _popen_af_in_repo(ctx2, ["run-tasks", "--run", run_id2, "--provider", "codex"], binary=seam_bin)
        a1 = _wait_allocated(ctx2, run_id2, "t1")
        a2 = _wait_allocated(ctx2, run_id2, "t2")
        _wait_file_text(Path(a1["path"]) / "ready.txt")
        _wait_file_text(Path(a2["path"]) / "ready.txt")

        pause_dis = _af_in_repo(
            ctx2,
            ["pause", "--run", run_id2],
            env={"AF_TEST_DISABLE": "pause_cancels_tasks"},
            binary=seam_bin,
        )
        assert pause_dis.returncode == 0, pause_dis.stdout + pause_dis.stderr
        proc2.communicate(timeout=20)
        recs2 = harness.ledger_records(ctx2.common, run_id2)
        assert not any(r["type"] == "attempt.cancelled" for r in recs2), recs2

        resume_dis = _af_in_repo(ctx2, ["resume", "--run", run_id2], binary=seam_bin)
        assert resume_dis.returncode == 0, resume_dis.stdout + resume_dis.stderr
        relaunch_dis = _af_in_repo(
            ctx2,
            ["run-tasks", "--run", run_id2, "--provider", "codex"],
            binary=seam_bin,
        )
        assert relaunch_dis.returncode != 0, relaunch_dis.stdout + relaunch_dis.stderr
    finally:
        if proc2 is not None and proc2.poll() is None:
            proc2.kill()
            proc2.communicate(timeout=10)
        _af_in_repo(ctx2, ["abort", "--run", run_id2], binary=seam_bin)
        _cleanup(ctx2, sroot2)


def test_hold_pause_cancels_running_tasks(tmp_path: Path) -> None:
    worker = """
binding = json.loads(os.environ["AF_MANAGED_BINDING"])
task_leaf = os.environ.get("AF_SCOPE_LEAF", "")
if binding["attempt"] == 1:
    Path("ready.txt").write_text(str(os.getpid()))
    signal.pause()
target_dir = "a" if "-t1-" in task_leaf else "b"
Path(target_dir).mkdir(exist_ok=True)
def git(*args):
    return subprocess.check_output(
        ["/usr/bin/git", "-c", "user.name=w", "-c", "user.email=w@e", "-c", "commit.gpgsign=false", *args],
        text=True,
    ).strip()
target = f"{target_dir}/result.txt"
Path(target).write_text("first\\n")
git("add", target)
git("commit", "-q", "-m", "RED")
Path(target).write_text("second\\n")
git("add", target)
git("commit", "-q", "-m", "GREEN")
binding["sha"] = git("rev-parse", "HEAD")
Path(".agent-flow-scratch").mkdir(exist_ok=True)
Path(".agent-flow-scratch/handoff.json").write_text(
    json.dumps(
        {
            "schema": 1,
            "binding": binding,
            "objective": "fixture work",
            "open_decisions": [],
            "final": True,
        }
    )
)
"""
    tasks = [
        {"task_id": "t1", "title": "task 1", "criteria": ["S1"], "write_scope": ["a/**"]},
        {"task_id": "t2", "title": "task 2", "criteria": ["S1"], "write_scope": ["b/**"]},
    ]
    ctx, sroot, run_id, _ = _setup_managed_repo(
        tmp_path,
        worker,
        name="k23-t11",
        composition="parallel@1",
        tasks=tasks,
    )
    assert sroot is not None
    proc: subprocess.Popen[str] | None = None
    try:
        proc = _popen_af_in_repo(ctx, ["run-tasks", "--run", run_id, "--provider", "codex"])
        alloc1 = _wait_allocated(ctx, run_id, "t1")
        alloc2 = _wait_allocated(ctx, run_id, "t2")
        _wait_file_text(Path(alloc1["path"]) / "ready.txt")
        _wait_file_text(Path(alloc2["path"]) / "ready.txt")

        hold_res = _af_in_repo(ctx, ["hold", "--pause"])
        assert hold_res.returncode == 0, hold_res.stdout + hold_res.stderr
        proc.communicate(timeout=20)
        assert not (sroot / f"run-{run_id}" / "task-t1-1").exists()
        assert not (sroot / f"run-{run_id}" / "task-t2-1").exists()

        records = harness.ledger_records(ctx.common, run_id)
        assert not any(r["type"] == "run.paused" for r in records), records
        cancelled_pairs = {
            (r["payload"]["task"], r["payload"]["attempt"])
            for r in records
            if r["type"] == "attempt.cancelled"
        }
        assert cancelled_pairs == {("t1", 1), ("t2", 1)}, records

        clear_res = _af_in_repo(ctx, ["hold", "--clear"])
        assert clear_res.returncode == 0, clear_res.stdout + clear_res.stderr

        relaunch = _af_in_repo(ctx, ["run-tasks", "--run", run_id, "--provider", "codex"], timeout=90.0)
        assert relaunch.returncode == 0, relaunch.stdout + relaunch.stderr

        collect = _af_in_repo(ctx, ["run-tasks", "--collect", "--run", run_id], timeout=60.0)
        assert collect.returncode == 0, collect.stdout + collect.stderr

        final_records = harness.ledger_records(ctx.common, run_id)
        t1_attempts = [
            r["attempt"]
            for r in final_records
            if r["type"] == "managed.allocated" and r.get("task") == "t1"
        ]
        t2_attempts = [
            r["attempt"]
            for r in final_records
            if r["type"] == "managed.allocated" and r.get("task") == "t2"
        ]
        assert t1_attempts == [1, 2], t1_attempts
        assert t2_attempts == [1, 2], t2_attempts
        assert not any(
            r["type"] in {"task.failed", "task.unknown"} for r in final_records
        ), [r for r in final_records if r["type"] in {"task.failed", "task.unknown"}]

        status_res = _af_in_repo(ctx, ["status", "--run", run_id])
        assert status_res.returncode == 0, status_res.stdout + status_res.stderr
        status_doc = json.loads(status_res.stdout.splitlines()[0])
        run_row = next(r for r in status_doc["runs"] if r["run"] == run_id)
        assert run_row.get("recovery") is None, run_row
    finally:
        if proc is not None and proc.poll() is None:
            proc.kill()
            proc.communicate(timeout=10)
        _af_in_repo(ctx, ["hold", "--clear"])
        _af_in_repo(ctx, ["abort", "--run", run_id])
        _cleanup(ctx, sroot)

    seam_bin = harness.seam_af_bin()
    ctx2, sroot2, run_id2, _ = _setup_managed_repo(
        tmp_path,
        worker,
        binary=seam_bin,
        name="k23-t11-disabled",
        composition="parallel@1",
        tasks=tasks,
    )
    assert sroot2 is not None
    proc2: subprocess.Popen[str] | None = None
    try:
        proc2 = _popen_af_in_repo(ctx2, ["run-tasks", "--run", run_id2, "--provider", "codex"], binary=seam_bin)
        a1 = _wait_allocated(ctx2, run_id2, "t1")
        a2 = _wait_allocated(ctx2, run_id2, "t2")
        _wait_file_text(Path(a1["path"]) / "ready.txt")
        _wait_file_text(Path(a2["path"]) / "ready.txt")

        hold_dis = _af_in_repo(
            ctx2,
            ["hold", "--pause"],
            env={"AF_TEST_DISABLE": "pause_cancels_tasks"},
            binary=seam_bin,
        )
        assert hold_dis.returncode == 0, hold_dis.stdout + hold_dis.stderr
        proc2.communicate(timeout=20)
        recs2 = harness.ledger_records(ctx2.common, run_id2)
        assert not any(r["type"] == "attempt.cancelled" for r in recs2), recs2

        clear_dis = _af_in_repo(ctx2, ["hold", "--clear"], binary=seam_bin)
        assert clear_dis.returncode == 0, clear_dis.stdout + clear_dis.stderr
        relaunch_dis = _af_in_repo(
            ctx2,
            ["run-tasks", "--run", run_id2, "--provider", "codex"],
            binary=seam_bin,
        )
        assert relaunch_dis.returncode != 0, relaunch_dis.stdout + relaunch_dis.stderr
    finally:
        if proc2 is not None and proc2.poll() is None:
            proc2.kill()
            proc2.communicate(timeout=10)
        _af_in_repo(ctx2, ["hold", "--clear"], binary=seam_bin)
        _af_in_repo(ctx2, ["abort", "--run", run_id2], binary=seam_bin)
        _cleanup(ctx2, sroot2)
