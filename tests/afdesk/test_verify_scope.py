"""M0 K4: verify, provision & reviewer scoping (in-leaf vs outside control/verify leaves).

Covers all 11 acceptance tests in design/SPEC/M0.md §4 K4:
  1. test_gate_in_worker_leaf_stays
  2. test_outside_continue_uses_verify_leaf
  3. test_cancel_kills_gate_orphans
  4. test_sigterm_during_verify_ends_gate
  5. test_outside_gate_refused_after_abort
  6. test_reviewer_cancel
  7. test_sweep_kills_before_delete
  8. test_outside_continue_joins_control_leaf
  9. test_cancel_kills_outside_continue_without_wake
 10. test_no_residue_recreated_after_cancel
 11. test_control_af_rechecks_after_join_and_does_not_promote
"""

from __future__ import annotations

import json
import os
import signal
import subprocess
import time
from pathlib import Path

from afdesk import harness

PROFILE_ID = "k4verify"


def _proc_stat_fields(pid: int) -> list[str] | None:
    try:
        stat = Path(f"/proc/{pid}/stat").read_text(encoding="utf-8")
    except OSError:
        return None
    rparen = stat.rfind(")")
    if rparen == -1:
        return None
    return stat[rparen + 2 :].split()


def _pid_start_time(pid: int) -> int | None:
    fields = _proc_stat_fields(pid)
    if not fields or len(fields) < 20:
        return None
    try:
        return int(fields[19])
    except ValueError:
        return None


def _pid_alive(pid: int, expected_start: int | None = None) -> bool:
    fields = _proc_stat_fields(pid)
    if not fields or fields[0] in ("Z", "X"):
        return False
    if expected_start is not None:
        if len(fields) < 20:
            return False
        try:
            if int(fields[19]) != expected_start:
                return False
        except ValueError:
            return False
    return True


def _wait_stopped(pid: int, timeout: float = 10.0) -> None:
    def _is_stopped() -> tuple[bool, str]:
        fields = _proc_stat_fields(pid)
        if not fields:
            return False, f"pid {pid} vanished while waiting for SIGSTOP"
        if fields[0] in ("T", "t"):
            return True, "ok"
        return False, f"pid {pid} state is {fields[0]!r}, waiting for T/t"

    harness.wait_until(_is_stopped, timeout_s=timeout, interval_s=0.01)


def _kill_pid_verified(pid: int, expected_start: int | None = None) -> None:
    if pid <= 1 or expected_start is None:
        return
    if not _pid_alive(pid, expected_start):
        return
    try:
        os.kill(pid, signal.SIGKILL)
    except OSError:
        pass


def _kill_proc(proc: subprocess.Popen[str] | None) -> None:
    if proc is None:
        return
    try:
        os.kill(proc.pid, signal.SIGCONT)
    except OSError:
        pass
    try:
        proc.kill()
    except OSError:
        pass
    try:
        proc.wait(timeout=5)
    except Exception:
        pass


def _run_af(
    args: list[str],
    *,
    ctx: harness.RepoContext,
    binary: Path,
    env: dict[str, str | None] | None = None,
    timeout: float = 120.0,
) -> subprocess.CompletedProcess[str]:
    return harness.run_af_env(
        args,
        cwd=ctx.path,
        binary=binary,
        home=ctx.home,
        state_root=ctx.state_root,
        env=harness.inherited_test_env(env),
        timeout=timeout,
    )


def _cgroup_procs(cgroup_dir: Path) -> list[int]:
    try:
        raw = (cgroup_dir / "cgroup.procs").read_text(encoding="utf-8")
    except OSError:
        return []
    return [int(line) for line in raw.splitlines() if line.strip().isdigit()]


def _profile_yaml(gates: list[dict], *, pid: str = PROFILE_ID) -> str:
    lines = [
        f"id: {pid}",
        "branching:",
        "  base: main",
        "  integration: main",
        "pr:",
        "  target_branch: main",
        "gates:",
    ]
    for g in gates:
        lines.append(f"  - id: {g['id']}")
        for key in ("command", "required", "phase", "timeout_s", "execution", "network"):
            if key in g:
                lines.append(f"    {key}: {json.dumps(g[key])}")
    scripts = sorted({
        g["command"][1]
        for g in gates
        if isinstance(g.get("command"), list)
        and len(g["command"]) >= 2
        and g["command"][0] == "python3"
        and isinstance(g["command"][1], str)
        and g["command"][1].endswith(".py")
    })
    if scripts:
        lines.append(f"judge_inputs: {json.dumps(scripts)}")
    return "\n".join(lines) + "\n"


def _junit_helper() -> str:
    return (
        "import os\n"
        "def write_junit_pass():\n"
        "    p = os.environ.get('AF_VERIFY_JUNIT')\n"
        "    if p:\n"
        "        with open(p, 'w', encoding='utf-8') as f:\n"
        "            f.write('<testsuite tests=\"1\"><testcase name=\"ok\"/></testsuite>')\n"
    )


def _setup_run_at_work(
    tmp_path: Path,
    *,
    gates: list[dict],
    gate_files: dict[str, str],
    binary: Path,
    install_args: tuple[str, ...] = ("--ci",),
    subdir: str = "case",
) -> tuple[harness.RepoContext, Path, harness.RunResult]:
    base = tmp_path / subdir
    base.mkdir(parents=True, exist_ok=True)
    ctx = harness.new_repo(
        base / "repo",
        binary=binary,
        state_root=base / "state",
        home=base / "home",
        files=gate_files,
        install_args=install_args,
    )
    prof_path = ctx.path / ".agent-flow" / "profiles" / f"{PROFILE_ID}.yaml"
    prof_path.parent.mkdir(parents=True, exist_ok=True)
    prof_path.write_text(_profile_yaml(gates), encoding="utf-8")

    sroot = harness.scope_root(home=ctx.home, state_root=ctx.state_root, binary=binary)
    started = harness.start_run(ctx, profile=PROFILE_ID, binary=binary)
    ws = Path(started.ws_path)

    spec_rel = ".agent-flow/spec.md"
    if (ws / spec_rel).is_file():
        harness.run_git(ws, "add", "-f", "--", spec_rel)
        harness.run_git(
            ws, "-c", "user.name=w", "-c", "user.email=w@e", "commit", "-q", "-m", "spec"
        )
    r1 = harness.run_af_env(
        ["continue", "--run", started.run_id],
        cwd=ctx.path,
        binary=binary,
        home=ctx.home,
        state_root=ctx.state_root,
    )
    assert r1.returncode == 0, r1.stdout + r1.stderr

    plan_file = base / "plan.json"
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
    r2 = harness.run_af_env(
        ["plan", "submit", str(plan_file), "--run", started.run_id],
        cwd=ctx.path,
        binary=binary,
        home=ctx.home,
        state_root=ctx.state_root,
    )
    assert r2.returncode == 0, r2.stdout + r2.stderr

    r3 = harness.run_af_env(
        ["continue", "--run", started.run_id],
        cwd=ctx.path,
        binary=binary,
        home=ctx.home,
        state_root=ctx.state_root,
    )
    assert r3.returncode == 0, r3.stdout + r3.stderr

    (ws / "work.txt").write_text("work\n", encoding="utf-8")
    harness.run_git(ws, "add", "-A", "-f", "--", "work.txt")
    harness.run_git(
        ws, "-c", "user.name=w", "-c", "user.email=w@e", "commit", "-q", "-m", "work"
    )
    head = harness.run_git(ws, "rev-parse", "HEAD").stdout.strip()

    recs = harness.ledger_records(ctx.common, started.run_id)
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
        "objective": "the work",
        "non_goals": [],
        "decisions": [],
        "open_decisions": [],
        "remaining_criteria": [],
        "blockers": [],
        "evidence_refs": [],
        "uncommitted_diff_digest": None,
    }
    scratch = ws / ".agent-flow-scratch"
    scratch.mkdir(exist_ok=True)
    (scratch / "handoff.json").write_text(json.dumps(handoff), encoding="utf-8")
    return ctx, sroot, started


