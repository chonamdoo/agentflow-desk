"""M2 K21: role scopes (`role-pm-*`, `role-orchestrator-*`), verb restriction, and cleanup.

Covers the 10 runnable acceptance tests in design/SPEC/M2.md §3 K21 (the remaining
`test_hold_ends_role_scope` stacks onto M1 K11 `af hold`):
  1. test_pm_leaf_can_start_and_status
  2. test_pm_leaf_cannot_abort_pause_resume_approve_merge_hold
  3. test_role_from_cgroup_not_env
  4. test_pm_leaf_cannot_restart_cancelled_origin
  5. test_role_scope_end
  6. test_orphan_role_scope_reconciled
  7. test_role_is_single
  8. test_role_scope_visible_and_swept
  9. test_pm_leaf_start_does_not_sweep
 10. test_role_gate_refuses_on_hold
"""

from __future__ import annotations

import json
import os
import signal
import subprocess
import sys
from pathlib import Path

from . import harness


def _af_in_repo(
    ctx: harness.RepoContext,
    args: list[str],
    *,
    env: dict[str, str | None] | None = None,
    binary: Path | None = None,
    timeout: float = 60.0,
) -> subprocess.CompletedProcess[str]:
    merged: dict[str, str | None] = {"AF_HUMAN_SURFACE": "1"}
    if env:
        merged.update(env)
    return harness.run_af_env(
        args,
        env=merged,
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
    env: dict[str, str | None] | None = None,
    binary: Path | None = None,
) -> subprocess.Popen[str]:
    merged: dict[str, str | None] = {"AF_HUMAN_SURFACE": "1"}
    if env:
        merged.update(env)
    return harness.popen_af_env(
        args,
        env=merged,
        cwd=ctx.path,
        binary=binary or ctx.binary,
        state_root=ctx.state_root,
        home=ctx.home,
        start_new_session=True,
    )


def _setup_scoped_repo(
    tmp_path: Path,
    *,
    binary: Path | None = None,
    name: str = "repo",
) -> tuple[harness.RepoContext, Path, Path]:
    af_bin = binary or harness.default_af_bin()
    repo_dir = tmp_path / name
    ctx = harness.new_repo(
        repo_dir,
        binary=af_bin,
        home=tmp_path / f"{name}-home",
        state_root=tmp_path / f"{name}-state",
    )
    sroot = harness.scope_root(home=ctx.home, state_root=ctx.state_root, binary=af_bin)
    spec_path = tmp_path / f"{name}-spec.md"
    spec_path.write_text("- S1: role task works (verify: manual)\n", encoding="utf-8")
    return ctx, sroot, spec_path


def _wait_file_text(path: Path, timeout_s: float = 30.0) -> str:
    value = ""

    def _ready() -> tuple[bool, str]:
        nonlocal value
        if path.is_file():
            raw = path.read_text(encoding="utf-8", errors="replace").strip()
            if raw:
                value = raw
                return True, "ok"
        return False, f"waiting for {path}"

    harness.wait_until(_ready, timeout_s=timeout_s)
    return value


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


def _cleanup(ctx: harness.RepoContext, sroot: Path) -> None:
    try:
        harness.cleanup_repo_scopes(ctx)
        _af_in_repo(ctx, ["reconcile", "--all"])
    finally:
        harness.cleanup_scope_root(sroot)


