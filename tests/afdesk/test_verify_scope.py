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


def _pid_alive(pid: int) -> bool:
    try:
        os.kill(pid, 0)
    except ProcessLookupError:
        return False
    except PermissionError:
        return True
    try:
        stat = Path(f"/proc/{pid}/stat").read_text(encoding="utf-8")
        rparen = stat.rfind(")")
        if rparen != -1:
            fields = stat[rparen + 2 :].split()
            if fields and fields[0] in ("Z", "X"):
                return False
    except OSError:
        return False
    return True


def _kill_pid_best_effort(pid: int) -> None:
    if pid <= 1:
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


def _popen_af(
    args: list[str],
    *,
    ctx: harness.RepoContext,
    binary: Path,
    env: dict[str, str | None] | None = None,
) -> subprocess.Popen[str]:
    return harness.popen_af_env(
        args,
        cwd=ctx.path,
        binary=binary,
        home=ctx.home,
        state_root=ctx.state_root,
        env=harness.inherited_test_env(env),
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
        install_args=install_args,
    )
    prof_path = ctx.path / ".agent-flow" / "profiles" / f"{PROFILE_ID}.yaml"
    prof_path.parent.mkdir(parents=True, exist_ok=True)
    prof_path.write_text(_profile_yaml(gates), encoding="utf-8")

    sroot = harness.scope_root(home=ctx.home, state_root=ctx.state_root, binary=binary)
    started = harness.start_run(ctx, profile=PROFILE_ID, binary=binary)
    ws = Path(started.ws_path)

    # Commit the spec artifact if present, then advance spec -> plan -> work.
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

    # Commit worker changes + valid handoff so the next `af continue` runs verify.
    for rel, content in gate_files.items():
        p = ws / rel
        p.parent.mkdir(parents=True, exist_ok=True)
        p.write_text(content, encoding="utf-8")
    harness.run_git(ws, "add", "-A", "-f", "--", *sorted(gate_files.keys()))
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


def _assert_verify_ran_green(ctx: harness.RepoContext, run_id: str, rc: int, stdout: str, stderr: str) -> dict:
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
    return [p for p in vroot.glob(f"*/{run_id}/*") if p.is_dir()]


