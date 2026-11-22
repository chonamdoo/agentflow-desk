from __future__ import annotations

import json
import os
import signal
import subprocess
import sys
import threading
import time
from pathlib import Path

import pytest

sys.path.insert(0, str(Path(__file__).resolve().parent))
import harness

PROFILE_ID = "k30obs"


def _profile_yaml(gates: list[dict], pid: str = PROFILE_ID) -> str:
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
        for key in ("command", "required", "mode", "phase", "timeout_s", "execution", "network"):
            if key in g:
                lines.append(f"    {key}: {json.dumps(g[key])}")
    return "\n".join(lines) + "\n"


def _setup_run(
    tmp_path: Path,
    *,
    gates: list[dict],
    gate_files: dict[str, str],
    binary: Path,
    subdir: str = "case",
    pid: str = PROFILE_ID,
) -> tuple[harness.RepoContext, harness.RunResult, Path]:
    base = tmp_path / subdir
    base.mkdir(parents=True, exist_ok=True)
    ctx = harness.new_repo(
        base / "repo",
        binary=binary,
        state_root=base / "state",
        home=base / "home",
        install_args=("--ci",),
    )
    return _prepare_run(ctx, base, gates=gates, gate_files=gate_files, binary=binary, pid=pid)


def _prepare_run(
    ctx: harness.RepoContext,
    base: Path,
    *,
    gates: list[dict],
    gate_files: dict[str, str],
    binary: Path,
    pid: str = PROFILE_ID,
) -> tuple[harness.RepoContext, harness.RunResult, Path]:
    prof_path = ctx.path / ".agent-flow" / "profiles" / f"{pid}.yaml"
    prof_path.parent.mkdir(parents=True, exist_ok=True)
    prof_path.write_text(_profile_yaml(gates, pid=pid), encoding="utf-8")

    started = harness.start_run(ctx, profile=pid, binary=binary)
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
                        "title": "work",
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
        "objective": "work",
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
    return ctx, started, ws


def _latest_verify_receipt(ctx: harness.RepoContext, run_id: str) -> dict:
    recs = harness.ledger_records(ctx.common, run_id)
    done = [
        r
        for r in recs
        if r["type"] == "evidence.verify" and r["payload"].get("result") != "incomplete"
    ]
    assert done, f"no completed verify record found"
    seq = done[-1]["seq"]
    receipt_path = ctx.common / "agent-flow" / "runs" / run_id / "verify" / f"{seq}.json"
    return json.loads(receipt_path.read_text(encoding="utf-8"))


def test_observe_fail_does_not_block(tmp_path: Path):
    af = harness.default_af_bin()
    gates = [
        {"id": "enforce-test", "command": ["python3", "pass_gate.py"], "required": True, "mode": "enforce"},
        {"id": "observe-test", "command": ["python3", "fail_gate.py"], "mode": "observe"},
    ]
    gate_files = {
        "pass_gate.py": "import os\np = os.environ.get('AF_VERIFY_JUNIT')\nif p:\n    with open(p, 'w') as f: f.write('<testsuite tests=\"1\"><testcase name=\"p\"/></testsuite>')\n",
        "fail_gate.py": "import sys\nsys.exit(1)\n",
    }
    ctx, started, _ = _setup_run(tmp_path, gates=gates, gate_files=gate_files, binary=af, subdir="t1")
    r = harness.run_af_env(
        ["continue", "--run", started.run_id],
        cwd=ctx.path,
        binary=af,
        home=ctx.home,
        state_root=ctx.state_root,
    )
    assert r.returncode in (0, 2), r.stdout + r.stderr
    receipt = _latest_verify_receipt(ctx, started.run_id)
    assert receipt["result"] == "green"
    obs_gate = next(g for g in receipt["gates"] if g["id"] == "observe-test")
    assert obs_gate["mode"] == "observe"
    assert obs_gate["outcome"] == "fail"

    af_seam = harness.seam_af_bin()
    ctx_dis, started_dis, _ = _setup_run(tmp_path, gates=gates, gate_files=gate_files, binary=af_seam, subdir="t1-dis")
    r_dis = harness.run_af_env(
        ["continue", "--run", started_dis.run_id],
        cwd=ctx_dis.path,
        binary=af_seam,
        home=ctx_dis.home,
        state_root=ctx_dis.state_root,
        env={"AF_TEST_DISABLE": "observe_mode"},
    )
    receipt_dis = _latest_verify_receipt(ctx_dis, started_dis.run_id)
    assert receipt_dis["result"] == "fail"