def _assert_verify_ran_green(
    ctx: harness.RepoContext, run_id: str, rc: int, stdout: str, stderr: str
) -> dict:
    assert rc in (0, 2), f"unexpected continue rc={rc}: {stdout}\n{stderr}"
    receipt = _latest_verify_receipt(ctx, run_id)
    assert receipt["result"] == "green", f"expected green verify receipt, got {receipt}"
    return receipt


def _latest_verify_receipt(ctx: harness.RepoContext, run_id: str) -> dict:
    recs = harness.ledger_records(ctx.common, run_id)
    done = [
        r
        for r in recs
        if r["type"] == "evidence.verify" and r["payload"].get("result") != "incomplete"
    ]
    assert done, f"no completed evidence.verify in {[r['type'] for r in recs]}"
    seq = done[-1]["seq"]
    receipt_path = ctx.common / "agent-flow" / "runs" / run_id / "verify" / f"{seq}.json"
    return json.loads(receipt_path.read_text(encoding="utf-8"))


def _verify_run_dirs(ctx: harness.RepoContext, run_id: str) -> list[Path]:
    vroot = ctx.state_root / "verify"
    if not vroot.is_dir():
        return []
    return [p for p in vroot.glob(f"*/{run_id}") if p.exists()]


def _verify_job_dirs(ctx: harness.RepoContext, run_id: str) -> list[Path]:
    vroot = ctx.state_root / "verify"
    if not vroot.is_dir():
        return []
    return [p for p in vroot.glob(f"*/{run_id}/*") if p.is_dir() and not p.name.startswith(".tmp-")]


def _run_cache_dir(ctx: harness.RepoContext, run_id: str) -> Path:
    return ctx.common / "agent-flow" / "cache" / run_id


def _scope_receipt_files(ctx: harness.RepoContext, run_id: str) -> list[str]:
    sdir = ctx.common / "agent-flow" / "runs" / run_id / "scope"
    if not sdir.is_dir():
        return []
    return sorted(p.name for p in sdir.glob("*.json"))


def _find_json_in_verify(ctx: harness.RepoContext, run_id: str, filename: str) -> dict | None:
    vroot = ctx.state_root / "verify"
    if not vroot.is_dir():
        return None
    for p in vroot.glob(f"*/{run_id}/**/{filename}"):
        try:
            text = p.read_text(encoding="utf-8")
            if text.strip():
                return json.loads(text)
        except (OSError, json.JSONDecodeError):
            continue
    return None


def _leaf_names(sroot: Path, run_id: str) -> list[str]:
    scope_dir = sroot / f"run-{run_id}"
    if not scope_dir.is_dir():
        return []
    return sorted(p.name for p in scope_dir.iterdir() if p.is_dir())


def _write_slow_reviewers(directory: Path) -> dict[str, Path]:
    directory.mkdir(parents=True, exist_ok=True)
    script = (
        "#!/usr/bin/python3 -I\n"
        "import json, os, subprocess, sys, time\n"
        "if sys.argv[1:] == ['--version']:\n"
        "    print('k4-fixture-reviewer 1.0.0')\n"
        "    raise SystemExit(0)\n"
        "cg = ''\n"
        "for line in open('/proc/self/cgroup', encoding='utf-8'):\n"
        "    if line.startswith('0::'):\n"
        "        cg = line[3:].strip()\n"
        "orphan = subprocess.Popen(\n"
        "    ['/bin/sleep', '60'],\n"
        "    start_new_session=True,\n"
        "    stdin=subprocess.DEVNULL,\n"
        "    stdout=subprocess.DEVNULL,\n"
        "    stderr=subprocess.DEVNULL,\n"
        ")\n"
        "home = os.environ.get('HOME', '.')\n"
        "tmp = os.path.join(home, 'reviewer-info.tmp')\n"
        "dst = os.path.join(home, 'reviewer-info.json')\n"
        "with open(tmp, 'w', encoding='utf-8') as f:\n"
        "    json.dump({'pid': os.getpid(), 'orphan_pid': orphan.pid, 'cgroup': cg}, f)\n"
        "os.replace(tmp, dst)\n"
        "time.sleep(60)\n"
    )
    paths: dict[str, Path] = {}
    for name in ("claude", "codex"):
        exe = directory / name
        exe.write_text(script + f"# reviewer: {name}\n", encoding="utf-8")
        exe.chmod(0o755)
        paths[name] = exe
    return paths


# ---------------------------------------------------------------------------
# 1. test_gate_in_worker_leaf_stays
# ---------------------------------------------------------------------------
def test_gate_in_worker_leaf_stays(tmp_path: Path) -> None:
    af_bin = harness.default_af_bin()
    gate_py = (
        _junit_helper()
        + "cg = ''\n"
        + "for line in open('/proc/self/cgroup', encoding='utf-8'):\n"
        + "    if line.startswith('0::'):\n"
        + "        cg = line[3:].strip()\n"
        + "print('GATE_CGROUP=' + cg)\n"
        + "write_junit_pass()\n"
    )
    ctx, sroot, started = _setup_run_at_work(
        tmp_path,
        gates=[{"id": "cg", "command": ["python3", "gate.py"], "required": True, "timeout_s": 30}],
        gate_files={"gate.py": gate_py},
        binary=af_bin,
        subdir="inleaf",
    )
    seen_verify_leaves: list[str] = []
    worker_proc: subprocess.Popen[str] | None = None
    try:
        worker_script = tmp_path / "worker_inleaf.py"
        worker_out = tmp_path / "worker_out.json"
        worker_script.write_text(
            "import json, os, subprocess, sys\n"
            "res = subprocess.run(\n"
            "    [sys.argv[1], 'continue', '--run', sys.argv[2]],\n"
            "    cwd=sys.argv[3],\n"
            "    capture_output=True,\n"
            "    text=True,\n"
            ")\n"
            "cg = ''\n"
            "for line in open('/proc/self/cgroup', encoding='utf-8'):\n"
            "    if line.startswith('0::'):\n"
            "        cg = line[3:].strip()\n"
            "with open(sys.argv[4], 'w', encoding='utf-8') as f:\n"
            "    json.dump({'rc': res.returncode, 'stdout': res.stdout, 'stderr': res.stderr, 'worker_cg': cg}, f)\n",
            encoding="utf-8",
        )
        worker_proc = harness.popen_af_env(
            [
                "scope",
                "exec",
                "--run",
                started.run_id,
                "--role",
                "worker",
                "--attempt",
                "1",
                "--stdio",
                "pipe",
                "--",
                "python3",
                str(worker_script),
                str(af_bin),
                started.run_id,
                str(ctx.path),
                str(worker_out),
            ],
            cwd=ctx.path,
            binary=af_bin,
            home=ctx.home,
            state_root=ctx.state_root,
        )
        deadline = time.monotonic() + 30.0
        while worker_proc.poll() is None and time.monotonic() < deadline:
            for name in _leaf_names(sroot, started.run_id):
                if name.startswith(("verify-", "control-", "provision-")):
                    seen_verify_leaves.append(name)
            time.sleep(0.02)
        out, err = worker_proc.communicate(timeout=30)
        assert worker_proc.returncode == 0, f"scope exec failed: {out}\n{err}"
        info = json.loads(worker_out.read_text(encoding="utf-8"))
        receipt = _assert_verify_ran_green(
            ctx, started.run_id, info["rc"], info["stdout"], info["stderr"]
        )
        assert not seen_verify_leaves, f"unexpected leaves created from worker leaf: {seen_verify_leaves}"
        assert f"run-{started.run_id}/worker-1" in info["worker_cg"], info["worker_cg"]

        gate_stdout = receipt["gates"][0]["stdout"]
        cg_lines = [ln for ln in gate_stdout.splitlines() if ln.startswith("GATE_CGROUP=")]
        assert cg_lines, f"missing GATE_CGROUP in receipt stdout: {receipt}"
        gate_cg = cg_lines[-1].split("=", 1)[1]
        assert gate_cg == info["worker_cg"], (
            f"gate did not stay in worker leaf: gate={gate_cg!r}, worker={info['worker_cg']!r}"
        )
        assert gate_cg.endswith(f"/run-{started.run_id}/worker-1"), gate_cg
    finally:
        _kill_proc(worker_proc)
        harness.run_af_env(
            ["abort", "--run", started.run_id],
            cwd=ctx.path,
            binary=af_bin,
            home=ctx.home,
            state_root=ctx.state_root,
        )
        harness.cleanup_scope_root(sroot)