def _run_cache_dir(ctx: harness.RepoContext, run_id: str) -> Path:
    return ctx.common / "agent-flow" / "cache" / run_id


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
        # Worker runs `af continue` from INSIDE worker-1 leaf.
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
        # Poll while worker runs to confirm no verify-* or control-* leaf appears.
        deadline = time.monotonic() + 30.0
        while worker_proc.poll() is None and time.monotonic() < deadline:
            for name in _leaf_names(sroot, started.run_id):
                if name.startswith(("verify-", "control-", "provision-")):
                    seen_verify_leaves.append(name)
            time.sleep(0.02)
        out, err = worker_proc.communicate(timeout=30)
        assert worker_proc.returncode == 0, f"scope exec failed: {out}\n{err}"
        info = json.loads(worker_out.read_text(encoding="utf-8"))
        receipt = _assert_verify_ran_green(ctx, started.run_id, info["rc"], info["stdout"], info["stderr"])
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
        # After completion, verify-* and control-* leaves are cleaned up.
        left = [n for n in _leaf_names(sroot, started.run_id) if n.startswith(("verify-", "control-"))]
        assert not left, f"leaves left behind after outside continue: {left}"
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
    tracked_pids: list[int] = []
    # Case A: outside worker leaf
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
        tracked_pids.extend([orphan_a, int(info_a["gate_pid"])])
        assert f"/run-{started_a.run_id}/verify-" in info_a["cgroup"], info_a

        # SIGKILL the owner af continue; setsid orphan must survive until abort.
        os.kill(cont_a.pid, signal.SIGKILL)
        cont_a.wait(timeout=5)
        assert _pid_alive(orphan_a), "setsid orphan died before af abort"

        ab_a = _run_af(["abort", "--run", started_a.run_id], ctx=ctx_a, binary=af_bin)
        assert ab_a.returncode == 0, ab_a.stdout + ab_a.stderr
        ok_a, why_a = harness.p1a_members_dead([orphan_a, int(info_a["gate_pid"])], sroot_a / f"run-{started_a.run_id}")
        assert ok_a, why_a
    finally:
        _kill_proc(cont_a)
        for pid in tracked_pids:
            _kill_pid_best_effort(pid)
        harness.cleanup_scope_root(sroot_a)

    # Case B: inside worker leaf
    tracked_b: list[int] = []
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
            "import json, os, signal, subprocess, sys, time\n"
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
        tracked_b.extend([orphan_b, int(info_b["gate_pid"]), cont_b_pid, int(wmeta["worker_pid"])])
        assert info_b["cgroup"].endswith(f"/run-{started_b.run_id}/worker-1"), info_b

        # SIGKILL the in-leaf af continue; setsid orphan stays alive inside worker-1.
        os.kill(cont_b_pid, signal.SIGKILL)
        harness.wait_until(lambda: (not _pid_alive(cont_b_pid), "cont_b still alive"), timeout_s=5.0)
        assert _pid_alive(orphan_b), "in-leaf setsid orphan died before af abort"

        ab_b = _run_af(["abort", "--run", started_b.run_id], ctx=ctx_b, binary=af_bin)
        assert ab_b.returncode == 0, ab_b.stdout + ab_b.stderr
        ok_b, why_b = harness.p1a_members_dead([orphan_b, int(info_b["gate_pid"])], sroot_b / f"run-{started_b.run_id}")
        assert ok_b, why_b
    finally:
        _kill_proc(worker_b)
        for pid in tracked_b:
            _kill_pid_best_effort(pid)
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
    tracked: list[int] = []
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
        tracked.extend([int(info["gate_pid"]), int(info["orphan_pid"])])
        vleaves_before = [n for n in _leaf_names(sroot, started.run_id) if n.startswith("verify-")]
        assert vleaves_before, f"expected verify-* leaf before SIGTERM, got {_leaf_names(sroot, started.run_id)}"

        t0 = time.monotonic()
        os.kill(cont.pid, signal.SIGTERM)

        def _ended() -> tuple[bool, str]:
            vleaves = [n for n in _leaf_names(sroot, started.run_id) if n.startswith("verify-")]
            if vleaves:
                return False, f"verify leaves still present: {vleaves}"
            if _pid_alive(int(info["gate_pid"])) or _pid_alive(int(info["orphan_pid"])):
                return False, "gate or orphan still alive"
            if cont.poll() is None:
                return False, "af continue still running"
            return True, "ok"

        harness.wait_until(_ended, timeout_s=2.0, interval_s=0.02)
        elapsed = time.monotonic() - t0
        assert elapsed <= 2.0, f"took {elapsed:.2f}s > 2s"
        assert cont.returncode != 0
    finally:
        _kill_proc(cont)
        for pid in tracked:
            _kill_pid_best_effort(pid)
        harness.run_af_env(
            ["abort", "--run", started.run_id],
            cwd=ctx.path,
            binary=af_bin,
            home=ctx.home,
            state_root=ctx.state_root,
        )
        harness.cleanup_scope_root(sroot)


# ---------------------------------------------------------------------------
# 5. test_outside_gate_refused_after_abort
# ---------------------------------------------------------------------------
def _run_outside_gate_after_abort(tmp_path: Path, *, disable_spec: str, subdir: str) -> tuple[int, str, bool]:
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
    gate_ran = False
    try:
        cont_proc = harness.popen_af_env(
            ["continue", "--run", started.run_id],
            cwd=ctx.path,
            binary=seam_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env={
                "AF_TEST_DISABLE": disable_spec,
                "AF_TEST_FAULT": "verify.provisioned:hang",
                "AF_TEST_FAULT_LOG": str(cont_log),
            },
        )
        harness.wait_fault(cont_log, "verify.provisioned", timeout=20.0)

        # Pause abort right after intent is written so checkout stays intact for the gate_recheck comparison.
        abort_proc = harness.popen_af_env(
            ["abort", "--run", started.run_id],
            cwd=ctx.path,
            binary=seam_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env={
                "AF_TEST_FAULT": "abort.intent_written:hang",
                "AF_TEST_FAULT_LOG": str(abort_log),
            },
        )
        harness.wait_fault(abort_log, "abort.intent_written", timeout=15.0)

        # Resume `af continue`: with gate_recheck ON it must refuse (rc 2) without running gate.py;
        # with gate_recheck OFF it runs gate.py and writes gate-ran.json.
        os.kill(cont_proc.pid, signal.SIGCONT)
        if "gate_recheck" in disable_spec:
            harness.wait_until(
                lambda: (
                    _find_json_in_verify(ctx, started.run_id, "gate-ran.json") is not None,
                    "waiting for gate-ran.json when gate_recheck is disabled",
                ),
                timeout_s=15.0,
            )
            gate_ran = True
            os.kill(abort_proc.pid, signal.SIGCONT)
            abort_proc.communicate(timeout=20)
            _, cont_err = cont_proc.communicate(timeout=20)
            return cont_proc.returncode, cont_err, gate_ran
        else:
            _, cont_err = cont_proc.communicate(timeout=20)
            gate_ran = _find_json_in_verify(ctx, started.run_id, "gate-ran.json") is not None
            os.kill(abort_proc.pid, signal.SIGCONT)
            ab_out, ab_err = abort_proc.communicate(timeout=20)
            assert abort_proc.returncode == 0, f"abort failed: {ab_out}\n{ab_err}"
            return cont_proc.returncode, cont_err, gate_ran
    finally:
        _kill_proc(cont_proc)
        _kill_proc(abort_proc)
        harness.cleanup_scope_root(sroot)