def test_pm_leaf_can_start_and_status(tmp_path: Path) -> None:
    ctx, sroot, spec_path = _setup_scoped_repo(tmp_path, name="k21-t1")
    probe_out = tmp_path / "pm_probe.json"
    ready_file = tmp_path / "pm_ready.txt"
    pm_script = tmp_path / "pm_driver.py"
    pm_script.write_text(
        f"""
import errno, json, os, signal, subprocess, sys, time
from pathlib import Path

go = [False]
signal.signal(signal.SIGUSR1, lambda *_: go.__setitem__(0, True))
cg = Path("/proc/self/cgroup").read_text(encoding="utf-8")
cg_rel = next((ln[3:].strip() for ln in cg.splitlines() if ln.startswith("0::")), "")
probe_procs = Path("/sys/fs/cgroup") / cg_rel.lstrip("/") / "cgroup.procs"
cg_write_denied = False
try:
    with open(probe_procs, "w", encoding="utf-8") as f:
        f.write("0")
except OSError as exc:
    cg_write_denied = exc.errno in (errno.EACCES, errno.EPERM)

st = subprocess.run([sys.argv[1], "status", "--board"], capture_output=True, text=True)
start = subprocess.run(
    [sys.argv[1], "start", "--composition", "bugfix@1", "--origin", "card:pm-1", "--spec", sys.argv[2]],
    capture_output=True,
    text=True,
)
Path({str(ready_file)!r}).write_text(str(os.getpid()), encoding="utf-8")
while not go[0]:
    time.sleep(0.02)
Path({str(probe_out)!r}).write_text(
    json.dumps({{
        "pid": os.getpid(),
        "cgroup": cg_rel,
        "cg_write_denied": cg_write_denied,
        "status_rc": st.returncode,
        "status_out": st.stdout,
        "start_rc": start.returncode,
        "start_out": start.stdout,
        "start_err": start.stderr,
    }}),
    encoding="utf-8",
)
""",
        encoding="utf-8",
    )
    proc: subprocess.Popen[str] | None = None
    try:
        proc = _popen_af_in_repo(
            ctx,
            [
                "scope",
                "exec",
                "--role",
                "pm",
                "--project",
                "p1",
                "--",
                sys.executable,
                str(pm_script),
                str(ctx.binary),
                str(spec_path),
            ],
        )
        child_pid = int(_wait_file_text(ready_file))
        leaf_dir = sroot / "role-pm-p1" / "session-1"
        assert leaf_dir.is_dir()
        assert str(child_pid) in (leaf_dir / "cgroup.procs").read_text(encoding="utf-8").splitlines()
        receipt_path = ctx.state_root / "scopes" / "role-pm-p1" / "session-1.json"
        assert receipt_path.is_file()
        receipt = json.loads(receipt_path.read_text(encoding="utf-8"))
        assert receipt["state"] == "admitted"
        assert receipt["role"] == "pm"
        assert receipt["project"] == "p1"

        os.kill(child_pid, signal.SIGUSR1)
        out, err = proc.communicate(timeout=30)
        assert proc.returncode == 0, out + err

        probe = json.loads(_wait_file_text(probe_out))
        assert "/role-pm-p1/session-1" in probe["cgroup"], probe
        assert probe["cg_write_denied"] is True, probe
        assert probe["status_rc"] == 0, probe
        assert probe["start_rc"] == 0, probe
        start_doc = json.loads(probe["start_out"].splitlines()[0])
        assert start_doc["run"], start_doc

        assert not (sroot / "role-pm-p1").exists()
        assert not receipt_path.exists()
    finally:
        if proc is not None and proc.poll() is None:
            proc.kill()
            proc.communicate(timeout=10)
        _cleanup(ctx, sroot)


def test_pm_leaf_cannot_abort_pause_resume_approve_merge_hold(tmp_path: Path) -> None:
    ctx, sroot, spec_path = _setup_scoped_repo(tmp_path, name="k21-t2")
    started = harness.start_run(ctx, spec=spec_path)
    assert started.run_id
    run_id = started.run_id
    results_path = tmp_path / "verb_checks.json"
    check_script = tmp_path / "pm_verbs.py"
    check_script.write_text(
        """
import json, subprocess, sys
from pathlib import Path

af_bin, run_id, out_path, spec_path = sys.argv[1:5]
cmds = [
    ("abort", ["abort", "--run", run_id]),
    ("pause", ["pause", "--run", run_id]),
    ("resume", ["resume", "--run", run_id]),
    ("approve", ["continue", "--run", run_id, "--approve"]),
    ("approve_bare", ["approve", "--run", run_id]),
    ("merge", ["merge", "--run", run_id, "--expect", "deadbeef"]),
    ("hold", ["hold"]),
    ("continue", ["continue", "--run", run_id]),
    ("cancel", ["cancel", "--run", run_id, "--task", "t1"]),
    ("reconcile", ["reconcile"]),
    ("doctor", ["doctor"]),
    ("scope_end", ["scope", "end", "--role", "pm", "--project", "p1"]),
    ("project_prefixed_abort", ["--project", "p1", "abort", "--run", run_id]),
    ("skill_pick", ["skill"]),
]
rows = {}
for label, argv in cmds:
    r = subprocess.run([af_bin, *argv], capture_output=True, text=True)
    rows[label] = {"rc": r.returncode, "out": r.stdout, "err": r.stderr}
st = subprocess.run([af_bin, "status", "--run", run_id], capture_output=True, text=True)
rows["status"] = {"rc": st.returncode, "out": st.stdout, "err": st.stderr}
Path(out_path).write_text(json.dumps(rows), encoding="utf-8")
""",
        encoding="utf-8",
    )
    orch_out = tmp_path / "orch_checks.json"
    orch_script = tmp_path / "orch_verbs.py"
    orch_script.write_text(
        """
import json, subprocess, sys
from pathlib import Path

af_bin, run_id, out_path, spec_path = sys.argv[1:5]
rows = {}
for label, argv in [
    ("status", ["status", "--board"]),
    ("start", ["start", "--spec", spec_path]),
    ("abort", ["abort", "--run", run_id]),
    ("pause", ["pause", "--run", run_id]),
    ("hold", ["hold"]),
]:
    r = subprocess.run([af_bin, *argv], capture_output=True, text=True)
    rows[label] = {"rc": r.returncode, "out": r.stdout, "err": r.stderr}
Path(out_path).write_text(json.dumps(rows), encoding="utf-8")
""",
        encoding="utf-8",
    )
    try:
        pm_res = _af_in_repo(
            ctx,
            [
                "scope",
                "exec",
                "--role",
                "pm",
                "--project",
                "p1",
                "--",
                sys.executable,
                str(check_script),
                str(ctx.binary),
                run_id,
                str(results_path),
                str(spec_path),
            ],
        )
        assert pm_res.returncode == 0, pm_res.stdout + pm_res.stderr
        rows = json.loads(_wait_file_text(results_path))
        assert rows["status"]["rc"] == 0, rows["status"]
        for key, row in rows.items():
            if key == "status":
                continue
            assert row["rc"] == 2, (key, row)
            assert "forbidden_role" in row["err"], (key, row)

        orch_res = _af_in_repo(
            ctx,
            [
                "scope",
                "exec",
                "--role",
                "orchestrator",
                "--project",
                "global",
                "--",
                sys.executable,
                str(orch_script),
                str(ctx.binary),
                run_id,
                str(orch_out),
                str(spec_path),
            ],
        )
        assert orch_res.returncode == 0, orch_res.stdout + orch_res.stderr
        orows = json.loads(_wait_file_text(orch_out))
        assert orows["status"]["rc"] == 0, orows["status"]
        for key in ("start", "abort", "pause", "hold"):
            assert orows[key]["rc"] == 2, (key, orows[key])
            assert "forbidden_role" in orows[key]["err"], (key, orows[key])
    finally:
        _cleanup(ctx, sroot)