# ---------------------------------------------------------------------------
# 2. test_outside_continue_uses_verify_leaf
# ---------------------------------------------------------------------------
def test_outside_continue_uses_verify_leaf(tmp_path: Path) -> None:
    af_bin = harness.default_af_bin()
    gate_py = (
        _junit_helper()
        + "cg = ''\n"
        + "for line in open('/proc/self/cgroup', encoding='utf-8'):\n"
        + "    if line.startswith('0::'):\n"
        + "        cg = line[3:].strip()\n"
        + "print('GATE_CGROUP=' + cg)\n"
        + "write_junit_pass()\n"
    )
    ctx, sroot, started = _setup_run_at_work(
        tmp_path,
        gates=[{"id": "cg", "command": ["python3", "gate.py"], "required": True, "timeout_s": 30}],
        gate_files={"gate.py": gate_py},
        binary=af_bin,
        subdir="outside_verify",
    )
    try:
        res = harness.run_af_env(
            ["continue", "--run", started.run_id],
            cwd=ctx.path,
            binary=af_bin,
            home=ctx.home,
            state_root=ctx.state_root,
        )
        receipt = _assert_verify_ran_green(ctx, started.run_id, res.returncode, res.stdout, res.stderr)
        gate_stdout = receipt["gates"][0]["stdout"]
        cg_lines = [ln for ln in gate_stdout.splitlines() if ln.startswith("GATE_CGROUP=")]
        assert cg_lines, f"missing GATE_CGROUP in receipt stdout: {receipt}"
        gate_cg = cg_lines[-1].split("=", 1)[1]
        prefix = f"/run-{started.run_id}/verify-"
        assert prefix in gate_cg, f"outside gate must run in verify-<seq> leaf, got {gate_cg!r}"
        left = [n for n in _leaf_names(sroot, started.run_id) if n.startswith(("verify-", "control-"))]
        assert not left, f"leaves left behind after outside continue: {left}"
        assert not _scope_receipt_files(ctx, started.run_id), (
            f"receipts left behind after outside continue: {_scope_receipt_files(ctx, started.run_id)}"
        )
    finally:
        harness.run_af_env(
            ["abort", "--run", started.run_id],
            cwd=ctx.path,
            binary=af_bin,
            home=ctx.home,
            state_root=ctx.state_root,
        )
        harness.cleanup_scope_root(sroot)


# ---------------------------------------------------------------------------
# 3. test_cancel_kills_gate_orphans
# ---------------------------------------------------------------------------
def test_cancel_kills_gate_orphans(tmp_path: Path) -> None:
    af_bin = harness.default_af_bin()
    gate_py = (
        "import json, os, subprocess, time\n"
        "cg = ''\n"
        "for line in open('/proc/self/cgroup', encoding='utf-8'):\n"
        "    if line.startswith('0::'):\n"
        "        cg = line[3:].strip()\n"
        "orphan = subprocess.Popen(\n"
        "    ['/bin/sleep', '60'],\n"
        "    start_new_session=True,\n"
        "    stdin=subprocess.DEVNULL,\n"
        "    stdout=subprocess.DEVNULL,\n"
        "    stderr=subprocess.DEVNULL,\n"
        ")\n"
        "home = os.environ['HOME']\n"
        "tmp = os.path.join(home, 'gate-info.tmp')\n"
        "dst = os.path.join(home, 'gate-info.json')\n"
        "with open(tmp, 'w', encoding='utf-8') as f:\n"
        "    json.dump({'gate_pid': os.getpid(), 'orphan_pid': orphan.pid, 'cgroup': cg}, f)\n"
        "os.replace(tmp, dst)\n"
        "time.sleep(60)\n"
    )
    tracked_a: list[tuple[int, int | None]] = []
    ctx_a, sroot_a, started_a = _setup_run_at_work(
        tmp_path,
        gates=[{"id": "orphan", "command": ["python3", "gate.py"], "required": True, "timeout_s": 60}],
        gate_files={"gate.py": gate_py},
        binary=af_bin,
        subdir="orphan_outside",
    )
    cont_a: subprocess.Popen[str] | None = None
    try:
        cont_a = harness.popen_af_env(
            ["continue", "--run", started_a.run_id],
            cwd=ctx_a.path,
            binary=af_bin,
            home=ctx_a.home,
            state_root=ctx_a.state_root,
        )
        info_a: dict = {}

        def _got_info_a() -> tuple[bool, str]:
            found = _find_json_in_verify(ctx_a, started_a.run_id, "gate-info.json")
            if found is not None:
                info_a.update(found)
                return True, "ok"
            if cont_a.poll() is not None:
                return False, f"continue exited early rc={cont_a.returncode}"
            return False, "waiting for gate-info.json"

        harness.wait_until(_got_info_a, timeout_s=20.0)
        orphan_a = int(info_a["orphan_pid"])
        gate_a = int(info_a["gate_pid"])
        orphan_a_st = _pid_start_time(orphan_a)
        gate_a_st = _pid_start_time(gate_a)
        tracked_a.extend([(orphan_a, orphan_a_st), (gate_a, gate_a_st)])
        assert f"/run-{started_a.run_id}/verify-" in info_a["cgroup"], info_a

        os.kill(cont_a.pid, signal.SIGKILL)
        cont_a.wait(timeout=5)
        assert _pid_alive(orphan_a, orphan_a_st), "setsid orphan died before af abort"

        ab_a = _run_af(["abort", "--run", started_a.run_id], ctx=ctx_a, binary=af_bin)
        assert ab_a.returncode == 0, ab_a.stdout + ab_a.stderr
        ok_a, why_a = harness.p1a_members_dead([orphan_a, gate_a], sroot_a / f"run-{started_a.run_id}")
        assert ok_a, why_a
    finally:
        _kill_proc(cont_a)
        harness.run_af_env(
            ["abort", "--run", started_a.run_id],
            cwd=ctx_a.path,
            binary=af_bin,
            home=ctx_a.home,
            state_root=ctx_a.state_root,
        )
        for pid, st in tracked_a:
            _kill_pid_verified(pid, st)
        harness.cleanup_scope_root(sroot_a)

    # Case B: inside worker leaf
    tracked_b: list[tuple[int, int | None]] = []
    ctx_b, sroot_b, started_b = _setup_run_at_work(
        tmp_path,
        gates=[{"id": "orphan", "command": ["python3", "gate.py"], "required": True, "timeout_s": 60}],
        gate_files={"gate.py": gate_py},
        binary=af_bin,
        subdir="orphan_inleaf",
    )
    worker_b: subprocess.Popen[str] | None = None
    try:
        worker_script = tmp_path / "worker_orphan_b.py"
        worker_meta = tmp_path / "worker_orphan_b.json"
        worker_script.write_text(
            "import json, os, subprocess, sys, time\n"
            "p = subprocess.Popen([sys.argv[1], 'continue', '--run', sys.argv[2]], cwd=sys.argv[3])\n"
            "with open(sys.argv[4], 'w', encoding='utf-8') as f:\n"
            "    json.dump({'worker_pid': os.getpid(), 'cont_pid': p.pid}, f)\n"
            "time.sleep(60)\n",
            encoding="utf-8",
        )
        worker_b = harness.popen_af_env(
            [
                "scope",
                "exec",
                "--run",
                started_b.run_id,
                "--role",
                "worker",
                "--attempt",
                "1",
                "--stdio",
                "pipe",
                "--",
                "python3",
                str(worker_script),
                str(af_bin),
                started_b.run_id,
                str(ctx_b.path),
                str(worker_meta),
            ],
            cwd=ctx_b.path,
            binary=af_bin,
            home=ctx_b.home,
            state_root=ctx_b.state_root,
        )
        info_b: dict = {}

        def _got_info_b() -> tuple[bool, str]:
            found = _find_json_in_verify(ctx_b, started_b.run_id, "gate-info.json")
            if found is not None and worker_meta.is_file():
                info_b.update(found)
                return True, "ok"
            if worker_b.poll() is not None:
                return False, f"worker exited early rc={worker_b.returncode}"
            return False, "waiting for in-leaf gate-info.json"

        harness.wait_until(_got_info_b, timeout_s=20.0)
        wmeta = json.loads(worker_meta.read_text(encoding="utf-8"))
        cont_b_pid = int(wmeta["cont_pid"])
        orphan_b = int(info_b["orphan_pid"])
        gate_b = int(info_b["gate_pid"])
        worker_b_pid = int(wmeta["worker_pid"])
        orphan_b_st = _pid_start_time(orphan_b)
        tracked_b.extend(
            [
                (orphan_b, orphan_b_st),
                (gate_b, _pid_start_time(gate_b)),
                (cont_b_pid, _pid_start_time(cont_b_pid)),
                (worker_b_pid, _pid_start_time(worker_b_pid)),
            ]
        )
        assert info_b["cgroup"].endswith(f"/run-{started_b.run_id}/worker-1"), info_b

        cont_b_st = tracked_b[-2][1]
        assert cont_b_st is not None, "could not read cont_b start_time"
        _kill_pid_verified(cont_b_pid, cont_b_st)
        harness.wait_until(lambda: (not _pid_alive(cont_b_pid, cont_b_st), "cont_b still alive"), timeout_s=5.0)
        assert _pid_alive(orphan_b, orphan_b_st), "in-leaf setsid orphan died before af abort"

        ab_b = _run_af(["abort", "--run", started_b.run_id], ctx=ctx_b, binary=af_bin)
        assert ab_b.returncode == 0, ab_b.stdout + ab_b.stderr
        ok_b, why_b = harness.p1a_members_dead([orphan_b, gate_b], sroot_b / f"run-{started_b.run_id}")
        assert ok_b, why_b
    finally:
        _kill_proc(worker_b)
        harness.run_af_env(
            ["abort", "--run", started_b.run_id],
            cwd=ctx_b.path,
            binary=af_bin,
            home=ctx_b.home,
            state_root=ctx_b.state_root,
        )
        for pid, st in tracked_b:
            _kill_pid_verified(pid, st)
        harness.cleanup_scope_root(sroot_b)


