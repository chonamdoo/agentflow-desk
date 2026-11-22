from __future__ import annotations

import hashlib
import json
import os
import subprocess
import sys
import threading
import time
import uuid
from pathlib import Path

import pytest

sys.path.insert(0, str(Path(__file__).resolve().parent))
import harness

PROFILE_ID = "k30obs"


def _profile_yaml(
    gates: list[dict],
    pid: str = PROFILE_ID,
    provision: dict | None = None,
) -> str:
    lines = [
        f"id: {pid}",
        "branching:",
        "  base: main",
        "  integration: main",
        "pr:",
        "  target_branch: main",
    ]
    if provision is not None:
        lines.append(f"provision: {json.dumps(provision)}")
    lines.append("gates:")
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
    provision: dict | None = None,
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
    return _prepare_run(
        ctx,
        base,
        gates=gates,
        gate_files=gate_files,
        binary=binary,
        pid=pid,
        provision=provision,
    )


def _prepare_run(
    ctx: harness.RepoContext,
    base: Path,
    *,
    gates: list[dict],
    gate_files: dict[str, str],
    binary: Path,
    pid: str = PROFILE_ID,
    provision: dict | None = None,
) -> tuple[harness.RepoContext, harness.RunResult, Path]:
    prof_path = ctx.path / ".agent-flow" / "profiles" / f"{pid}.yaml"
    prof_path.parent.mkdir(parents=True, exist_ok=True)
    prof_path.write_text(
        _profile_yaml(gates, pid=pid, provision=provision),
        encoding="utf-8",
    )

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
    assert done, "no completed verify record found"
    seq = done[-1]["seq"]
    receipt_path = ctx.common / "agent-flow" / "runs" / run_id / "verify" / f"{seq}.json"
    return json.loads(receipt_path.read_text(encoding="utf-8"))