def test_role_from_cgroup_not_env(tmp_path: Path) -> None:
    ctx, sroot, spec_path = _setup_scoped_repo(tmp_path, name="k21-t3")
    started = harness.start_run(ctx, spec=spec_path)
    assert started.run_id
    run_id = started.run_id
    env_out = tmp_path / "env_bypass_check.json"
    env_script = tmp_path / "env_bypass.py"
    env_script.write_text(
        """
import json, os, subprocess, sys
from pathlib import Path

af_bin, run_id, out_path, spec_path = sys.argv[1:5]
clean_env = {
    "PATH": "/usr/bin:/bin",
    "LC_ALL": "C",
    "AF_HUMAN_SURFACE": "1",
    "AF_RUN": "",
    "AF_SCOPE_LEAF": "",
    "AGENT_FLOW_STATE_ROOT": "",
    "HOME": "/tmp/nonexistent-af-home",
}
abort_res = subprocess.run([af_bin, "abort", "--run", run_id], env=clean_env, capture_output=True, text=True)
pause_res = subprocess.run([af_bin, "pause", "--run", run_id], env=clean_env, capture_output=True, text=True)
start_res = subprocess.run([af_bin, "start", "--spec", spec_path], env=clean_env, capture_output=True, text=True)
Path(out_path).write_text(json.dumps({
    "abort": {"rc": abort_res.returncode, "err": abort_res.stderr},
    "pause": {"rc": pause_res.returncode, "err": pause_res.stderr},
    "start": {"rc": start_res.returncode, "out": start_res.stdout, "err": start_res.stderr},
}), encoding="utf-8")
""",
        encoding="utf-8",
    )
    try:
        res = _af_in_repo(
            ctx,
            [
                "scope",
                "exec",
                "--role",
                "pm",
                "--project",
                "p1",
                "--",
                sys.executable,
                str(env_script),
                str(ctx.binary),
                run_id,
                str(env_out),
                str(spec_path),
            ],
        )
        assert res.returncode == 0, res.stdout + res.stderr
        pm_data = json.loads(_wait_file_text(env_out))
        assert pm_data["abort"]["rc"] == 2 and "forbidden_role" in pm_data["abort"]["err"], pm_data
        assert pm_data["pause"]["rc"] == 2 and "forbidden_role" in pm_data["pause"]["err"], pm_data

        orch_out = tmp_path / "orch_env_check.json"
        orch_res = _af_in_repo(
            ctx,
            [
                "scope",
                "exec",
                "--role",
                "orchestrator",
                "--project",
                "global",
                "--",
                sys.executable,
                str(env_script),
                str(ctx.binary),
                run_id,
                str(orch_out),
                str(spec_path),
            ],
        )
        assert orch_res.returncode == 0, orch_res.stdout + orch_res.stderr
        orch_data = json.loads(_wait_file_text(orch_out))
        assert orch_data["start"]["rc"] == 2 and "forbidden_role" in orch_data["start"]["err"], orch_data
    finally:
        _cleanup(ctx, sroot)