# ---------------------------------------------------------------------------
# 4. test_sigterm_during_verify_ends_gate
# ---------------------------------------------------------------------------
def test_sigterm_during_verify_ends_gate(tmp_path: Path) -> None:
    af_bin = harness.default_af_bin()
    gate_py = (
        "import json, os, subprocess, time\n"
        "orphan = subprocess.Popen(\n"
        "    ['/bin/sleep', '60'],\n"
        "    start_new_session=True,\n"
        "    stdin=subprocess.DEVNULL,\n"
        "    stdout=subprocess.DEVNULL,\n"
        "    stderr=subprocess.DEVNULL,\n"
        ")\n"
        "home = os.environ['HOME']\n"
        "tmp = os.path.join(home, 'gate-info.tmp')\n"
        "dst = os.path.join(home, 'gate-info.json')\n"
        "with open(tmp, 'w', encoding='utf-8') as f:\n"
        "    json.dump({'gate_pid': os.getpid(), 'orphan_pid': orphan.pid}, f)\n"
        "os.replace(tmp, dst)\n"
        "time.sleep(60)\n"
    )
    ctx, sroot, started = _setup_run_at_work(
        tmp_path,
        gates=[{"id": "slow", "command": ["python3", "gate.py"], "required": True, "timeout_s": 60}],
        gate_files={"gate.py": gate_py},
        binary=af_bin,
        subdir="sigterm_verify",
    )
    cont: subprocess.Popen[str] | None = None
    tracked: list[tuple[int, int | None]] = []
    try:
        cont = harness.popen_af_env(
            ["continue", "--run", started.run_id],
            cwd=ctx.path,
            binary=af_bin,
            home=ctx.home,
            state_root=ctx.state_root,
        )
        info: dict = {}

        def _running() -> tuple[bool, str]:
            found = _find_json_in_verify(ctx, started.run_id, "gate-info.json")
            if found is not None:
                info.update(found)
                return True, "ok"
            if cont.poll() is not None:
                return False, f"continue exited early rc={cont.returncode}"
            return False, "waiting for gate"

        harness.wait_until(_running, timeout_s=20.0)
        gate_pid = int(info["gate_pid"])
        orphan_pid = int(info["orphan_pid"])
        gate_st = _pid_start_time(gate_pid)
        orphan_st = _pid_start_time(orphan_pid)
        tracked.extend([(gate_pid, gate_st), (orphan_pid, orphan_st)])
        vleaves_before = [n for n in _leaf_names(sroot, started.run_id) if n.startswith("verify-")]
        assert vleaves_before, f"expected verify-* leaf before SIGTERM, got {_leaf_names(sroot, started.run_id)}"
        recs_before_sigterm = len(harness.ledger_records(ctx.common, started.run_id))

        t0 = time.monotonic()
        os.kill(cont.pid, signal.SIGTERM)

        def _ended() -> tuple[bool, str]:
            leaves = _leaf_names(sroot, started.run_id)
            bad_leaves = [n for n in leaves if n.startswith(("verify-", "control-"))]
            if bad_leaves:
                return False, f"verify/control leaves still present: {bad_leaves}"
            if _pid_alive(gate_pid, gate_st) or _pid_alive(orphan_pid, orphan_st):
                return False, "gate or orphan still alive"
            if cont.poll() is None:
                return False, "af continue still running"
            return True, "ok"

        harness.wait_until(_ended, timeout_s=2.0, interval_s=0.02)
        elapsed = time.monotonic() - t0
        assert elapsed <= 2.0, f"took {elapsed:.2f}s > 2s"
        assert cont.returncode == 130, f"expected exit 130 on SIGTERM, got {cont.returncode}"
        # Control & verify receipts must be cleaned up and zero post-interrupt ledger records written.
        assert not _scope_receipt_files(ctx, started.run_id), (
            f"receipts left behind after SIGTERM: {_scope_receipt_files(ctx, started.run_id)}"
        )
        recs_after = harness.ledger_records(ctx.common, started.run_id)
        assert len(recs_after) == recs_before_sigterm, (
            f"unexpected post-interrupt ledger records: {[r['type'] for r in recs_after[recs_before_sigterm:]]}"
        )
        completed_verify = [
            r
            for r in recs_after
            if r["type"] == "evidence.verify" and r["payload"].get("result") != "incomplete"
        ]
        assert not completed_verify, f"SIGTERM must not record verify results: {completed_verify}"
    finally:
        _kill_proc(cont)
        harness.run_af_env(
            ["abort", "--run", started.run_id],
            cwd=ctx.path,
            binary=af_bin,
            home=ctx.home,
            state_root=ctx.state_root,
        )
        for pid, st in tracked:
            _kill_pid_verified(pid, st)
        harness.cleanup_scope_root(sroot)