def test_observe_timeout_does_not_error(tmp_path: Path):
    af = harness.default_af_bin()
    gates = [
        {"id": "enforce-test", "command": ["python3", "pass_gate.py"], "required": True},
        {"id": "observe-test", "command": ["python3", "slow_gate.py"], "mode": "observe", "timeout_s": 1},
    ]
    gate_files = {
        "pass_gate.py": "import os\np = os.environ.get('AF_VERIFY_JUNIT')\nif p:\n    with open(p, 'w') as f: f.write('<testsuite tests=\"1\"><testcase name=\"p\"/></testsuite>')\n",
        "slow_gate.py": "import time\ntime.sleep(10)\n",
    }
    ctx, started, _ = _setup_run(tmp_path, gates=gates, gate_files=gate_files, binary=af, subdir="t2")
    r = harness.run_af_env(
        ["continue", "--run", started.run_id],
        cwd=ctx.path,
        binary=af,
        home=ctx.home,
        state_root=ctx.state_root,
    )
    assert r.returncode in (0, 2), r.stdout + r.stderr
    receipt = _latest_verify_receipt(ctx, started.run_id)
    assert receipt["result"] == "green"
    obs_gate = next(g for g in receipt["gates"] if g["id"] == "observe-test")
    assert obs_gate["mode"] == "observe"
    assert obs_gate["timed_out"] is True
    assert obs_gate["outcome"] == "error"

    gates_req_false = [
        {"id": "enforce-test", "command": ["python3", "pass_gate.py"], "required": True},
        {"id": "opt-test", "command": ["python3", "slow_gate.py"], "required": False, "timeout_s": 1},
    ]
    ctx_rf, started_rf, _ = _setup_run(tmp_path, gates=gates_req_false, gate_files=gate_files, binary=af, subdir="t2-rf")
    harness.run_af_env(
        ["continue", "--run", started_rf.run_id],
        cwd=ctx_rf.path,
        binary=af,
        home=ctx_rf.home,
        state_root=ctx_rf.state_root,
    )
    receipt_rf = _latest_verify_receipt(ctx_rf, started_rf.run_id)
    assert receipt_rf["result"] == "error"


def test_observe_gate_that_dirties_checkout_does_not_invalidate(tmp_path: Path):
    af = harness.default_af_bin()
    gates = [
        {"id": "enforce-test", "command": ["python3", "pass_gate.py"], "required": True},
        {"id": "observe-test", "command": ["python3", "dirty_gate.py"], "mode": "observe"},
    ]
    gate_files = {
        "pass_gate.py": "import os\np = os.environ.get('AF_VERIFY_JUNIT')\nif p:\n    with open(p, 'w') as f: f.write('<testsuite tests=\"1\"><testcase name=\"p\"/></testsuite>')\n",
        "dirty_gate.py": "with open('dirty.txt', 'w') as f: f.write('untracked')\nwith open('pass_gate.py', 'a') as f: f.write('\\n# dirty\\n')\n",
    }
    ctx, started, _ = _setup_run(tmp_path, gates=gates, gate_files=gate_files, binary=af, subdir="t3")
    r = harness.run_af_env(
        ["continue", "--run", started.run_id],
        cwd=ctx.path,
        binary=af,
        home=ctx.home,
        state_root=ctx.state_root,
    )
    assert r.returncode in (0, 2), r.stdout + r.stderr
    receipt = _latest_verify_receipt(ctx, started.run_id)
    assert receipt["result"] == "green"

    for p in (ctx.state_root / "verify").glob(f"*/{started.run_id}/**/*-disp"):
        assert not p.exists()

    af_seam = harness.seam_af_bin()
    ctx_dis, started_dis, _ = _setup_run(tmp_path, gates=gates, gate_files=gate_files, binary=af_seam, subdir="t3-dis")
    harness.run_af_env(
        ["continue", "--run", started_dis.run_id],
        cwd=ctx_dis.path,
        binary=af_seam,
        home=ctx_dis.home,
        state_root=ctx_dis.state_root,
        env={"AF_TEST_DISABLE": "disposable_checkout"},
    )
    receipt_dis = _latest_verify_receipt(ctx_dis, started_dis.run_id)
    assert receipt_dis["result"] == "invalid"