def test_pm_leaf_cannot_restart_cancelled_origin(tmp_path: Path) -> None:
    seam_bin = harness.seam_af_bin()
    ctx, sroot, spec_path = _setup_scoped_repo(tmp_path, binary=seam_bin, name="k21-t4")
    pm_out = tmp_path / "pm_restart_check.json"
    pm_script = tmp_path / "pm_restart.py"
    pm_script.write_text(
        """
import json, subprocess, sys
from pathlib import Path

af_bin, spec_path, out_path = sys.argv[1:4]
tomb = subprocess.run([af_bin, "start", "--composition", "bugfix@1", "--origin", "card:orig-tomb", "--spec", spec_path], capture_output=True, text=True)
abrt = subprocess.run([af_bin, "start", "--composition", "bugfix@1", "--origin", "card:orig-abort", "--spec", spec_path], capture_output=True, text=True)
Path(out_path).write_text(json.dumps({
    "tomb": {"rc": tomb.returncode, "out": tomb.stdout, "err": tomb.stderr},
    "abrt": {"rc": abrt.returncode, "out": abrt.stdout, "err": abrt.stderr},
}), encoding="utf-8")
""",
        encoding="utf-8",
    )
    try:
        req1 = "0194b8c0-1234-7000-8000-000000000101"
        flog = tmp_path / "tomb_fault.log"
        killed_start = _af_in_repo(
            ctx,
            ["start", "--composition", "bugfix@1", "--origin", "card:orig-tomb", "--request-id", req1, "--spec", str(spec_path)],
            env={
                "AF_TEST_FAULT": "start.requested:kill",
                "AF_TEST_FAULT_LOG": str(flog),
            },
            binary=seam_bin,
        )
        assert killed_start.returncode != 0
        tomb_abort = _af_in_repo(ctx, ["abort", "--request", req1], binary=seam_bin)
        assert tomb_abort.returncode == 0, tomb_abort.stdout + tomb_abort.stderr

        started_ok = _af_in_repo(
            ctx,
            ["start", "--composition", "bugfix@1", "--origin", "card:orig-abort", "--spec", str(spec_path)],
            binary=seam_bin,
        )
        assert started_ok.returncode == 0, started_ok.stdout + started_ok.stderr
        aborted_run_id = json.loads(started_ok.stdout.splitlines()[0])["run"]
        run_abort = _af_in_repo(ctx, ["abort", "--run", aborted_run_id], binary=seam_bin)
        assert run_abort.returncode == 0, run_abort.stdout + run_abort.stderr

        pm_res = _af_in_repo(
            ctx,
            [
                "scope",
                "exec",
                "--role",
                "pm",
                "--project",
                "p1",
                "--",
                sys.executable,
                str(pm_script),
                str(seam_bin),
                str(spec_path),
                str(pm_out),
            ],
            binary=seam_bin,
        )
        assert pm_res.returncode == 0, pm_res.stdout + pm_res.stderr
        checks = json.loads(_wait_file_text(pm_out))
        for key in ("tomb", "abrt"):
            assert checks[key]["rc"] == 2, (key, checks[key])
            doc = json.loads(checks[key]["out"].splitlines()[0])
            assert doc["refused"] == "needs_human", (key, doc)

        human_ok = _af_in_repo(
            ctx,
            ["start", "--composition", "bugfix@1", "--origin", "card:orig-abort", "--spec", str(spec_path)],
            binary=seam_bin,
        )
        assert human_ok.returncode == 0, human_ok.stdout + human_ok.stderr
    finally:
        _cleanup(ctx, sroot)