# ---------------------------------------------------------------------------
# 5. test_outside_gate_refused_after_abort
# ---------------------------------------------------------------------------
def _wait_fault_count(log_path: Path, point: str, count: int, timeout: float = 20.0) -> None:
    def _seen() -> tuple[bool, str]:
        if not log_path.exists():
            return False, f"fault log {log_path} not created yet"
        n = sum(
            1
            for line in log_path.read_text(encoding="utf-8").splitlines()
            if line.split()[:1] == [point]
        )
        return n >= count, f"saw {n}/{count} occurrences of {point} in {log_path}"

    harness.wait_until(_seen, timeout_s=timeout, interval_s=0.02)


def _run_step6_recheck_case(
    tmp_path: Path, *, disable_spec: str, subdir: str
) -> tuple[int, str, bool, int]:
    seam_bin = harness.seam_af_bin()
    gate_py = (
        "import json, os, time\n"
        "home = os.environ['HOME']\n"
        "tmp = os.path.join(home, 'gate-ran.tmp')\n"
        "dst = os.path.join(home, 'gate-ran.json')\n"
        "with open(tmp, 'w', encoding='utf-8') as f:\n"
        "    json.dump({'ran': True, 'pid': os.getpid()}, f)\n"
        "os.replace(tmp, dst)\n"
        "time.sleep(30)\n"
    )
    ctx, sroot, started = _setup_run_at_work(
        tmp_path,
        gates=[{"id": "check", "command": ["python3", "gate.py"], "required": True, "timeout_s": 30}],
        gate_files={"gate.py": gate_py},
        binary=seam_bin,
        subdir=subdir,
    )
    cont_log = tmp_path / subdir / "cont.fault.log"
    abort_log = tmp_path / subdir / "abort.fault.log"
    cont_proc: subprocess.Popen[str] | None = None
    abort_proc: subprocess.Popen[str] | None = None
    try:
        # Hang at Step 5 (`scope.joined`, AFTER Step 2 passed, BEFORE Step 6 re-check!).
        # Invocation 1 is the python toolchain probe (`python -I -c pass`), so resume it once
        # and trap Invocation 2 (`gate.py` itself!) strictly at `scope.joined`.
        cont_proc = harness.popen_af_env(
            ["continue", "--run", started.run_id],
            cwd=ctx.path,
            binary=seam_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env={
                "AF_TEST_DISABLE": disable_spec,
                "AF_TEST_FAULT": "scope.joined:hang",
                "AF_TEST_FAULT_LOG": str(cont_log),
            },
        )
        _wait_fault_count(cont_log, "scope.joined", 1, timeout=20.0)
        _wait_stopped(cont_proc.pid)
        os.kill(cont_proc.pid, signal.SIGCONT)

        _wait_fault_count(cont_log, "scope.joined", 2, timeout=20.0)
        _wait_stopped(cont_proc.pid)

        abort_proc = harness.popen_af_env(
            ["abort", "--run", started.run_id],
            cwd=ctx.path,
            binary=seam_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env={
                "AF_TEST_DISABLE": "guard,timer",
                "AF_TEST_FAULT": "abort.intent_written:hang",
                "AF_TEST_FAULT_LOG": str(abort_log),
            },
        )
        harness.wait_fault(abort_log, "abort.intent_written", timeout=15.0)
        _wait_stopped(abort_proc.pid)

        os.kill(cont_proc.pid, signal.SIGCONT)
        if "gate_recheck" in disable_spec:
            harness.wait_until(
                lambda: (
                    _find_json_in_verify(ctx, started.run_id, "gate-ran.json") is not None,
                    "waiting for gate.py to execute and write gate-ran.json with gate_recheck disabled",
                ),
                timeout_s=15.0,
            )
            gate_ran = True
            os.kill(abort_proc.pid, signal.SIGCONT)
            ab_out, ab_err = abort_proc.communicate(timeout=20)
            assert abort_proc.returncode == 0, f"abort failed: {ab_out}\n{ab_err}"
            _, cont_err = cont_proc.communicate(timeout=20)
        else:
            _, cont_err = cont_proc.communicate(timeout=20)
            gate_ran = _find_json_in_verify(ctx, started.run_id, "gate-ran.json") is not None
            os.kill(abort_proc.pid, signal.SIGCONT)
            ab_out, ab_err = abort_proc.communicate(timeout=20)
            assert abort_proc.returncode == 0, f"abort failed: {ab_out}\n{ab_err}"
        admitted_count = sum(
            1
            for line in cont_log.read_text(encoding="utf-8").splitlines()
            if line.split()[:1] == ["verify.leaf_admitted"]
        )
        return cont_proc.returncode, cont_err, gate_ran, admitted_count
    finally:
        _kill_proc(cont_proc)
        _kill_proc(abort_proc)
        harness.run_af_env(
            ["abort", "--run", started.run_id],
            cwd=ctx.path,
            binary=seam_bin,
            home=ctx.home,
            state_root=ctx.state_root,
        )
        harness.cleanup_scope_root(sroot)


def test_outside_gate_refused_after_abort(tmp_path: Path) -> None:
    # Part A: M0.md verify.provisioned:hang + full `af abort` with AF_TEST_DISABLE=control_leaf.
    seam_bin = harness.seam_af_bin()
    gate_py = (
        "import json, os\n"
        "with open(os.path.join(os.environ['HOME'], 'gate-ran.json'), 'w', encoding='utf-8') as f:\n"
        "    json.dump({'ran': True}, f)\n"
    )
    ctx_p, sroot_p, started_p = _setup_run_at_work(
        tmp_path,
        gates=[{"id": "check", "command": ["python3", "gate.py"], "required": True, "timeout_s": 30}],
        gate_files={"gate.py": gate_py},
        binary=seam_bin,
        subdir="recheck_provisioned",
    )
    plog = tmp_path / "recheck_provisioned" / "cont.fault.log"
    pproc: subprocess.Popen[str] | None = None
    try:
        pproc = harness.popen_af_env(
            ["continue", "--run", started_p.run_id],
            cwd=ctx_p.path,
            binary=seam_bin,
            home=ctx_p.home,
            state_root=ctx_p.state_root,
            env={
                "AF_TEST_DISABLE": "control_leaf",
                "AF_TEST_FAULT": "verify.provisioned:hang",
                "AF_TEST_FAULT_LOG": str(plog),
            },
        )
        harness.wait_fault(plog, "verify.provisioned", timeout=20.0)
        _wait_stopped(pproc.pid)
        ab = harness.run_af_env(
            ["abort", "--run", started_p.run_id],
            cwd=ctx_p.path,
            binary=seam_bin,
            home=ctx_p.home,
            state_root=ctx_p.state_root,
        )
        assert ab.returncode == 0, ab.stdout + ab.stderr
        os.kill(pproc.pid, signal.SIGCONT)
        _, perr = pproc.communicate(timeout=20)
        assert pproc.returncode == 2, f"expected exit 2 after abort at verify.provisioned, got {pproc.returncode}: {perr!r}"
        assert "run_not_live" in perr, perr
        assert _find_json_in_verify(ctx_p, started_p.run_id, "gate-ran.json") is None
    finally:
        _kill_proc(pproc)
        harness.run_af_env(
            ["abort", "--run", started_p.run_id],
            cwd=ctx_p.path,
            binary=seam_bin,
            home=ctx_p.home,
            state_root=ctx_p.state_root,
        )
        harness.cleanup_scope_root(sroot_p)

    # Part B: Strict Step 6 isolation on `gate.py` itself (`scope.joined:hang` #2), toggling ONLY `gate_recheck`
    # (`control_leaf,sup_watch` vs `control_leaf,sup_watch,gate_recheck`).
    rc_on, err_on, ran_on, adm_on = _run_step6_recheck_case(
        tmp_path, disable_spec="control_leaf,sup_watch", subdir="recheck_step6_on"
    )
    assert not ran_on, "gate.py must NOT execute when Step 6 gate_recheck is enabled"
    assert adm_on == 1, f"expected only probe admitted (1), not gate.py; got {adm_on}"
    assert rc_on == 2, f"expected exit 2 (run_not_live), got {rc_on}; stderr={err_on!r}"
    assert "became non-live before admitting" in err_on, err_on

    _, err_off, ran_off, adm_off = _run_step6_recheck_case(
        tmp_path, disable_spec="control_leaf,sup_watch,gate_recheck", subdir="recheck_step6_off"
    )
    assert ran_off, "expected gate.py to actually execute and write gate-ran.json when Step 6 gate_recheck is disabled"
    assert adm_off == 2, f"expected both probe and gate.py admitted (2); got {adm_off}"
    assert "became non-live before admitting" not in err_off, err_off