def test_timeout_s_applies_to_observe_gate(tmp_path: Path):
    af = harness.default_af_bin()
    gates = [
        {"id": "enforce-test", "command": ["python3", "pass_gate.py"], "required": True},
        {"id": "observe-test", "command": ["python3", "slow_gate.py"], "mode": "observe", "timeout_s": 2},
    ]
    gate_files = {
        "pass_gate.py": "import os\np = os.environ.get('AF_VERIFY_JUNIT')\nif p:\n    with open(p, 'w') as f: f.write('<testsuite tests=\"1\"><testcase name=\"p\"/></testsuite>')\n",
        "slow_gate.py": "import time\ntime.sleep(15)\n",
    }
    ctx, started, _ = _setup_run(tmp_path, gates=gates, gate_files=gate_files, binary=af, subdir="t4")
    t0 = time.monotonic()
    r = harness.run_af_env(
        ["continue", "--run", started.run_id],
        cwd=ctx.path,
        binary=af,
        home=ctx.home,
        state_root=ctx.state_root,
    )
    elapsed = time.monotonic() - t0
    assert r.returncode in (0, 2), r.stdout + r.stderr
    assert elapsed < 8.0
    receipt = _latest_verify_receipt(ctx, started.run_id)
    assert receipt["result"] == "green"
    obs_gate = next(g for g in receipt["gates"] if g["id"] == "observe-test")
    assert obs_gate["timed_out"] is True

    valid_prof = tmp_path / "t4" / "valid.yaml"
    valid_prof.write_text("id: valid\nbranching:\n  base: main\n  integration: main\npr:\n  target_branch: main\ngates:\n  - id: g\n    command: [pytest]\n    mode: observe\n    timeout_s: 2\n")
    check_ok = harness.run_af_env(
        ["decl", "check", "profile", str(valid_prof)],
        cwd=ctx.path,
        binary=af,
        state_root=ctx.state_root,
        home=ctx.home,
    )
    assert check_ok.returncode == 0, check_ok.stderr

    invalid_prof = tmp_path / "t4" / "invalid.yaml"
    invalid_prof.write_text("id: invalid\nbranching:\n  base: main\n  integration: main\npr:\n  target_branch: main\ngates:\n  - id: g\n    command: [pytest]\n    mode: observe\n    timeout: 2\n")
    check_bad = harness.run_af_env(
        ["decl", "check", "profile", str(invalid_prof)],
        cwd=ctx.path,
        binary=af,
        state_root=ctx.state_root,
        home=ctx.home,
    )
    assert check_bad.returncode == 2
    assert "unknown keys: timeout" in check_bad.stderr or "timeout" in check_bad.stderr


def test_observe_missing_receipt_does_not_error(tmp_path: Path):
    af = harness.default_af_bin()
    gates = [
        {"id": "enforce-test", "command": ["python3", "pass_gate.py"], "required": True},
        {"id": "observe-test", "command": ["python3", "crash_gate.py"], "mode": "observe"},
    ]
    gate_files = {
        "pass_gate.py": "import os\np = os.environ.get('AF_VERIFY_JUNIT')\nif p:\n    with open(p, 'w') as f: f.write('<testsuite tests=\"1\"><testcase name=\"p\"/></testsuite>')\n",
        "crash_gate.py": "import os, signal\nos.kill(os.getpid(), signal.SIGKILL)\n",
    }
    ctx, started, _ = _setup_run(tmp_path, gates=gates, gate_files=gate_files, binary=af, subdir="t5")
    r = harness.run_af_env(
        ["continue", "--run", started.run_id],
        cwd=ctx.path,
        binary=af,
        home=ctx.home,
        state_root=ctx.state_root,
    )
    assert r.returncode in (0, 2), r.stdout + r.stderr
    receipt = _latest_verify_receipt(ctx, started.run_id)
    assert receipt["result"] == "green"
    obs_gate = next(g for g in receipt["gates"] if g["id"] == "observe-test")
    assert obs_gate["signal"] == 9 or obs_gate["outcome"] in ("fail", "error")


def test_observe_runs_after_required(tmp_path: Path):
    af = harness.default_af_bin()
    gates = [
        {"id": "enforce-test", "command": ["python3", "fail_gate.py"], "required": True},
        {"id": "observe-test", "command": ["python3", "obs_gate.py"], "mode": "observe"},
    ]
    gate_files = {
        "fail_gate.py": "import sys\nsys.exit(1)\n",
        "obs_gate.py": "import os\np = os.environ.get('AF_VERIFY_JUNIT')\nif p:\n    with open(p, 'w') as f: f.write('<testsuite tests=\"1\"><testcase name=\"p\"/></testsuite>')\n",
    }
    ctx, started, _ = _setup_run(tmp_path, gates=gates, gate_files=gate_files, binary=af, subdir="t6")
    harness.run_af_env(
        ["continue", "--run", started.run_id],
        cwd=ctx.path,
        binary=af,
        home=ctx.home,
        state_root=ctx.state_root,
    )
    receipt = _latest_verify_receipt(ctx, started.run_id)
    assert receipt["result"] == "fail"
    gate_ids = [g["id"] for g in receipt["gates"]]
    assert "observe-test" not in gate_ids