def test_role_scope_end(tmp_path: Path) -> None:
    ctx, sroot, _ = _setup_scoped_repo(tmp_path, name="k21-t5")
    orphan_file = tmp_path / "role_orphan.txt"
    inner_end_file = tmp_path / "inner_end.json"
    role_prog = (
        f"import json, os, subprocess, sys, time; from pathlib import Path; "
        f"subprocess.Popen([sys.executable, '-I', '-c', \"import os, time; from pathlib import Path; Path({str(orphan_file)!r}).write_text(str(os.getpid())); time.sleep(60)\"], start_new_session=True); "
        f"r = subprocess.run([sys.argv[1], 'scope', 'end', '--role', 'pm', '--project', 'p1'], capture_output=True, text=True); "
        f"Path({str(inner_end_file)!r}).write_text(json.dumps({{'rc': r.returncode, 'err': r.stderr}})); "
        f"time.sleep(60)"
    )
    proc: subprocess.Popen[str] | None = None
    orphan_pid: int | None = None
    try:
        proc = _popen_af_in_repo(
            ctx,
            [
                "scope",
                "exec",
                "--role",
                "pm",
                "--project",
                "p1",
                "--",
                sys.executable,
                "-c",
                role_prog,
                str(ctx.binary),
            ],
        )
        orphan_pid = int(_wait_file_text(orphan_file))
        inner = json.loads(_wait_file_text(inner_end_file))
        assert inner["rc"] == 2, inner
        assert "forbidden_role" in inner["err"], inner

        end_res = _af_in_repo(ctx, ["scope", "end", "--role", "pm", "--project", "p1"])
        assert end_res.returncode == 0, end_res.stdout + end_res.stderr
        harness.wait_until(
            lambda: (not _pid_alive(orphan_pid), f"orphan {orphan_pid} still alive"),
            timeout_s=15.0,
        )
        proc.communicate(timeout=20)
        assert not (sroot / "role-pm-p1").exists()
        assert not (ctx.state_root / "scopes" / "role-pm-p1").exists()
    finally:
        _kill_pid_best_effort(orphan_pid)
        if proc is not None and proc.poll() is None:
            proc.kill()
            proc.communicate(timeout=10)
        _cleanup(ctx, sroot)


def test_orphan_role_scope_reconciled(tmp_path: Path) -> None:
    ctx, sroot, _ = _setup_scoped_repo(tmp_path, name="k21-t6")
    orphan_file = tmp_path / "orphan_rec.txt"
    role_prog = (
        f"import os, subprocess, sys, time; from pathlib import Path; "
        f"subprocess.Popen([sys.executable, '-I', '-c', \"import os, time; from pathlib import Path; Path({str(orphan_file)!r}).write_text(str(os.getpid())); time.sleep(60)\"], start_new_session=True); "
        f"time.sleep(60)"
    )
    proc: subprocess.Popen[str] | None = None
    orphan_pid: int | None = None
    try:
        proc = _popen_af_in_repo(
            ctx,
            [
                "scope",
                "exec",
                "--role",
                "pm",
                "--project",
                "p1",
                "--",
                sys.executable,
                "-c",
                role_prog,
            ],
        )
        orphan_pid = int(_wait_file_text(orphan_file))
        receipt = ctx.state_root / "scopes" / "role-pm-p1" / "session-1.json"
        harness.wait_until(lambda: (receipt.is_file(), "waiting receipt"), timeout_s=10.0)

        os.kill(proc.pid, signal.SIGKILL)
        proc.wait(timeout=10)
        assert _pid_alive(orphan_pid)
        assert (sroot / "role-pm-p1" / "session-1").is_dir()

        rec = harness.run_af_env(
            ["reconcile", "--all"],
            env={"AF_HUMAN_SURFACE": "1"},
            cwd=tmp_path,
            timeout=60.0,
            binary=ctx.binary,
            state_root=ctx.state_root,
            home=ctx.home,
        )
        assert rec.returncode == 0, rec.stdout + rec.stderr
        harness.wait_until(
            lambda: (not _pid_alive(orphan_pid), f"orphan {orphan_pid} still alive"),
            timeout_s=15.0,
        )
        assert not (sroot / "role-pm-p1").exists()
        assert not receipt.exists()
    finally:
        _kill_pid_best_effort(orphan_pid)
        if proc is not None and proc.poll() is None:
            proc.kill()
            proc.communicate(timeout=10)
        _cleanup(ctx, sroot)


def test_role_is_single(tmp_path: Path) -> None:
    ctx, sroot, _ = _setup_scoped_repo(tmp_path, name="k21-t7")
    ready = tmp_path / "single_ready.txt"
    proc: subprocess.Popen[str] | None = None
    try:
        proc = _popen_af_in_repo(
            ctx,
            [
                "scope",
                "exec",
                "--role",
                "pm",
                "--project",
                "p1",
                "--",
                sys.executable,
                "-c",
                f"import signal, time; from pathlib import Path; go=[False]; signal.signal(signal.SIGUSR1, lambda *_: go.__setitem__(0, True)); Path({str(ready)!r}).write_text(str(__import__('os').getpid()));\nwhile not go[0]: time.sleep(0.02)",
            ],
        )
        child_pid = int(_wait_file_text(ready))
        dup = _af_in_repo(
            ctx,
            [
                "scope",
                "exec",
                "--role",
                "pm",
                "--project",
                "p1",
                "--",
                sys.executable,
                "-c",
                "pass",
            ],
        )
        assert dup.returncode == 2, dup.stdout + dup.stderr
        assert "already_running" in (dup.stdout + dup.stderr), dup.stdout + dup.stderr

        other_proj = _af_in_repo(
            ctx,
            [
                "scope",
                "exec",
                "--role",
                "pm",
                "--project",
                "p2",
                "--",
                sys.executable,
                "-c",
                "pass",
            ],
        )
        assert other_proj.returncode == 0, other_proj.stdout + other_proj.stderr

        os.kill(child_pid, signal.SIGUSR1)
        out, err = proc.communicate(timeout=20)
        assert proc.returncode == 0, out + err
    finally:
        if proc is not None and proc.poll() is None:
            proc.kill()
            proc.communicate(timeout=10)
        _cleanup(ctx, sroot)