# ---------------------------------------------------------------------------
# 6. test_reviewer_cancel
# ---------------------------------------------------------------------------
def test_reviewer_cancel(tmp_path: Path) -> None:
    af_bin = harness.default_af_bin()
    reviewers = _write_slow_reviewers(tmp_path / "reviewers")
    gate_py = _junit_helper() + "write_junit_pass()\n"
    ctx, sroot, started = _setup_run_at_work(
        tmp_path,
        gates=[{"id": "ok", "command": ["python3", "gate.py"], "required": True, "timeout_s": 30}],
        gate_files={"gate.py": gate_py},
        binary=af_bin,
        install_args=(
            "--ci",
            "--toolchain",
            f"claude={reviewers['claude']}",
            "--toolchain",
            f"codex={reviewers['codex']}",
        ),
        subdir="reviewer_cancel",
    )
    cont: subprocess.Popen[str] | None = None
    tracked: list[tuple[int, int | None]] = []
    try:
        cont = harness.popen_af_env(
            ["continue", "--run", started.run_id],
            cwd=ctx.path,
            binary=af_bin,
            home=ctx.home,
            state_root=ctx.state_root,
        )
        rinfo: dict = {}

        def _reviewer_started() -> tuple[bool, str]:
            found = _find_json_in_verify(ctx, started.run_id, "reviewer-info.json")
            if found is not None:
                rinfo.update(found)
                return True, "ok"
            if cont.poll() is not None:
                out, err = cont.communicate()
                return False, f"continue exited before reviewer started: rc={cont.returncode} out={out} err={err}"
            return False, "waiting for reviewer-info.json"

        harness.wait_until(_reviewer_started, timeout_s=25.0)
        rpid = int(rinfo["pid"])
        rorphan = int(rinfo["orphan_pid"])
        tracked.extend([(rpid, _pid_start_time(rpid)), (rorphan, _pid_start_time(rorphan))])
        assert f"/run-{started.run_id}/review-" in rinfo["cgroup"], (
            f"outside reviewer must run in review-* leaf, got {rinfo}"
        )

        ab = harness.run_af_env(
            ["abort", "--run", started.run_id],
            cwd=ctx.path,
            binary=af_bin,
            home=ctx.home,
            state_root=ctx.state_root,
        )
        assert ab.returncode == 0, ab.stdout + ab.stderr
        ok_dead, why = harness.p1a_members_dead([rpid, rorphan, cont.pid], sroot / f"run-{started.run_id}")
        assert ok_dead, why
    finally:
        _kill_proc(cont)
        harness.run_af_env(
            ["abort", "--run", started.run_id],
            cwd=ctx.path,
            binary=af_bin,
            home=ctx.home,
            state_root=ctx.state_root,
        )
        for pid, st in tracked:
            _kill_pid_verified(pid, st)
        harness.cleanup_scope_root(sroot)


# ---------------------------------------------------------------------------
# 7. test_sweep_kills_before_delete
# ---------------------------------------------------------------------------
def test_sweep_kills_before_delete(tmp_path: Path) -> None:
    af_bin = harness.default_af_bin()
    gate_py = (
        "import json, os, subprocess, time\n"
        "orphan = subprocess.Popen(\n"
        "    ['/bin/sleep', '60'],\n"
        "    cwd=os.getcwd(),\n"
        "    start_new_session=True,\n"
        "    stdin=subprocess.DEVNULL,\n"
        "    stdout=subprocess.DEVNULL,\n"
        "    stderr=subprocess.DEVNULL,\n"
        ")\n"
        "home = os.environ['HOME']\n"
        "tmp = os.path.join(home, 'sweep-orphan.tmp')\n"
        "dst = os.path.join(home, 'sweep-orphan.json')\n"
        "with open(tmp, 'w', encoding='utf-8') as f:\n"
        "    json.dump({'gate_pid': os.getpid(), 'orphan_pid': orphan.pid, 'cwd': os.getcwd()}, f)\n"
        "os.replace(tmp, dst)\n"
        "time.sleep(60)\n"
    )
    ctx, sroot, started = _setup_run_at_work(
        tmp_path,
        gates=[{"id": "slow", "command": ["python3", "gate.py"], "required": True, "timeout_s": 60}],
        gate_files={"gate.py": gate_py},
        binary=af_bin,
        subdir="sweep_kills",
    )
    cont1: subprocess.Popen[str] | None = None
    tracked: list[tuple[int, int | None]] = []
    try:
        cont1 = harness.popen_af_env(
            ["continue", "--run", started.run_id],
            cwd=ctx.path,
            binary=af_bin,
            home=ctx.home,
            state_root=ctx.state_root,
        )
        info: dict = {}

        def _spawned() -> tuple[bool, str]:
            found = _find_json_in_verify(ctx, started.run_id, "sweep-orphan.json")
            if found is not None:
                info.update(found)
                return True, "ok"
            if cont1.poll() is not None:
                return False, f"cont1 exited early rc={cont1.returncode}"
            return False, "waiting for sweep-orphan.json"

        harness.wait_until(_spawned, timeout_s=20.0)
        orphan_pid = int(info["orphan_pid"])
        gate_pid = int(info["gate_pid"])
        orphan_st = _pid_start_time(orphan_pid)
        tracked.extend([(orphan_pid, orphan_st), (gate_pid, _pid_start_time(gate_pid))])
        abandoned_checkout = Path(info["cwd"])
        abandoned_job_dirs = _verify_job_dirs(ctx, started.run_id)
        assert abandoned_checkout.is_dir(), f"expected checkout {abandoned_checkout}"
        assert abandoned_job_dirs, "expected abandoned verify job dir before kill"

        os.kill(cont1.pid, signal.SIGKILL)
        cont1.wait(timeout=5)
        assert _pid_alive(orphan_pid, orphan_st), "orphan should still be alive after owner SIGKILL"
        # Confirm orphan's /proc/<pid>/cwd points inside the abandoned checkout directory.
        assert Path(f"/proc/{orphan_pid}/cwd").resolve() == abandoned_checkout.resolve()

        ws = Path(started.ws_path)
        fast_gate = _junit_helper() + "write_junit_pass()\n"
        (ws / "gate.py").write_text(fast_gate, encoding="utf-8")
        harness.run_git(ws, "add", "gate.py")
        harness.run_git(
            ws, "-c", "user.name=w", "-c", "user.email=w@e", "commit", "-q", "-m", "fast gate"
        )
        head = harness.run_git(ws, "rev-parse", "HEAD").stdout.strip()
        handoff_path = ws / ".agent-flow-scratch" / "handoff.json"
        hdoc = json.loads(handoff_path.read_text(encoding="utf-8"))
        hdoc["binding"]["sha"] = head
        handoff_path.write_text(json.dumps(hdoc), encoding="utf-8")

        cont2 = _run_af(["continue", "--run", started.run_id], ctx=ctx, binary=af_bin)
        _assert_verify_ran_green(ctx, started.run_id, cont2.returncode, cont2.stdout, cont2.stderr)
        assert not _pid_alive(orphan_pid, orphan_st), (
            f"verify::sweep deleted abandoned dir without killing its verify leaf first; orphan {orphan_pid} still alive"
        )
        # Confirm the abandoned checkout/job dir was actually swept after leaf kill!
        assert not abandoned_checkout.exists(), f"abandoned checkout still exists: {abandoned_checkout}"
        for old_dir in abandoned_job_dirs:
            assert not old_dir.exists(), f"abandoned verify job dir not removed: {old_dir}"
    finally:
        _kill_proc(cont1)
        harness.run_af_env(
            ["abort", "--run", started.run_id],
            cwd=ctx.path,
            binary=af_bin,
            home=ctx.home,
            state_root=ctx.state_root,
        )
        for pid, st in tracked:
            _kill_pid_verified(pid, st)
        harness.cleanup_scope_root(sroot)