def test_observe_no_rerun(tmp_path: Path):
    af = harness.default_af_bin()
    gates = [
        {"id": "enforce-test", "command": ["python3", "pass_gate.py"], "required": True},
        {"id": "observe-test", "command": ["python3", "fail_gate.py"], "mode": "observe"},
    ]
    gate_files = {
        "pass_gate.py": "import os\np = os.environ.get('AF_VERIFY_JUNIT')\nif p:\n    with open(p, 'w') as f: f.write('<testsuite tests=\"1\"><testcase name=\"p\"/></testsuite>')\n",
        "fail_gate.py": "import sys\nsys.exit(1)\n",
    }
    ctx, started, _ = _setup_run(tmp_path, gates=gates, gate_files=gate_files, binary=af, subdir="t7")
    r = harness.run_af_env(
        ["continue", "--run", started.run_id],
        cwd=ctx.path,
        binary=af,
        home=ctx.home,
        state_root=ctx.state_root,
    )
    assert r.returncode in (0, 2), r.stdout + r.stderr
    receipt = _latest_verify_receipt(ctx, started.run_id)
    assert receipt["result"] == "green"
    obs_gate = next(g for g in receipt["gates"] if g["id"] == "observe-test")
    assert obs_gate["outcome"] == "fail"
    assert obs_gate["flaky"] is None
    recs = harness.ledger_records(ctx.common, started.run_id)
    verify_recs = [
        r
        for r in recs
        if r["type"] == "evidence.verify" and r["payload"].get("result") != "incomplete"
    ]
    assert len(verify_recs) == 1


def test_summary_lists_observed(tmp_path: Path):
    af = harness.default_af_bin()
    gates = [
        {"id": "test", "command": ["python3", "pass_gate.py"], "required": True},
        {"id": "e2e", "command": ["python3", "fail_gate.py"], "mode": "observe"},
    ]
    gate_files = {
        "pass_gate.py": "import os\np = os.environ.get('AF_VERIFY_JUNIT')\nif p:\n    with open(p, 'w') as f: f.write('<testsuite tests=\"1\"><testcase name=\"p\"/></testsuite>')\n",
        "fail_gate.py": "import sys\nsys.exit(1)\n",
    }
    ctx, started, _ = _setup_run(tmp_path, gates=gates, gate_files=gate_files, binary=af, subdir="t8")
    harness.run_af_env(
        ["continue", "--run", started.run_id],
        cwd=ctx.path,
        binary=af,
        home=ctx.home,
        state_root=ctx.state_root,
    )
    harness.run_af_env(
        ["abort", "--run", started.run_id],
        cwd=ctx.path,
        binary=af,
        home=ctx.home,
        state_root=ctx.state_root,
    )
    sum_res = harness.run_af_env(
        ["status", "--run", started.run_id, "--summary"],
        cwd=ctx.path,
        binary=af,
        home=ctx.home,
        state_root=ctx.state_root,
    )
    assert sum_res.returncode == 0, sum_res.stderr
    card = json.loads(sum_res.stdout)["summary"]
    assert "observed" in card
    observed = card["observed"]
    assert len(observed) == 1
    assert observed[0]["gate"] == "e2e"
    assert observed[0]["outcome"] == "fail"
    assert observed[0]["flaky"] is None


def test_enforce_is_default(tmp_path: Path):
    af = harness.default_af_bin()
    gates = [
        {"id": "test1", "command": ["python3", "pass_gate.py"], "required": True},
        {"id": "test2", "command": ["python3", "fail_gate.py"], "required": True},
    ]
    gate_files = {
        "pass_gate.py": "import os\np = os.environ.get('AF_VERIFY_JUNIT')\nif p:\n    with open(p, 'w') as f: f.write('<testsuite tests=\"1\"><testcase name=\"p\"/></testsuite>')\n",
        "fail_gate.py": "import sys\nsys.exit(1)\n",
    }
    ctx, started, _ = _setup_run(tmp_path, gates=gates, gate_files=gate_files, binary=af, subdir="t9")
    harness.run_af_env(
        ["continue", "--run", started.run_id],
        cwd=ctx.path,
        binary=af,
        home=ctx.home,
        state_root=ctx.state_root,
    )
    receipt = _latest_verify_receipt(ctx, started.run_id)
    assert receipt["result"] == "fail"
    g2 = next(g for g in receipt["gates"] if g["id"] == "test2")
    assert g2["mode"] == "enforce"