def test_role_scope_visible_and_swept(tmp_path: Path) -> None:
    ctx, sroot, spec_path = _setup_scoped_repo(tmp_path, name="k21-t8")
    seed_start = _af_in_repo(ctx, ["start", "--composition", "bugfix@1", "--origin", "card:seed-id", "--spec", str(spec_path)])
    assert seed_start.returncode == 0, seed_start.stdout + seed_start.stderr
    seed_doc = json.loads(seed_start.stdout.splitlines()[0])
    repo_id = (ctx.common / "agent-flow" / "repo-id").read_text(encoding="utf-8").strip()
    _af_in_repo(ctx, ["abort", "--run", seed_doc["run"]])

    pm_orphan_file = tmp_path / "pm_vis_orphan.txt"
    orch_orphan_file = tmp_path / "orch_vis_orphan.txt"
    pm_prog = (
        f"import os, subprocess, sys, time; from pathlib import Path; "
        f"subprocess.Popen([sys.executable, '-I', '-c', \"import os, time; from pathlib import Path; Path({str(pm_orphan_file)!r}).write_text(str(os.getpid())); time.sleep(60)\"], start_new_session=True); "
        f"time.sleep(60)"
    )
    orch_prog = (
        f"import os, subprocess, sys, time; from pathlib import Path; "
        f"subprocess.Popen([sys.executable, '-I', '-c', \"import os, time; from pathlib import Path; Path({str(orch_orphan_file)!r}).write_text(str(os.getpid())); time.sleep(60)\"], start_new_session=True); "
        f"time.sleep(60)"
    )
    pm_proc: subprocess.Popen[str] | None = None
    orch_proc: subprocess.Popen[str] | None = None
    pm_orphan: int | None = None
    orch_orphan: int | None = None
    try:
        pm_proc = _popen_af_in_repo(
            ctx,
            [
                "scope",
                "exec",
                "--role",
                "pm",
                "--project",
                repo_id,
                "--",
                sys.executable,
                "-c",
                pm_prog,
            ],
        )
        orch_proc = _popen_af_in_repo(
            ctx,
            [
                "scope",
                "exec",
                "--role",
                "orchestrator",
                "--project",
                "global",
                "--",
                sys.executable,
                "-c",
                orch_prog,
            ],
        )
        pm_orphan = int(_wait_file_text(pm_orphan_file))
        orch_orphan = int(_wait_file_text(orch_orphan_file))

        os.kill(pm_proc.pid, signal.SIGKILL)
        os.kill(orch_proc.pid, signal.SIGKILL)
        pm_proc.wait(timeout=10)
        orch_proc.wait(timeout=10)

        board_res = _af_in_repo(ctx, ["status", "--board"])
        assert board_res.returncode == 0, board_res.stdout + board_res.stderr
        board = json.loads(board_res.stdout.splitlines()[0])
        assert "roles" in board and isinstance(board["roles"], list), board
        pm_rows = [r for r in board["roles"] if r.get("role") == "pm" and r.get("project") == repo_id]
        assert pm_rows and pm_rows[0]["supervisor_alive"] is False and isinstance(pm_rows[0]["members"], int) and pm_rows[0]["members"] >= 1, board

        all_board_res = harness.run_af_env(
            ["status", "--all", "--board"],
            env={"AF_HUMAN_SURFACE": "1"},
            cwd=tmp_path,
            timeout=60.0,
            binary=ctx.binary,
            state_root=ctx.state_root,
            home=ctx.home,
        )
        assert all_board_res.returncode == 0, all_board_res.stdout + all_board_res.stderr
        all_board = json.loads(all_board_res.stdout.splitlines()[0])
        global_roles = all_board["global"]["roles"]
        orch_rows = [r for r in global_roles if r.get("role") == "orchestrator" and r.get("project") == "global"]
        assert orch_rows and orch_rows[0]["supervisor_alive"] is False and orch_rows[0]["members"] >= 1, all_board

        doc_res = _af_in_repo(ctx, ["doctor"])
        assert doc_res.returncode in (0, 1), doc_res.stdout + doc_res.stderr
        doc = json.loads(doc_res.stdout.splitlines()[0])
        pending = doc["doctor"]["pending_cleanup"]
        assert any(p.get("role") == "pm" and p.get("project") == repo_id for p in pending), pending

        doc_all_res = harness.run_af_env(
            ["doctor", "--all"],
            env={"AF_HUMAN_SURFACE": "1"},
            cwd=tmp_path,
            timeout=60.0,
            binary=ctx.binary,
            state_root=ctx.state_root,
            home=ctx.home,
        )
        assert doc_all_res.returncode == 0, doc_all_res.stdout + doc_all_res.stderr
        doc_all = json.loads(doc_all_res.stdout.splitlines()[0])
        proj_pending = [
            item
            for proj in doc_all["projects"]
            for item in proj.get("pending_cleanup", [])
        ]
        assert any(p.get("role") == "pm" and p.get("project") == repo_id for p in proj_pending), doc_all
        assert any(
            p.get("role") == "orchestrator" and p.get("project") == "global"
            for p in doc_all["pending_cleanup"]
        ), doc_all

        sweep_trigger = _af_in_repo(
            ctx,
            ["start", "--composition", "bugfix@1", "--origin", "card:sweep-roles", "--spec", str(spec_path)],
        )
        assert sweep_trigger.returncode == 0, sweep_trigger.stdout + sweep_trigger.stderr

        harness.wait_until(
            lambda: (
                not (sroot / f"role-pm-{repo_id}").exists() and not _pid_alive(pm_orphan),
                "pm role scope still exists after repo sweep",
            ),
            timeout_s=30.0,
        )
        assert (sroot / "role-orchestrator-global").is_dir()

        rec_all = harness.run_af_env(
            ["reconcile", "--all"],
            env={"AF_HUMAN_SURFACE": "1"},
            cwd=tmp_path,
            timeout=60.0,
            binary=ctx.binary,
            state_root=ctx.state_root,
            home=ctx.home,
        )
        assert rec_all.returncode == 0, rec_all.stdout + rec_all.stderr
        harness.wait_until(
            lambda: (
                not (sroot / "role-orchestrator-global").exists() and not _pid_alive(orch_orphan),
                "global orchestrator role scope still exists after reconcile --all",
            ),
            timeout_s=15.0,
        )
    finally:
        _kill_pid_best_effort(pm_orphan)
        _kill_pid_best_effort(orch_orphan)
        for p in (pm_proc, orch_proc):
            if p is not None and p.poll() is None:
                p.kill()
                p.communicate(timeout=10)
        _cleanup(ctx, sroot)