def test_observe_fail_does_not_block(tmp_path: Path):
    af = harness.default_af_bin()
    gates = [
        {"id": "enforce-test", "command": ["python3", "pass_gate.py"], "required": True, "mode": "enforce"},
        {"id": "observe-test", "command": ["python3", "fail_gate.py"], "mode": "observe", "required": True},
    ]
    gate_files = {
        "pass_gate.py": "import os\np = os.environ.get('AF_VERIFY_JUNIT')\nif p:\n    with open(p, 'w') as f: f.write('<testsuite tests=\"1\"><testcase classname=\"gate\" name=\"test_flag\"/></testsuite>')\n",
        "fail_gate.py": "import sys\nsys.exit(1)\n",
    }
    ctx, started, _ = _setup_run(tmp_path, gates=gates, gate_files=gate_files, binary=af, subdir="t1")
    kit_json = json.loads((ctx.common / "agent-flow" / "kit" / "kit.json").read_text(encoding="utf-8"))
    caps = kit_json["kit"]["capabilities"]
    assert "afdesk/1" in caps and "afdesk/4" in caps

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
    assert obs_gate["required"] is False

    recs = harness.ledger_records(ctx.common, started.run_id)
    verify_invs = {
        rec["payload"].get("to_invocation")
        for rec in recs
        if rec["type"] == "edge.taken" and rec["payload"].get("to_path") == "verify"
    }
    assert verify_invs
    assert any(
        rec["type"] == "edge.taken"
        and rec["payload"].get("from_invocation") in verify_invs
        and rec["payload"].get("key") == "green"
        and rec["payload"].get("to_path") == "review"
        for rec in recs
    )

    af_seam = harness.seam_af_bin()
    ctx_dis, started_dis, _ = _setup_run(tmp_path, gates=gates, gate_files=gate_files, binary=af_seam, subdir="t1-dis")
    harness.run_af_env(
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
    assert obs_gate["required"] is False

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
    assert receipt_rf["reason"] == "gate_error"

    af_seam = harness.seam_af_bin()
    ctx_dis, started_dis, _ = _setup_run(tmp_path, gates=gates, gate_files=gate_files, binary=af_seam, subdir="t2-dis")
    harness.run_af_env(
        ["continue", "--run", started_dis.run_id],
        cwd=ctx_dis.path,
        binary=af_seam,
        home=ctx_dis.home,
        state_root=ctx_dis.state_root,
        env={"AF_TEST_DISABLE": "observe_mode"},
    )
    receipt_dis = _latest_verify_receipt(ctx_dis, started_dis.run_id)
    assert receipt_dis["result"] == "error"


def test_observe_gate_that_dirties_checkout_does_not_invalidate(tmp_path: Path):
    af = harness.default_af_bin()
    iso_log = Path("/dev/shm") / f"af-k30-iso-{uuid.uuid4().hex}.jsonl"
    try:
        gates = [
            {"id": "enforce-test", "command": ["python3", "pass_gate.py"], "required": True},
            {"id": "observe-dirty-1", "command": ["python3", "dirty_gate_1.py"], "mode": "observe"},
            {"id": "observe-check-2", "command": ["python3", "check_gate_2.py"], "mode": "observe"},
        ]
        gate_files = {
            "pass_gate.py": (
                "import hashlib, json, os, pathlib\n"
                f"with open({str(iso_log)!r}, 'a') as f:\n"
                "    f.write(json.dumps({'gate': 'enforce-test', 'cwd': os.getcwd(), 'home': os.environ.get('HOME'), 'tmp': os.environ.get('TMPDIR'), 'pass_sha256': hashlib.sha256(pathlib.Path('pass_gate.py').read_bytes()).hexdigest()}) + '\\n')\n"
                "p = os.environ.get('AF_VERIFY_JUNIT')\n"
                "if p:\n"
                "    with open(p, 'w') as f: f.write('<testsuite tests=\"1\"><testcase name=\"p\"/></testsuite>')\n"
            ),
            "dirty_gate_1.py": (
                "import hashlib, json, os, pathlib\n"
                f"with open({str(iso_log)!r}, 'a') as f:\n"
                "    f.write(json.dumps({'gate': 'observe-dirty-1', 'cwd': os.getcwd(), 'home': os.environ.get('HOME'), 'tmp': os.environ.get('TMPDIR'), 'pass_sha256': hashlib.sha256(pathlib.Path('pass_gate.py').read_bytes()).hexdigest(), 'dirty_exists': pathlib.Path('dirty.txt').exists()}) + '\\n')\n"
                "with open('dirty.txt', 'w') as f: f.write('untracked')\n"
                "with open('pass_gate.py', 'a') as f: f.write('\\nDIRTY = True\\n')\n"
            ),
            "check_gate_2.py": (
                "import hashlib, json, os, pathlib\n"
                f"with open({str(iso_log)!r}, 'a') as f:\n"
                "    f.write(json.dumps({'gate': 'observe-check-2', 'cwd': os.getcwd(), 'home': os.environ.get('HOME'), 'tmp': os.environ.get('TMPDIR'), 'pass_sha256': hashlib.sha256(pathlib.Path('pass_gate.py').read_bytes()).hexdigest(), 'dirty_exists': pathlib.Path('dirty.txt').exists()}) + '\\n')\n"
            ),
        }
        ctx, started, ws = _setup_run(tmp_path, gates=gates, gate_files=gate_files, binary=af, subdir="t3")
        committed_tree = harness.run_git(ws, "rev-parse", "HEAD^{tree}").stdout.strip()
        committed_pass_sha = hashlib.sha256((ws / "pass_gate.py").read_bytes()).hexdigest()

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
        assert receipt["tree_hash"] == committed_tree

        entries = [json.loads(line) for line in iso_log.read_text(encoding="utf-8").splitlines() if line.strip()]
        assert [e["gate"] for e in entries] == ["enforce-test", "observe-dirty-1", "observe-check-2"]
        enf, obs1, obs2 = entries
        assert len({enf["cwd"], obs1["cwd"], obs2["cwd"]}) == 3
        assert len({enf["home"], obs1["home"], obs2["home"]}) == 3
        assert len({enf["tmp"], obs1["tmp"], obs2["tmp"]}) == 3
        assert obs1["pass_sha256"] == committed_pass_sha
        assert obs1["dirty_exists"] is False
        assert obs2["pass_sha256"] == committed_pass_sha
        assert obs2["dirty_exists"] is False
        assert not (ws / "dirty.txt").exists()
        assert hashlib.sha256((ws / "pass_gate.py").read_bytes()).hexdigest() == committed_pass_sha

        assert not Path(obs1["cwd"]).parent.exists()
        assert not Path(obs2["cwd"]).parent.exists()
        assert list((ctx.state_root / "verify").glob(f"*/{started.run_id}/**/*-disp*")) == []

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
        assert receipt_dis["reason"] == "checkout_changed"
    finally:
        iso_log.unlink(missing_ok=True)


def test_timeout_s_applies_to_observe_gate(tmp_path: Path):
    af = harness.default_af_bin()
    start_marker = Path("/dev/shm") / f"af-k30-to-{uuid.uuid4().hex}.txt"
    try:
        gates = [
            {"id": "enforce-test", "command": ["python3", "pass_gate.py"], "required": True},
            {"id": "observe-test", "command": ["python3", "slow_gate.py"], "mode": "observe", "timeout_s": 2},
        ]
        gate_files = {
            "pass_gate.py": "import os\np = os.environ.get('AF_VERIFY_JUNIT')\nif p:\n    with open(p, 'w') as f: f.write('<testsuite tests=\"1\"><testcase name=\"p\"/></testsuite>')\n",
            "slow_gate.py": f"import pathlib, time\npathlib.Path({str(start_marker)!r}).write_text(str(time.monotonic()))\ntime.sleep(15)\n",
        }
        ctx, started, _ = _setup_run(tmp_path, gates=gates, gate_files=gate_files, binary=af, subdir="t4")
        r = harness.run_af_env(
            ["continue", "--run", started.run_id],
            cwd=ctx.path,
            binary=af,
            home=ctx.home,
            state_root=ctx.state_root,
        )
        t_done = time.monotonic()
        assert r.returncode in (0, 2), r.stdout + r.stderr
        assert start_marker.is_file()
        obs_elapsed = t_done - float(start_marker.read_text(encoding="utf-8"))
        assert 1.8 <= obs_elapsed < 6.0, f"observe timeout elapsed={obs_elapsed}"
        receipt = _latest_verify_receipt(ctx, started.run_id)
        assert receipt["result"] == "green"
        obs_gate = next(g for g in receipt["gates"] if g["id"] == "observe-test")
        assert obs_gate["timed_out"] is True
        assert obs_gate["outcome"] == "error"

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
    finally:
        start_marker.unlink(missing_ok=True)


def test_observe_missing_receipt_does_not_error(tmp_path: Path):
    af = harness.default_af_bin()
    gate_files = {
        "pass_gate.py": "import os\np = os.environ.get('AF_VERIFY_JUNIT')\nif p:\n    with open(p, 'w') as f: f.write('<testsuite tests=\"1\"><testcase name=\"p\"/></testsuite>')\n",
        "pytest/__init__.py": "",
        "pytest/__main__.py": "raise SystemExit(0)\n",
    }
    gates_obs = [
        {"id": "enforce-test", "command": ["python3", "pass_gate.py"], "required": True},
        {"id": "observe-test", "command": ["python3", "-m", "pytest"], "mode": "observe"},
    ]
    ctx, started, _ = _setup_run(
        tmp_path,
        gates=gates_obs,
        gate_files=gate_files,
        binary=af,
        subdir="t5-obs",
        provision={"packages": ["pytest"]},
    )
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
    assert obs_gate["outcome"] == "error"
    assert obs_gate["reason"] == "no_receipt"
    assert obs_gate["required"] is False

    gates_rf = [
        {"id": "enforce-test", "command": ["python3", "pass_gate.py"], "required": True},
        {"id": "opt-test", "command": ["python3", "-m", "pytest"], "required": False},
    ]
    ctx_rf, started_rf, _ = _setup_run(
        tmp_path,
        gates=gates_rf,
        gate_files=gate_files,
        binary=af,
        subdir="t5-rf",
        provision={"packages": ["pytest"]},
    )
    harness.run_af_env(
        ["continue", "--run", started_rf.run_id],
        cwd=ctx_rf.path,
        binary=af,
        home=ctx_rf.home,
        state_root=ctx_rf.state_root,
    )
    receipt_rf = _latest_verify_receipt(ctx_rf, started_rf.run_id)
    assert receipt_rf["result"] == "error"
    assert receipt_rf["reason"] == "gate_error"
    opt_gate = next(g for g in receipt_rf["gates"] if g["id"] == "opt-test")
    assert opt_gate["outcome"] == "error"
    assert opt_gate["reason"] == "no_receipt"

    af_seam = harness.seam_af_bin()
    ctx_dis, started_dis, _ = _setup_run(
        tmp_path,
        gates=gates_obs,
        gate_files=gate_files,
        binary=af_seam,
        subdir="t5-dis",
        provision={"packages": ["pytest"]},
    )
    harness.run_af_env(
        ["continue", "--run", started_dis.run_id],
        cwd=ctx_dis.path,
        binary=af_seam,
        home=ctx_dis.home,
        state_root=ctx_dis.state_root,
        env={"AF_TEST_DISABLE": "observe_mode"},
    )
    receipt_dis = _latest_verify_receipt(ctx_dis, started_dis.run_id)
    assert receipt_dis["result"] == "error"
    obs_gate_dis = next(g for g in receipt_dis["gates"] if g["id"] == "observe-test")
    assert obs_gate_dis["outcome"] == "error"
    assert obs_gate_dis["reason"] == "no_receipt"


def test_observe_runs_after_required(tmp_path: Path):
    af = harness.default_af_bin()
    obs_a = Path("/dev/shm") / f"af-k30-orda-{uuid.uuid4().hex}.log"
    enf_b = Path("/dev/shm") / f"af-k30-ordb-enf-{uuid.uuid4().hex}.log"
    obs_b = Path("/dev/shm") / f"af-k30-ordb-obs-{uuid.uuid4().hex}.log"
    ord_c = Path("/dev/shm") / f"af-k30-ordc-{uuid.uuid4().hex}.jsonl"
    try:
        gates_fail = [
            {"id": "enforce-test", "command": ["python3", "fail_gate.py"], "required": True},
            {"id": "observe-test", "command": ["python3", "obs_gate.py"], "mode": "observe"},
        ]
        files_fail = {
            "fail_gate.py": "import sys\nsys.exit(1)\n",
            "obs_gate.py": f"import pathlib\npathlib.Path({str(obs_a)!r}).write_text('ran')\n",
        }
        ctx_a, started_a, _ = _setup_run(tmp_path, gates=gates_fail, gate_files=files_fail, binary=af, subdir="t6-fail")
        harness.run_af_env(
            ["continue", "--run", started_a.run_id],
            cwd=ctx_a.path,
            binary=af,
            home=ctx_a.home,
            state_root=ctx_a.state_root,
        )
        receipt_a = _latest_verify_receipt(ctx_a, started_a.run_id)
        assert receipt_a["result"] == "fail"
        assert "observe-test" not in [g["id"] for g in receipt_a["gates"]]
        assert not obs_a.exists()

        gates_flaky = [
            {"id": "enforce-test", "command": ["python3", "flaky_gate.py"], "required": True},
            {"id": "observe-test", "command": ["python3", "obs_gate.py"], "mode": "observe"},
        ]
        files_flaky = {
            "flaky_gate.py": (
                "import os, pathlib, sys\n"
                f"c = pathlib.Path({str(enf_b)!r})\n"
                "n = int(c.read_text()) if c.exists() else 0\n"
                "c.write_text(str(n + 1))\n"
                "if n == 0:\n"
                "    sys.exit(1)\n"
                "p = os.environ.get('AF_VERIFY_JUNIT')\n"
                "if p:\n"
                "    with open(p, 'w') as f: f.write('<testsuite tests=\"1\"><testcase name=\"p\"/></testsuite>')\n"
            ),
            "obs_gate.py": f"import pathlib\npathlib.Path({str(obs_b)!r}).write_text('ran')\n",
        }
        ctx_b, started_b, _ = _setup_run(tmp_path, gates=gates_flaky, gate_files=files_flaky, binary=af, subdir="t6-flaky")
        harness.run_af_env(
            ["continue", "--run", started_b.run_id],
            cwd=ctx_b.path,
            binary=af,
            home=ctx_b.home,
            state_root=ctx_b.state_root,
        )
        assert int(enf_b.read_text(encoding="utf-8")) == 2
        recs_b = harness.ledger_records(ctx_b.common, started_b.run_id)
        verify_b = [
            r
            for r in recs_b
            if r["type"] == "evidence.verify" and r["payload"].get("result") != "incomplete"
        ]
        assert verify_b[-1]["payload"]["result"] == "fail"
        assert verify_b[-1]["payload"]["flaky"] is True
        receipt_b = _latest_verify_receipt(ctx_b, started_b.run_id)
        assert "observe-test" not in [g["id"] for g in receipt_b["gates"]]
        assert not obs_b.exists()

        gates_pass = [
            {"id": "enforce-test", "command": ["python3", "pass_gate.py"], "required": True},
            {"id": "observe-test", "command": ["python3", "obs_gate.py"], "mode": "observe"},
        ]
        files_pass = {
            "pass_gate.py": (
                "import json, os, time\n"
                "p = os.environ.get('AF_VERIFY_JUNIT')\n"
                "if p:\n"
                "    with open(p, 'w') as f: f.write('<testsuite tests=\"1\"><testcase name=\"p\"/></testsuite>')\n"
                f"with open({str(ord_c)!r}, 'a') as f:\n"
                "    f.write(json.dumps(['enforce-done', time.time_ns()]) + '\\n')\n"
            ),
            "obs_gate.py": (
                "import json, time\n"
                f"with open({str(ord_c)!r}, 'a') as f:\n"
                "    f.write(json.dumps(['observe-start', time.time_ns()]) + '\\n')\n"
            ),
        }
        ctx_c, started_c, _ = _setup_run(tmp_path, gates=gates_pass, gate_files=files_pass, binary=af, subdir="t6-pass")
        harness.run_af_env(
            ["continue", "--run", started_c.run_id],
            cwd=ctx_c.path,
            binary=af,
            home=ctx_c.home,
            state_root=ctx_c.state_root,
        )
        receipt_c = _latest_verify_receipt(ctx_c, started_c.run_id)
        assert receipt_c["result"] == "green"
        obs_gate_c = next(g for g in receipt_c["gates"] if g["id"] == "observe-test")
        assert obs_gate_c["outcome"] == "green"
        events = [json.loads(line) for line in ord_c.read_text(encoding="utf-8").splitlines() if line.strip()]
        assert [e[0] for e in events] == ["enforce-done", "observe-start"]
        assert events[1][1] >= events[0][1]
    finally:
        obs_a.unlink(missing_ok=True)
        enf_b.unlink(missing_ok=True)
        obs_b.unlink(missing_ok=True)
        ord_c.unlink(missing_ok=True)


def test_observe_no_rerun(tmp_path: Path):
    af = harness.default_af_bin()
    counter = Path("/dev/shm") / f"af-k30-count-{uuid.uuid4().hex}.txt"
    try:
        gates = [
            {"id": "enforce-test", "command": ["python3", "pass_gate.py"], "required": True},
            {"id": "observe-test", "command": ["python3", "fail_gate.py"], "mode": "observe"},
        ]
        gate_files = {
            "pass_gate.py": "import os\np = os.environ.get('AF_VERIFY_JUNIT')\nif p:\n    with open(p, 'w') as f: f.write('<testsuite tests=\"1\"><testcase name=\"p\"/></testsuite>')\n",
            "fail_gate.py": (
                "import pathlib, sys\n"
                f"c = pathlib.Path({str(counter)!r})\n"
                "n = int(c.read_text()) if c.exists() else 0\n"
                "c.write_text(str(n + 1))\n"
                "sys.exit(1)\n"
            ),
        }
        ctx, started, _ = _setup_run(tmp_path, gates=gates, gate_files=gate_files, binary=af, subdir="t7")
        recs_before = harness.ledger_records(ctx.common, started.run_id)
        policy_pin = next(r["payload"] for r in recs_before if r["type"] == "policy.pinned")
        assert policy_pin["verify"]["rerun_on_fail"] >= 1

        r = harness.run_af_env(
            ["continue", "--run", started.run_id],
            cwd=ctx.path,
            binary=af,
            home=ctx.home,
            state_root=ctx.state_root,
        )
        assert r.returncode in (0, 2), r.stdout + r.stderr
        assert int(counter.read_text(encoding="utf-8")) == 1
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
    finally:
        counter.unlink(missing_ok=True)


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
    assert card["observed"] == [
        {"gate": "e2e", "mode": "observe", "outcome": "fail", "flaky": None}
    ]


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

    legacy_prof = tmp_path / "t9" / "legacy.yaml"
    legacy_prof.write_text(_profile_yaml(gates, pid="legacy"), encoding="utf-8")
    decl_res = harness.run_af_env(
        ["decl", "check", "profile", str(legacy_prof)],
        cwd=ctx.path,
        binary=af,
        home=ctx.home,
        state_root=ctx.state_root,
    )
    assert decl_res.returncode == 0, decl_res.stderr
    decl_val = json.loads(decl_res.stdout)["value"]
    assert "mode" not in decl_val["gates"][0]

    refuse_base = tmp_path / "t9-refuse"
    refuse_ctx = harness.new_repo(
        refuse_base / "repo",
        files={
            ".agent-flow/team.yaml": "schema: 1\nprofile: obsonly\npolicy_envelope:\n  require_gates: refuse\n",
            ".agent-flow/profiles/obsonly.yaml": _profile_yaml(
                [{"id": "e2e", "command": ["python3", "-c", "pass"], "mode": "observe", "required": True}],
                pid="obsonly",
            ),
        },
        binary=af,
        state_root=refuse_base / "state",
        home=refuse_base / "home",
        install_args=("--ci",),
    )
    refuse_res = harness.start_run(refuse_ctx, profile=None, binary=af, check=False)
    assert refuse_res.result.returncode == 2
    assert refuse_res.report.get("refused") == "require_gates"

    pt_base = tmp_path / "t9-projtool"
    pt_ctx = harness.new_repo(
        pt_base / "repo",
        files={
            ".agent-flow/profiles/ptobs.yaml": _profile_yaml(
                [
                    {"id": "unit", "command": ["python3", "-c", "pass"], "required": True},
                    {"id": "e2e", "command": ["playwright", "test"], "mode": "observe", "required": True},
                ],
                pid="ptobs",
            ),
        },
        binary=af,
        state_root=pt_base / "state",
        home=pt_base / "home",
        install_args=("--ci",),
    )
    pt_res = harness.start_run(pt_ctx, profile="ptobs", binary=af, check=False)
    assert pt_res.result.returncode == 0, pt_res.result.stdout + pt_res.result.stderr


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
        ctx, started, ws = _prepare_run(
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
        p1b_ok, p1b_why = harness.p1b_scope_and_cwd_clear(scope_root, started.run_id, ws)
        assert p1b_ok, f"P1b: {p1b_why}"
        p2_ok, p2_why = harness.p2_no_residue(
            ctx.common, ctx.state_root, started.run_id, leader=ctx.path
        )
        assert p2_ok, f"P2: {p2_why}"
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
        run_row = next(r for r in board["runs"] if r["run"] == started.run_id)
        assert run_row["card_state"] == "CANCELLED"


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
    assert "warning" in r.stderr.lower() and "warnings" in json.loads(r.stdout)

    prof_clean = base / "prof_clean.yaml"
    prof_clean.write_text(
        "id: prof_clean\nbranching:\n  base: main\n  integration: main\npr:\n  target_branch: main\ngates:\n  - id: obs\n    command: [pytest]\n    mode: observe\n",
        encoding="utf-8",
    )
    r2 = harness.run_af_env(
        ["decl", "check", "profile", str(prof_clean)],
        cwd=ctx.path,
        binary=af,
        state_root=ctx.state_root,
        home=ctx.home,
    )
    assert r2.returncode == 0, r2.stderr
    assert r2.stderr == ""
    assert "warnings" not in json.loads(r2.stdout)