def test_observe_gate_killed_by_cancel(tmp_path: Path):
    af = harness.default_af_bin()
    base = tmp_path / "t10"
    base.mkdir(parents=True, exist_ok=True)
    ctx = harness.new_repo(
        base / "repo",
        binary=af,
        state_root=base / "state",
        home=base / "home",
        install_args=("--ci",),
    )
    gates = [
        {"id": "enforce-test", "command": ["python3", "pass_gate.py"], "required": True},
        {"id": "observe-test", "command": ["python3", "hang_gate.py"], "mode": "observe"},
    ]
    gate_files = {
        "pass_gate.py": "import os\np = os.environ.get('AF_VERIFY_JUNIT')\nif p:\n    with open(p, 'w') as f: f.write('<testsuite tests=\"1\"><testcase name=\"p\"/></testsuite>')\n",
        "hang_gate.py": "import time\ntime.sleep(60)\n",
    }
    with harness.scope_root_ctx(
        binary=af, state_root=ctx.state_root, home=ctx.home, repo=ctx
    ) as scope_root:
        ctx, started, _ = _prepare_run(
            ctx, base, gates=gates, gate_files=gate_files, binary=af
        )
        t = threading.Thread(
            target=lambda: harness.run_af_env(
                ["continue", "--run", started.run_id],
                cwd=ctx.path,
                binary=af,
                home=ctx.home,
                state_root=ctx.state_root,
                timeout=30.0,
            )
        )
        t.start()
        hang_pids: list[int] = []

        def _hang_gate_live() -> tuple[bool, str]:
            run_cg = scope_root / f"run-{started.run_id}"
            if not run_cg.is_dir():
                return False, "run cgroup missing"
            for leaf in sorted(run_cg.glob("verify-*")):
                procs_file = leaf / "cgroup.procs"
                if not procs_file.is_file():
                    continue
                for raw_pid in procs_file.read_text(encoding="utf-8", errors="replace").splitlines():
                    raw_pid = raw_pid.strip()
                    if not raw_pid.isdigit():
                        continue
                    pid = int(raw_pid)
                    try:
                        cmd = Path(f"/proc/{pid}/cmdline").read_bytes().decode("utf-8", errors="replace")
                    except OSError:
                        continue
                    if "hang_gate.py" in cmd:
                        hang_pids[:] = [pid]
                        return True, "ok"
            return False, "hang_gate.py not live in verify-* leaf"

        harness.wait_until(_hang_gate_live, timeout_s=20.0, interval_s=0.05)
        ab = harness.run_af_env(
            ["abort", "--run", started.run_id],
            cwd=ctx.path,
            binary=af,
            home=ctx.home,
            state_root=ctx.state_root,
        )
        assert ab.returncode == 0, ab.stdout + ab.stderr
        t.join(timeout=10.0)
        assert not t.is_alive()
        p1a_ok, p1a_why = harness.p1a_members_dead(hang_pids, scope_root / f"run-{started.run_id}")
        assert p1a_ok, f"P1a: {p1a_why}"
        p3_ok, p3_why = harness.p3_ledger_aborted(
            af, ctx.path, ctx.common, started.run_id, state_root=ctx.state_root, home=ctx.home
        )
        assert p3_ok, f"P3: {p3_why}"
        board_res = harness.run_af_env(
            ["status", "--board", "--run", started.run_id],
            cwd=ctx.path,
            binary=af,
            home=ctx.home,
            state_root=ctx.state_root,
        )
        assert board_res.returncode == 0, board_res.stdout + board_res.stderr
        board = json.loads(board_res.stdout)
        run_card = next(c for c in board["cards"] if c["run"] == started.run_id)
        assert run_card["card_state"] in ("ABORTING", "ABORTED", "CANCELLED")


def test_decl_check_warns_on_observe_required(tmp_path: Path):
    af = harness.default_af_bin()
    base = tmp_path / "t11"
    base.mkdir(parents=True, exist_ok=True)
    ctx = harness.new_repo(
        base / "repo",
        binary=af,
        state_root=base / "state",
        home=base / "home",
        install_args=("--ci",),
    )
    prof = base / "prof.yaml"
    prof.write_text(
        "id: prof\nbranching:\n  base: main\n  integration: main\npr:\n  target_branch: main\ngates:\n  - id: obs\n    command: [pytest]\n    mode: observe\n    required: true\n",
        encoding="utf-8",
    )
    r = harness.run_af_env(
        ["decl", "check", "profile", str(prof)],
        cwd=ctx.path,
        binary=af,
        state_root=ctx.state_root,
        home=ctx.home,
    )
    assert r.returncode == 0, r.stderr
    assert "warning" in r.stderr.lower() or "warnings" in json.loads(r.stdout)