def test_pm_leaf_start_does_not_sweep(tmp_path: Path) -> None:
    seam_bin = harness.seam_af_bin()
    ctx, sroot, spec_path = _setup_scoped_repo(tmp_path, binary=seam_bin, name="k21-t9")
    pm_script = tmp_path / "pm_no_sweep.py"
    pm_script.write_text(
        """
import json, subprocess, sys
from pathlib import Path

af_bin, spec_path, out_path = sys.argv[1:4]
res = subprocess.run([af_bin, "start", "--composition", "bugfix@1", "--origin", "card:pm-clean-start", "--spec", spec_path], capture_output=True, text=True)
Path(out_path).write_text(json.dumps({"rc": res.returncode, "out": res.stdout, "err": res.stderr}), encoding="utf-8")
""",
        encoding="utf-8",
    )
    try:
        started = _af_in_repo(
            ctx,
            ["start", "--composition", "bugfix@1", "--origin", "card:dirty-run", "--spec", str(spec_path)],
            binary=seam_bin,
        )
        assert started.returncode == 0, started.stdout + started.stderr
        dirty_run = json.loads(started.stdout.splitlines()[0])["run"]

        crash_abort = _af_in_repo(
            ctx,
            ["abort", "--run", dirty_run],
            env={
                "AF_TEST_DISABLE": "guard,timer",
                "AF_TEST_FAULT": "abort.intent_written:kill",
                "AF_TEST_FAULT_LOG": str(tmp_path / "dirty_abort.log"),
            },
            binary=seam_bin,
        )
        assert crash_abort.returncode != 0

        doc_before = _af_in_repo(ctx, ["doctor"], binary=seam_bin)
        assert doc_before.returncode in (0, 1), doc_before.stdout + doc_before.stderr
        pending_before = json.loads(doc_before.stdout.splitlines()[0])["doctor"]["pending_cleanup"]
        assert any(p.get("run") == dirty_run for p in pending_before), pending_before

        pm_res_file = tmp_path / "pm_no_sweep_out.json"
        pm_exec = _af_in_repo(
            ctx,
            [
                "scope",
                "exec",
                "--role",
                "pm",
                "--project",
                "p1",
                "--",
                sys.executable,
                str(pm_script),
                str(seam_bin),
                str(spec_path),
                str(pm_res_file),
            ],
            binary=seam_bin,
        )
        assert pm_exec.returncode == 0, pm_exec.stdout + pm_exec.stderr
        pm_data = json.loads(_wait_file_text(pm_res_file))
        assert pm_data["rc"] == 0, pm_data
        assert "EACCES" not in pm_data["err"] and "Permission denied" not in pm_data["err"], pm_data

        doc_mid = _af_in_repo(ctx, ["doctor"], binary=seam_bin)
        assert doc_mid.returncode in (0, 1), doc_mid.stdout + doc_mid.stderr
        pending_mid = json.loads(doc_mid.stdout.splitlines()[0])["doctor"]["pending_cleanup"]
        assert any(p.get("run") == dirty_run for p in pending_mid), pending_mid

        pm_dis_file = tmp_path / "pm_dis_sweep_out.json"
        pm_exec_dis = _af_in_repo(
            ctx,
            [
                "scope",
                "exec",
                "--role",
                "pm",
                "--project",
                "p1",
                "--",
                sys.executable,
                str(pm_script),
                str(seam_bin),
                str(spec_path),
                str(pm_dis_file),
            ],
            env={"AF_TEST_DISABLE": "inleaf_no_sweep"},
            binary=seam_bin,
        )
        assert pm_exec_dis.returncode == 0, pm_exec_dis.stdout + pm_exec_dis.stderr
        doc_after = _af_in_repo(ctx, ["doctor"], binary=seam_bin)
        assert doc_after.returncode in (0, 1), doc_after.stdout + doc_after.stderr
        pending_after = json.loads(doc_after.stdout.splitlines()[0])["doctor"]["pending_cleanup"]
        assert not any(p.get("run") == dirty_run for p in pending_after), pending_after
    finally:
        _cleanup(ctx, sroot)