# ---------------------------------------------------------------------------
# 8. test_outside_continue_joins_control_leaf
# ---------------------------------------------------------------------------
def test_outside_continue_joins_control_leaf(tmp_path: Path) -> None:
    seam_bin = harness.seam_af_bin()
    gate_py = _junit_helper() + "write_junit_pass()\n"
    ctx, sroot, started = _setup_run_at_work(
        tmp_path,
        gates=[{"id": "ok", "command": ["python3", "gate.py"], "required": True, "timeout_s": 30}],
        gate_files={"gate.py": gate_py},
        binary=seam_bin,
        subdir="joins_control",
    )
    fault_log = tmp_path / "joins_control" / "fault.log"
    cont: subprocess.Popen[str] | None = None
    try:
        cont = harness.popen_af_env(
            ["continue", "--run", started.run_id],
            cwd=ctx.path,
            binary=seam_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env=harness.inherited_test_env(
                {
                    "AF_TEST_FAULT": "verify.joined:hang,verify.provisioned:hang",
                    "AF_TEST_FAULT_LOG": str(fault_log),
                }
            ),
        )
        joined_hit = harness.wait_fault(fault_log, "verify.joined", timeout=20.0)
        _wait_stopped(cont.pid)
        joined_wall_ns = time.time_ns()
        control_leaf = sroot / f"run-{started.run_id}" / f"control-{cont.pid}"
        assert control_leaf.is_dir(), f"control leaf {control_leaf} not created"
        assert cont.pid in _cgroup_procs(control_leaf), (
            f"pid {cont.pid} not in {control_leaf}/cgroup.procs: {_cgroup_procs(control_leaf)}"
        )
        assert not _verify_job_dirs(ctx, started.run_id), (
            f"verify dir created BEFORE verify.joined: {_verify_job_dirs(ctx, started.run_id)}"
        )
        run_verify_roots = list((ctx.state_root / "verify").glob(f"*/{started.run_id}"))
        assert not run_verify_roots, (
            f"run verify root (or .tmp-*) created BEFORE verify.joined: {run_verify_roots}"
        )
        assert not _run_cache_dir(ctx, started.run_id).exists(), (
            "run cache dir created BEFORE verify.joined"
        )

        os.kill(cont.pid, signal.SIGCONT)
        prov_hit = harness.wait_fault(fault_log, "verify.provisioned", timeout=20.0)
        _wait_stopped(cont.pid)
        assert cont.pid in _cgroup_procs(control_leaf), (
            f"pid {cont.pid} left control leaf during provision"
        )
        vdirs = _verify_job_dirs(ctx, started.run_id)
        assert vdirs, "expected verify job dir to exist at verify.provisioned"
        # Compare wall-clock creation time of the verify dir against verify.joined barrier.
        dir_ctime_ns = max(d.stat().st_ctime_ns for d in vdirs)
        assert dir_ctime_ns >= joined_wall_ns - 50_000_000, (
            f"verify dir ctime {dir_ctime_ns} predates verify.joined {joined_wall_ns}"
        )
        unlocked_hit = harness.wait_fault(fault_log, "verify.unlocked", timeout=5.0)
        assert joined_hit.monotonic_ns <= unlocked_hit.monotonic_ns <= prov_hit.monotonic_ns

        os.kill(cont.pid, signal.SIGCONT)
        out, err = cont.communicate(timeout=20)
        _assert_verify_ran_green(ctx, started.run_id, cont.returncode, out, err)
        admitted_hit = harness.wait_fault(fault_log, "verify.leaf_admitted", timeout=5.0)
        assert prov_hit.monotonic_ns <= admitted_hit.monotonic_ns
        assert not control_leaf.exists(), f"control leaf {control_leaf} left behind after exit"
        assert not _scope_receipt_files(ctx, started.run_id), (
            f"receipts left behind after exit: {_scope_receipt_files(ctx, started.run_id)}"
        )
    finally:
        _kill_proc(cont)
        harness.run_af_env(
            ["abort", "--run", started.run_id],
            cwd=ctx.path,
            binary=seam_bin,
            home=ctx.home,
            state_root=ctx.state_root,
        )
        harness.cleanup_scope_root(sroot)


# ---------------------------------------------------------------------------
# 9. test_cancel_kills_outside_continue_without_wake (X27)
# ---------------------------------------------------------------------------
def test_cancel_kills_outside_continue_without_wake(tmp_path: Path) -> None:
    seam_bin = harness.seam_af_bin()
    gate_py = _junit_helper() + "write_junit_pass()\n"
    ctx, sroot, started = _setup_run_at_work(
        tmp_path,
        gates=[{"id": "ok", "command": ["python3", "gate.py"], "required": True, "timeout_s": 30}],
        gate_files={"gate.py": gate_py},
        binary=seam_bin,
        subdir="x27_kill_stopped",
    )
    fault_log = tmp_path / "x27_kill_stopped" / "fault.log"
    cont: subprocess.Popen[str] | None = None
    try:
        cont = harness.popen_af_env(
            ["continue", "--run", started.run_id],
            cwd=ctx.path,
            binary=seam_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env=harness.inherited_test_env(
                {
                    "AF_TEST_FAULT": "verify.provisioned:hang",
                    "AF_TEST_FAULT_LOG": str(fault_log),
                }
            ),
        )
        harness.wait_fault(fault_log, "verify.provisioned", timeout=20.0)
        _wait_stopped(cont.pid)

        t0 = time.monotonic()
        ab = harness.run_af_env(
            ["abort", "--run", started.run_id],
            cwd=ctx.path,
            binary=seam_bin,
            home=ctx.home,
            state_root=ctx.state_root,
        )
        assert ab.returncode == 0, ab.stdout + ab.stderr

        cont.wait(timeout=10)
        scope_dir = sroot / f"run-{started.run_id}"
        ok1a, why1a = harness.p1a_members_dead([cont.pid], scope_dir)
        assert ok1a, why1a
        ok1b, why1b = harness.p1b_scope_and_cwd_clear(sroot, started.run_id, started.ws_path)
        assert ok1b, why1b
        ok2, why2 = harness.p2_no_residue(
            ctx.common,
            ctx.state_root,
            started.run_id,
            leader=ctx.path,
        )
        assert ok2, why2
        ok3, why3 = harness.p3_ledger_aborted(
            seam_bin,
            ctx.path,
            ctx.common,
            started.run_id,
            state_root=ctx.state_root,
            home=ctx.home,
        )
        assert ok3, why3
        elapsed = time.monotonic() - t0
        assert elapsed <= 30.0, f"cancel-without-wake end-to-end took {elapsed:.2f}s (> 30s)"
    finally:
        _kill_proc(cont)
        harness.run_af_env(
            ["abort", "--run", started.run_id],
            cwd=ctx.path,
            binary=seam_bin,
            home=ctx.home,
            state_root=ctx.state_root,
        )
        harness.cleanup_scope_root(sroot)