def test_outside_gate_refused_after_abort(tmp_path: Path) -> None:
    rc_on, err_on, ran_on = _run_outside_gate_after_abort(
        tmp_path, disable_spec="control_leaf", subdir="recheck_on"
    )
    assert not ran_on, "gate script must NOT execute when gate_recheck is enabled"
    assert rc_on == 2, f"expected exit 2 (run_not_live), got {rc_on}; stderr={err_on!r}"
    assert "run_not_live" in err_on, err_on

    _, _, ran_off = _run_outside_gate_after_abort(
        tmp_path, disable_spec="control_leaf,gate_recheck", subdir="recheck_off"
    )
    assert ran_off, "expected gate script to run when gate_recheck is disabled"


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
    tracked: list[int] = []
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
        tracked.extend([rpid, rorphan])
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
        for pid in tracked:
            _kill_pid_best_effort(pid)
        harness.cleanup_scope_root(sroot)


# ---------------------------------------------------------------------------
# 7. test_sweep_kills_before_delete
# ---------------------------------------------------------------------------
def test_sweep_kills_before_delete(tmp_path: Path) -> None:
    af_bin = harness.default_af_bin()
    # Gate 1: spawns a setsid orphan whose cwd IS the verify checkout dir, then sleeps.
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
    tracked: list[int] = []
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
        tracked.extend([orphan_pid, int(info["gate_pid"])])

        # Kill owner af continue so the verify dir becomes abandoned while orphan still holds cwd inside it.
        os.kill(cont1.pid, signal.SIGKILL)
        cont1.wait(timeout=5)
        assert _pid_alive(orphan_pid), "orphan should still be alive after owner SIGKILL"

        # Replace gate.py with a fast passing gate on a new commit + handoff so next `af continue` runs sweep cleanly.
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
        assert not _pid_alive(orphan_pid), (
            f"verify::sweep deleted abandoned dir without killing its verify leaf first; orphan {orphan_pid} still alive"
        )
    finally:
        _kill_proc(cont1)
        for pid in tracked:
            _kill_pid_best_effort(pid)
        harness.run_af_env(
            ["abort", "--run", started.run_id],
            cwd=ctx.path,
            binary=af_bin,
            home=ctx.home,
            state_root=ctx.state_root,
        )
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
            env=harness.inherited_test_env({
                "AF_TEST_FAULT": "verify.joined:hang,verify.provisioned:hang",
                "AF_TEST_FAULT_LOG": str(fault_log),
            }),
        )
        joined_hit = harness.wait_fault(fault_log, "verify.joined", timeout=20.0)
        # 1) Process MUST already be inside control-<pid> leaf.
        control_leaf = sroot / f"run-{started.run_id}" / f"control-{cont.pid}"
        assert control_leaf.is_dir(), f"control leaf {control_leaf} not created"
        assert cont.pid in _cgroup_procs(control_leaf), (
            f"pid {cont.pid} not in {control_leaf}/cgroup.procs: {_cgroup_procs(control_leaf)}"
        )
        # 2) NO verify dir or cache dir may exist BEFORE verify.joined!
        assert not _verify_job_dirs(ctx, started.run_id), (
            f"verify dir created BEFORE verify.joined: {_verify_job_dirs(ctx, started.run_id)}"
        )
        assert not _run_cache_dir(ctx, started.run_id).exists(), (
            "run cache dir created BEFORE verify.joined"
        )

        # Resume to verify.provisioned: still in control-<pid>, verify dir now exists.
        os.kill(cont.pid, signal.SIGCONT)
        prov_hit = harness.wait_fault(fault_log, "verify.provisioned", timeout=20.0)
        assert cont.pid in _cgroup_procs(control_leaf), (
            f"pid {cont.pid} left control leaf during provision"
        )
        assert _verify_job_dirs(ctx, started.run_id), "expected verify job dir to exist at verify.provisioned"
        unlocked_hit = harness.wait_fault(fault_log, "verify.unlocked", timeout=5.0)
        assert joined_hit.monotonic_ns <= unlocked_hit.monotonic_ns <= prov_hit.monotonic_ns

        # Resume to completion; control-<pid> leaf is cleaned up.
        os.kill(cont.pid, signal.SIGCONT)
        out, err = cont.communicate(timeout=20)
        _assert_verify_ran_green(ctx, started.run_id, cont.returncode, out, err)
        assert not control_leaf.exists(), f"control leaf {control_leaf} left behind after exit"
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
            env=harness.inherited_test_env({
                "AF_TEST_FAULT": "verify.provisioned:hang",
                "AF_TEST_FAULT_LOG": str(fault_log),
            }),
        )
        harness.wait_fault(fault_log, "verify.provisioned", timeout=20.0)

        # Do NOT wake cont! af abort must kill the stopped outside continue via control-<pid>.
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
        ok1b, why1b = harness.p1b_scope_and_cwd_clear(scope_dir, started.ws_path)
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
    finally:
        _kill_proc(cont)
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
            env=harness.inherited_test_env({
                "AF_TEST_FAULT": "verify.unlocked:hang",
                "AF_TEST_FAULT_LOG": str(fault_log),
            }),
        )
        harness.wait_fault(fault_log, "verify.unlocked", timeout=20.0)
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

        # Send SIGCONT (no-op if control leaf killed it; wakes it if AF_TEST_DISABLE=control_leaf).
        try:
            os.kill(cont.pid, signal.SIGCONT)
        except ProcessLookupError:
            pass

        # Observe stability window: neither verify dir nor run cache may reappear.
        deadline = time.monotonic() + 2.0
        while time.monotonic() < deadline:
            assert not _verify_run_dirs(ctx, started.run_id), (
                f"verify dir reappeared after cancel: {_verify_run_dirs(ctx, started.run_id)}"
            )
            assert not _run_cache_dir(ctx, started.run_id).exists(), (
                "run cache dir reappeared after cancel"
            )
            time.sleep(0.1)
        assert not _pid_alive(cont.pid), "stopped outside continue survived abort"
    finally:
        _kill_proc(cont)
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

        # Publish abort.intent ONLY (stop abort right after intent_written, before freeze/kill/record).
        ab_proc = harness.popen_af_env(
            ["abort", "--run", started.run_id],
            cwd=ctx.path,
            binary=seam_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env={
                "AF_TEST_FAULT": "abort.intent_written:hang",
                "AF_TEST_FAULT_LOG": str(abort_log),
            },
        )
        harness.wait_fault(abort_log, "abort.intent_written", timeout=15.0)

        # Resume `af continue`: it joins control-<pid>, re-checks intent under lock,
        # exits 2 WITHOUT creating verify/cache dirs, WITHOUT promoting run.aborted,
        # and WITHOUT freezing the scope!
        os.kill(cont.pid, signal.SIGCONT)
        _, cont_err = cont.communicate(timeout=20)
        assert cont.returncode == 2, f"expected exit 2 after post-join recheck, got {cont.returncode}; stderr={cont_err!r}"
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

        scope_dir = sroot / f"run-{started.run_id}"
        freeze_file = scope_dir / "cgroup.freeze"
        if freeze_file.exists():
            assert freeze_file.read_text(encoding="utf-8").strip() == "0", (
                "control af MUST NOT freeze scope after join"
            )

        # Now resume abort to finish cleanly.
        os.kill(ab_proc.pid, signal.SIGCONT)
        ab_out, ab_err = ab_proc.communicate(timeout=20)
        assert ab_proc.returncode == 0, f"abort failed: {ab_out}\n{ab_err}"
    finally:
        _kill_proc(cont)
        _kill_proc(ab_proc)
        harness.cleanup_scope_root(sroot)