def test_role_gate_refuses_on_hold(tmp_path: Path) -> None:
    seam_bin = harness.seam_af_bin()
    ctx, sroot, _ = _setup_scoped_repo(tmp_path, binary=seam_bin, name="k21-t10")
    marker = tmp_path / "hold_gate_ran.txt"
    try:
        set_hold = _af_in_repo(ctx, ["__test_set_repo_hold", "pause"], binary=seam_bin)
        assert set_hold.returncode == 0, set_hold.stdout + set_hold.stderr

        refused = _af_in_repo(
            ctx,
            [
                "scope",
                "exec",
                "--role",
                "pm",
                "--project",
                "p1",
                "--",
                sys.executable,
                "-c",
                f"from pathlib import Path; Path({str(marker)!r}).write_text('ran', encoding='utf-8')",
            ],
            binary=seam_bin,
        )
        assert refused.returncode == 2, refused.stdout + refused.stderr
        assert "on_hold" in (refused.stdout + refused.stderr), refused.stdout + refused.stderr
        assert not marker.exists()
        assert not (sroot / "role-pm-p1").exists()

        bypassed = _af_in_repo(
            ctx,
            [
                "scope",
                "exec",
                "--role",
                "pm",
                "--project",
                "p1",
                "--",
                sys.executable,
                "-c",
                f"from pathlib import Path; Path({str(marker)!r}).write_text('bypassed', encoding='utf-8')",
            ],
            env={"AF_TEST_DISABLE": "role_gate_hold"},
            binary=seam_bin,
        )
        assert bypassed.returncode == 0, bypassed.stdout + bypassed.stderr
        assert marker.read_text(encoding="utf-8") == "bypassed"
        marker.unlink()

        cleared = _af_in_repo(ctx, ["__test_set_repo_hold", "clear"], binary=seam_bin)
        assert cleared.returncode == 0, cleared.stdout + cleared.stderr

        allowed = _af_in_repo(
            ctx,
            [
                "scope",
                "exec",
                "--role",
                "pm",
                "--project",
                "p1",
                "--",
                sys.executable,
                "-c",
                f"from pathlib import Path; Path({str(marker)!r}).write_text('after-clear', encoding='utf-8')",
            ],
            binary=seam_bin,
        )
        assert allowed.returncode == 0, allowed.stdout + allowed.stderr
        assert marker.read_text(encoding="utf-8") == "after-clear"
    finally:
        _cleanup(ctx, sroot)