# ---------------------------------------------------------------------------
# 10. test_no_residue_recreated_after_cancel
# ---------------------------------------------------------------------------
def test_no_residue_recreated_after_cancel(tmp_path: Path) -> None:
    seam_bin = harness.seam_af_bin()
    gate_py = _junit_helper() + "write_junit_pass()\n"
    ctx, sroot, started = _setup_run_at_work(
        tmp_path,
        gates=[{"id": "ok", "command": ["python3", "gate.py"], "required": True, "timeout_s": 30}],
        gate_files={"gate.py": gate_py},
        binary=seam_bin,
        subdir="no_residue_recreate",
    )
    fault_log = tmp_path / "no_residue_recreate" / "fault.log"
    cont: subprocess.Popen[str] | None = None
    try:
        cont = harness.popen_af_env(
            ["continue", "--run", started.run_id],
            cwd=ctx.path,
            binary=seam_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env=harness.inherited_test_env(
                {
                    "AF_TEST_FAULT": "verify.unlocked:hang",
                    "AF_TEST_FAULT_LOG": str(fault_log),
                }
            ),
        )
        harness.wait_fault(fault_log, "verify.unlocked", timeout=20.0)
        _wait_stopped(cont.pid)
        assert not _verify_job_dirs(ctx, started.run_id), "verify dir must not exist at verify.unlocked"
        assert not _run_cache_dir(ctx, started.run_id).exists(), "cache dir must not exist at verify.unlocked"

        ab = harness.run_af_env(
            ["abort", "--run", started.run_id],
            cwd=ctx.path,
            binary=seam_bin,
            home=ctx.home,
            state_root=ctx.state_root,
        )
        assert ab.returncode == 0, ab.stdout + ab.stderr
        scope_dir = sroot / f"run-{started.run_id}"
        ok1b, why1b = harness.p1b_scope_and_cwd_clear(sroot, started.run_id, started.ws_path)
        assert ok1b, why1b
        ok2, why2 = harness.p2_no_residue(
            ctx.common, ctx.state_root, started.run_id, leader=ctx.path
        )
        assert ok2, why2
        ok3, why3 = harness.p3_ledger_aborted(
            seam_bin,
            ctx.path,
            ctx.common,
            started.run_id,
            state_root=ctx.state_root,
            home=ctx.home,
        )
        assert ok3, why3

        # Send SIGCONT (no-op if control leaf killed it; wakes it if AF_TEST_DISABLE=control_leaf).
        try:
            os.kill(cont.pid, signal.SIGCONT)
        except ProcessLookupError:
            pass

        # M0.md §4 K4: observe full 60-second window (checks every 0.5s; fails fast on mutation).
        deadline = time.monotonic() + 60.0
        while time.monotonic() < deadline:
            assert not _verify_run_dirs(ctx, started.run_id), (
                f"verify dir reappeared after cancel: {_verify_run_dirs(ctx, started.run_id)}"
            )
            assert not _run_cache_dir(ctx, started.run_id).exists(), (
                "run cache dir reappeared after cancel"
            )
            assert not scope_dir.exists(), f"scope dir reappeared after cancel: {scope_dir}"
            time.sleep(0.5)
        assert not _pid_alive(cont.pid), "stopped outside continue survived abort"
    finally:
        _kill_proc(cont)
        harness.run_af_env(
            ["abort", "--run", started.run_id],
            cwd=ctx.path,
            binary=seam_bin,
            home=ctx.home,
            state_root=ctx.state_root,
        )
        harness.cleanup_scope_root(sroot)


# ---------------------------------------------------------------------------
# 11. test_control_af_rechecks_after_join_and_does_not_promote
# ---------------------------------------------------------------------------
def test_control_af_rechecks_after_join_and_does_not_promote(tmp_path: Path) -> None:
    seam_bin = harness.seam_af_bin()
    gate_py = _junit_helper() + "write_junit_pass()\n"
    ctx, sroot, started = _setup_run_at_work(
        tmp_path,
        gates=[{"id": "ok", "command": ["python3", "gate.py"], "required": True, "timeout_s": 30}],
        gate_files={"gate.py": gate_py},
        binary=seam_bin,
        subdir="recheck_no_promote",
    )
    cont_log = tmp_path / "recheck_no_promote" / "cont.fault.log"
    abort_log = tmp_path / "recheck_no_promote" / "abort.fault.log"
    cont: subprocess.Popen[str] | None = None
    ab_proc: subprocess.Popen[str] | None = None
    try:
        cont = harness.popen_af_env(
            ["continue", "--run", started.run_id],
            cwd=ctx.path,
            binary=seam_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env={
                "AF_TEST_FAULT": "control.checked:hang",
                "AF_TEST_FAULT_LOG": str(cont_log),
            },
        )
        harness.wait_fault(cont_log, "control.checked", timeout=20.0)
        _wait_stopped(cont.pid)

        ab_proc = harness.popen_af_env(
            ["abort", "--run", started.run_id],
            cwd=ctx.path,
            binary=seam_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env={
                "AF_TEST_FAULT": "abort.intent_written:hang",
                "AF_TEST_FAULT_LOG": str(abort_log),
                "AF_TEST_DISABLE": "guard,timer",
            },
        )
        harness.wait_fault(abort_log, "abort.intent_written", timeout=15.0)
        _wait_stopped(ab_proc.pid)

        os.kill(cont.pid, signal.SIGCONT)
        _, cont_err = cont.communicate(timeout=20)
        assert cont.returncode == 2, (
            f"expected exit 2 after post-join recheck, got {cont.returncode}; stderr={cont_err!r}"
        )
        assert "run_not_live" in cont_err, cont_err
        assert not _verify_job_dirs(ctx, started.run_id), (
            f"verify dir created despite post-join refusal: {_verify_job_dirs(ctx, started.run_id)}"
        )
        assert not _run_cache_dir(ctx, started.run_id).exists(), (
            "run cache dir created despite post-join refusal"
        )
        recs = harness.ledger_records(ctx.common, started.run_id)
        aborted_recs = [r for r in recs if r["type"] == "run.aborted"]
        assert not aborted_recs, f"control af MUST NOT promote run.aborted after join: {aborted_recs}"

        # Scope MUST exist (created during join), MUST NOT be frozen, and control-<pid> leaf + receipt MUST be gone!
        scope_dir = sroot / f"run-{started.run_id}"
        freeze_file = scope_dir / "cgroup.freeze"
        assert freeze_file.is_file(), f"expected {freeze_file} to exist after control join"
        assert freeze_file.read_text(encoding="utf-8").strip() == "0", (
            "control af MUST NOT freeze scope after join"
        )
        control_leaf = scope_dir / f"control-{cont.pid}"
        if control_leaf.exists():
            assert (control_leaf / "cgroup.procs").read_text(encoding="utf-8").strip() == "", (
                f"control leaf {control_leaf} still populated after post-join refusal"
            )
        assert not _scope_receipt_files(ctx, started.run_id), (
            f"control receipt must not remain after post-join refusal: {_scope_receipt_files(ctx, started.run_id)}"
        )

        os.kill(ab_proc.pid, signal.SIGCONT)
        ab_out, ab_err = ab_proc.communicate(timeout=20)
        assert ab_proc.returncode == 0, f"abort failed: {ab_out}\n{ab_err}"
        assert not control_leaf.exists(), f"control leaf {control_leaf} remained after abort completed"
    finally:
        _kill_proc(cont)
        _kill_proc(ab_proc)
        harness.run_af_env(
            ["abort", "--run", started.run_id],
            cwd=ctx.path,
            binary=seam_bin,
            home=ctx.home,
            state_root=ctx.state_root,
        )
        harness.cleanup_scope_root(sroot)
