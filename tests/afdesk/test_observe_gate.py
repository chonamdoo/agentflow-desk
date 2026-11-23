from __future__ import annotations

import hashlib
import json
import os
import shlex
import shutil
import signal
import subprocess
import sys
import threading
import time
import uuid
from pathlib import Path
from urllib.parse import quote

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


def _setup_run(
    tmp_path: Path,
    *,
    gates: list[dict] | None,
    gate_files: dict[str, str],
    binary: Path,
    subdir: str = "case",
    pid: str = PROFILE_ID,
    provision: dict | None = None,
    install_args: tuple[str, ...] = ("--ci",),
    executable_files: tuple[str, ...] = (),
) -> tuple[harness.RepoContext, harness.RunResult, Path]:
    base = tmp_path / subdir
    base.mkdir(parents=True, exist_ok=True)
    files = {".agent-flow/team.yaml": "schema: 1\npolicy_envelope:\n  verify: {rerun_on_fail: 1}\n"}
    if gates is not None:
        files[f".agent-flow/profiles/{pid}.yaml"] = _profile_yaml(gates, pid=pid, provision=provision)
    ctx = harness.new_repo(
        base / "repo",
        binary=binary,
        state_root=base / "state",
        home=base / "home",
        files=files,
        install_args=install_args,
    )
    return _prepare_run(
        ctx,
        base,
        gate_files=gate_files,
        binary=binary,
        pid=pid,
        executable_files=executable_files,
    )


def _prepare_run(
    ctx: harness.RepoContext,
    base: Path,
    *,
    gate_files: dict[str, str],
    binary: Path,
    pid: str = PROFILE_ID,
    executable_files: tuple[str, ...] = (),
) -> tuple[harness.RepoContext, harness.RunResult, Path]:
    started = harness.start_run(ctx, profile=pid, binary=binary)
    ws = Path(started.ws_path)

    spec_rel = ".agent-flow/spec.md"
    if (ws / spec_rel).is_file():
        harness.run_git(ws, "add", "-f", "--", spec_rel)
        harness.run_git(
            ws, "-c", "user.name=w", "-c", "user.email=w@e", "commit", "-q", "-m", "spec",
            commit_date=harness.DETERMINISTIC_COMMIT_DATE,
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
        if rel in executable_files:
            p.chmod(0o755)
    harness.run_git(ws, "add", "-A", "-f", "--", *sorted(gate_files.keys()))
    harness.run_git(
        ws, "-c", "user.name=w", "-c", "user.email=w@e", "commit", "-q", "-m", "work",
        commit_date=harness.DETERMINISTIC_COMMIT_DATE,
    )
    head = harness.run_git(ws, "rev-parse", "HEAD").stdout.strip()

    events = _status_events(ctx, started.run_id)
    invocation = [
        e["attributes"]["agent_flow.edge.to_invocation"] for e in events if e["name"] == "edge.taken"
    ][-1]
    board = harness.run_af_env(
        ["status", "--board", "--run", started.run_id],
        cwd=ctx.path,
        binary=ctx.binary,
        home=ctx.home,
        state_root=ctx.state_root,
    )
    assert board.returncode == 0, board.stdout + board.stderr
    row = next(row for row in json.loads(board.stdout)["runs"] if row["run"] == started.run_id)
    attempt = row["attempt"]["n"]
    plan_revs = [e for e in events if e["name"] == "plan.validated"]
    spec_revs = [e for e in events if e["name"] in ("spec.baselined", "spec.delta_confirmed")]
    assert len(plan_revs) == len(spec_revs) == 1
    handoff = {
        "schema": 1,
        "binding": {
            "invocation": invocation,
            "attempt": attempt,
            "spec_rev": 1,
            "plan_rev": 1,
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


def _status_events(ctx: harness.RepoContext, run_id: str) -> list[dict]:
    result = harness.run_af_env(
        ["status", "--run", run_id, "--watch", "--events", "--timeout", "1"],
        cwd=ctx.path,
        binary=ctx.binary,
        home=ctx.home,
        state_root=ctx.state_root,
    )
    assert result.returncode == 0 or (
        result.returncode == 1 and "status --watch: timeout after 1s at seq" in result.stderr
    ), result.stdout + result.stderr
    return [json.loads(line) for line in result.stdout.splitlines()]


def _verify_receipts(ctx: harness.RepoContext, run_id: str, events: list[dict]) -> list[dict]:
    verify_dir = ctx.common / "agent-flow" / "runs" / run_id / "verify"
    paths = [
        verify_dir / f"{e['attributes']['agent_flow.seq']}.json"
        for e in events
        if e["name"] == "evidence.verify"
    ]
    return [json.loads(path.read_text(encoding="utf-8")) for path in paths if path.is_file()]


def _latest_verify_receipt(ctx: harness.RepoContext, run_id: str) -> dict:
    done = _verify_receipts(ctx, run_id, _status_events(ctx, run_id))
    assert done, "no completed verify receipt found"
    return done[-1]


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
    enforce_gate = next(g for g in receipt["gates"] if g["id"] == "enforce-test")
    assert (enforce_gate["mode"], enforce_gate["flaky"]) == ("enforce", False)
    obs_gate = next(g for g in receipt["gates"] if g["id"] == "observe-test")
    assert obs_gate["mode"] == "observe"
    assert obs_gate["outcome"] == "fail"
    assert obs_gate["required"] is False

    events = _status_events(ctx, started.run_id)
    green = next(
        e["attributes"]["agent_flow.edge.to_invocation"]
        for e in events
        if e["name"] == "edge.taken"
        and e["attributes"].get("agent_flow.node") == "verify"
        and e["attributes"].get("agent_flow.edge.key") == "green"
    )
    assert any(
        e["attributes"].get("agent_flow.invocation") == green
        and e["attributes"].get("agent_flow.node") == "review"
        for e in events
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
    release = [iso_log.with_suffix(f".{number}") for number in (1, 2)]
    java = tmp_path / "jdk" / "bin" / "java"
    java.parent.mkdir(parents=True)
    java.write_text("#!/bin/sh\nexit 0\n", encoding="utf-8")
    java.chmod(0o755)
    gates = [
        {"id": "enforce-test", "command": ["./enforce/check"], "required": True},
        {"id": "observe-dirty-1", "command": ["./first/gradlew"], "mode": "observe", "timeout_s": 10},
        {"id": "observe-check-2", "command": ["./second/gradlew"], "mode": "observe", "timeout_s": 10},
    ]
    program = """import hashlib, json, os, pathlib, time
home = pathlib.Path(os.environ['GRADLE_USER_HOME'])
marker = home / 'init.d' / 'fixture.gradle'
entry = {
    'gate': GATE, 'cwd': os.getcwd(), 'home': os.environ['HOME'], 'tmp': os.environ['TMPDIR'],
    'gradle_home': str(home), 'cache_dirty': marker.exists(), 'dirty_exists': pathlib.Path('dirty.txt').exists(),
    'pass_sha256': hashlib.sha256(pathlib.Path('enforce/check').read_bytes()).hexdigest(),
}
if INDEX == 0:
    pathlib.Path(os.environ['AF_VERIFY_JUNIT']).write_text('<testsuite tests="1"><testcase name="test_flag"/></testsuite>')
if INDEX == 1:
    pathlib.Path('dirty.txt').write_text('untracked')
    with open('enforce/check', 'a') as f: f.write('\\nDIRTY = True\\n')
if INDEX:
    with open(LOG) as f: enforce_home = pathlib.Path(json.loads(f.readline())['gradle_home'])
    try:
        (enforce_home / 'observe-write').write_text('unexpected access')
    except PermissionError:
        entry['shared_cache_writable'] = False
    else:
        entry['shared_cache_writable'] = True
marker.write_text('gate cache data')
with open(LOG, 'a') as f: f.write(json.dumps(entry) + '\\n')
if INDEX:
    while not pathlib.Path(RELEASE).exists():
        time.sleep(0.02)
"""
    gate_files = {}
    for index, gate in enumerate(gates):
        rel = gate["command"][0].removeprefix("./")
        gate_files[rel] = (
            "#!/usr/bin/python3\n"
            f"INDEX = {index}\nGATE = {gate['id']!r}\nLOG = {str(iso_log)!r}\n"
            f"RELEASE = {str(release[index - 1])!r}\n{program}"
        )

    def entries_from_log() -> list[dict]:
        if not iso_log.exists():
            return []
        data = iso_log.read_text(encoding="utf-8")
        return [json.loads(line) for line in data.split("\n")[:-1]]

    options = {
        "gates": gates, "gate_files": gate_files, "provision": {"gradle": {}},
        "install_args": ("--ci", "--toolchain", f"java={java.parent.parent}"),
        "executable_files": tuple(gate_files),
    }
    try:
        ctx, started, ws = _setup_run(tmp_path, binary=af, subdir="t3", **options)
        sha = harness.run_git(ws, "rev-parse", "HEAD").stdout.strip()
        committed_tree = harness.run_git(ws, "rev-parse", "HEAD^{tree}").stdout.strip()
        committed_pass_sha = hashlib.sha256((ws / "enforce" / "check").read_bytes()).hexdigest()
        outputs = []
        worker = threading.Thread(target=lambda: outputs.append(harness.run_af_env(
            ["continue", "--run", started.run_id],
            cwd=ctx.path, binary=af, home=ctx.home, state_root=ctx.state_root, timeout=30.0,
        )))
        worker.start()
        try:
            for number, ack in enumerate(release, start=1):
                def ready() -> tuple[bool, str]:
                    return len(entries_from_log()) > number, f"waiting for observe gate {number}"
                harness.wait_until(ready, timeout_s=8.0, interval_s=0.02)
                entries = entries_from_log()
                shared = Path(entries[0]["cwd"])
                disposable = Path(entries[number]["cwd"])
                git_env = {
                    "GIT_WORK_TREE": str(disposable),
                    "GIT_DIR": str(disposable.parent / "ctl" / "git"),
                    "GIT_ALTERNATE_OBJECT_DIRECTORIES": str(ctx.common / "objects"),
                }
                head = harness.run_git(disposable, "rev-parse", "HEAD", env=git_env)
                assert head.returncode == 0 and head.stdout.strip() == sha, head
                shared_env = {
                    **git_env,
                    "GIT_WORK_TREE": str(shared),
                    "GIT_DIR": str(shared.parent / "ctl" / "git"),
                    "GIT_INDEX_FILE": str(tmp_path / f"shared-index-{number}"),
                }
                indexed = harness.run_git(shared, "read-tree", sha, env=shared_env)
                assert indexed.returncode == 0, indexed.stderr
                status = harness.run_git(shared, "status", "--porcelain", "--untracked-files=all", env=shared_env)
                assert status.returncode == 0 and not status.stdout, status
                if number == 1:
                    assert (disposable / "dirty.txt").is_file()
                    assert hashlib.sha256((disposable / "enforce" / "check").read_bytes()).hexdigest() != committed_pass_sha
                ack.touch()
        finally:
            for ack in release:
                ack.touch()
            worker.join(timeout=30.0)
        assert not worker.is_alive() and len(outputs) == 1
        assert outputs[0].returncode in (0, 2), outputs[0].stdout + outputs[0].stderr
        receipt = _latest_verify_receipt(ctx, started.run_id)
        assert (receipt["result"], receipt["sha"], receipt["tree_hash"]) == ("green", sha, committed_tree)
        assert [g["outcome"] for g in receipt["gates"]] == ["green", "green", "green"]

        entries = entries_from_log()
        assert [e["gate"] for e in entries] == [g["id"] for g in gates]
        for key in ("cwd", "home", "tmp", "gradle_home"):
            assert len({entry[key] for entry in entries}) == 3, key
        for entry in entries[1:]:
            assert Path(entry["gradle_home"]).is_relative_to(Path(entry["home"]) / "cache")
            assert not entry["cache_dirty"]
            assert not entry["shared_cache_writable"]
            assert not entry["dirty_exists"]
            assert entry["pass_sha256"] == committed_pass_sha
            assert not Path(entry["cwd"]).parent.exists()
        assert not (ws / "dirty.txt").exists()
        assert hashlib.sha256((ws / "enforce" / "check").read_bytes()).hexdigest() == committed_pass_sha
        assert list((ctx.state_root / "verify").glob(f"*/{started.run_id}/**/*-disp*")) == []

        af_seam = harness.seam_af_bin()
        ctx_dis, started_dis, _ = _setup_run(tmp_path, binary=af_seam, subdir="t3-dis", **options)
        harness.run_af_env(
            ["continue", "--run", started_dis.run_id],
            cwd=ctx_dis.path, binary=af_seam, home=ctx_dis.home, state_root=ctx_dis.state_root,
            env={"AF_TEST_DISABLE": "disposable_checkout"},
        )
        receipt_dis = _latest_verify_receipt(ctx_dis, started_dis.run_id)
        assert (receipt_dis["result"], receipt_dis["reason"]) == ("invalid", "checkout_changed")
    finally:
        iso_log.unlink(missing_ok=True)
        for ack in release:
            ack.unlink(missing_ok=True)

    pref_base = tmp_path / "t3-prefetch"
    pref_base.mkdir(parents=True, exist_ok=True)
    pref_java = pref_base / "jdk" / "bin" / "java"
    pref_java.parent.mkdir(parents=True)
    pref_java.write_text("#!/bin/sh\nexit 0\n", encoding="utf-8")
    pref_java.chmod(0o755)
    base_gradlew = (
        "#!/usr/bin/python3\n"
        "import os, pathlib, sys\n"
        "home = pathlib.Path(os.environ['GRADLE_USER_HOME'])\n"
        "marker = home / 'prefetch-marker'\n"
        "if not marker.exists():\n"
        "    marker.write_text(f'from-base:{sys.argv[1]}')\n"
        "    sys.exit(3)\n"
        "sys.exit(0)\n"
    )
    pref_gates = [
        {"id": "enforce-gradle", "command": ["./gradlew", "enforceTask"], "required": True},
        {"id": "e2e", "command": ["./gradlew", "e2eTest"], "mode": "observe", "timeout_s": 10},
    ]
    pref_ctx = harness.new_repo(
        pref_base / "repo",
        binary=af,
        state_root=pref_base / "state",
        home=pref_base / "home",
        files={
            ".agent-flow/team.yaml": "schema: 1\npolicy_envelope:\n  verify: {rerun_on_fail: 1}\n",
            ".agent-flow/profiles/k30pref.yaml": _profile_yaml(
                pref_gates, pid="k30pref", provision={"gradle": {"prefetch": True}},
            ),
            "gradlew": base_gradlew,
        },
        install=False,
    )
    (pref_ctx.path / "gradlew").chmod(0o755)
    harness.run_git(pref_ctx.path, "add", "gradlew")
    harness.run_git(
        pref_ctx.path,
        "-c",
        "user.name=t",
        "-c",
        "user.email=t@e",
        "commit",
        "-q",
        "--amend",
        "--no-edit",
    )
    base_oid = harness.run_git(pref_ctx.path, "rev-parse", "HEAD").stdout.strip()
    inst = harness.run_af_env(
        ["install", "--ci", "--toolchain", f"java={pref_java.parent.parent}"],
        cwd=pref_ctx.path,
        binary=af,
        state_root=pref_ctx.state_root,
        home=pref_ctx.home,
    )
    assert inst.returncode == 0, inst.stdout + inst.stderr
    pref_files = {
        "gradlew": (
            "#!/usr/bin/python3\n"
            "import os, pathlib, sys\n"
            "home = pathlib.Path(os.environ['GRADLE_USER_HOME'])\n"
            "marker = home / 'prefetch-marker'\n"
            "if not marker.exists():\n"
            "    marker.write_text(f'from-agent:{sys.argv[1]}')\n"
            "    sys.exit(4)\n"
            "if marker.read_text() != f'from-base:{sys.argv[1]}':\n"
            "    sys.exit(5)\n"
            "sys.exit(0)\n"
        ),
    }
    pref_ctx, pref_started, _ = _prepare_run(
        pref_ctx,
        pref_base,
        gate_files=pref_files,
        binary=af,
        pid="k30pref",
        executable_files=("gradlew",),
    )
    pref_res = harness.run_af_env(
        ["continue", "--run", pref_started.run_id],
        cwd=pref_ctx.path,
        binary=af,
        home=pref_ctx.home,
        state_root=pref_ctx.state_root,
    )
    assert pref_res.returncode in (0, 2), pref_res.stdout + pref_res.stderr
    pref_receipt = _latest_verify_receipt(pref_ctx, pref_started.run_id)
    assert pref_receipt["result"] == "green", pref_receipt
    enf_prefetch = pref_receipt["provisioning"]["gradle"]["prefetch"]
    assert enf_prefetch["result"] == "ran"
    assert enf_prefetch["base"] == base_oid
    assert enf_prefetch["gates"] == [{"id": "enforce-gradle", "exit_code": 3, "timed_out": False}]
    obs_pref_gate = next(g for g in pref_receipt["gates"] if g["id"] == "e2e")
    assert obs_pref_gate["mode"] == "observe"
    assert obs_pref_gate["outcome"] == "green"
    assert obs_pref_gate["exit_code"] == 0
    prefetch_info = obs_pref_gate["provisioning"]["gradle"]["prefetch"]
    assert prefetch_info["result"] == "ran"
    assert prefetch_info["base"] == base_oid
    assert prefetch_info["gates"] == [{"id": "e2e", "exit_code": 3, "timed_out": False}]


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
    af_seam = harness.seam_af_bin()
    gate_files_exit = {
        "pass_gate.py": "import os\np = os.environ.get('AF_VERIFY_JUNIT')\nif p:\n    with open(p, 'w') as f: f.write('<testsuite tests=\"1\"><testcase name=\"p\"/></testsuite>')\n",
        "pytest/__init__.py": "",
        "pytest/__main__.py": "raise SystemExit(0)\n",
    }
    for case, mode, required, expected, binary, env in [
        ("observe", "observe", False, "green", af, {}),
        ("optional", "enforce", False, "error", af, {}),
        ("disabled", "observe", False, "error", af_seam, {"AF_TEST_DISABLE": "observe_mode"}),
    ]:
        gates = [
            {"id": "enforce-test", "command": ["python3", "pass_gate.py"], "required": True},
            {"id": "receipt-test", "command": ["python3", "-m", "pytest"], "mode": mode, "required": required},
        ]
        ctx, started, _ = _setup_run(
            tmp_path, gates=gates, gate_files=gate_files_exit, binary=binary,
            subdir=f"t5-exit-{case}", provision={"packages": ["pytest"]},
        )
        result = harness.run_af_env(
            ["continue", "--run", started.run_id],
            cwd=ctx.path, binary=binary, home=ctx.home, state_root=ctx.state_root, env=env,
        )
        assert result.returncode in (0, 2), result.stdout + result.stderr
        receipt = _latest_verify_receipt(ctx, started.run_id)
        assert receipt["result"] == expected, (case, receipt)
        assert receipt["reason"] == ("gate_error" if expected == "error" else None)
        gate = next(g for g in receipt["gates"] if g["id"] == "receipt-test")
        if case == "observe":
            assert (gate["mode"], gate["flaky"]) == ("observe", None)
        else:
            assert "mode" not in gate and "flaky" not in gate
        assert gate["required"] is False
        assert (gate["outcome"], gate["reason"]) == ("error", "no_receipt")
        assert (gate["exit_code"], gate["signal"], gate["timed_out"]) == (0, None, False)
        assert gate["junit_source"] is None

    gate_files_killed = {
        "pass_gate.py": "import os\np = os.environ.get('AF_VERIFY_JUNIT')\nif p:\n    with open(p, 'w') as f: f.write('<testsuite tests=\"1\"><testcase name=\"p\"/></testsuite>')\n",
        "pytest/__init__.py": "",
        "pytest/__main__.py": "import os, signal\nos.kill(os.getpid(), signal.SIGKILL)\n",
    }
    for case, mode, required, expected_stack, expected_req, binary, env in [
        ("observe", "observe", True, "green", False, af, {}),
        ("optional", "enforce", False, "green", False, af, {}),
        ("disabled", "observe", True, "fail", True, af_seam, {"AF_TEST_DISABLE": "observe_mode"}),
    ]:
        gates = [
            {"id": "enforce-test", "command": ["python3", "pass_gate.py"], "required": True},
            {"id": "receipt-test", "command": ["python3", "-m", "pytest"], "mode": mode, "required": required},
        ]
        ctx, started, _ = _setup_run(
            tmp_path, gates=gates, gate_files=gate_files_killed, binary=binary,
            subdir=f"t5-killed-{case}", provision={"packages": ["pytest"]},
        )
        result = harness.run_af_env(
            ["continue", "--run", started.run_id],
            cwd=ctx.path, binary=binary, home=ctx.home, state_root=ctx.state_root, env=env,
        )
        assert result.returncode in (0, 2), result.stdout + result.stderr
        receipt = _latest_verify_receipt(ctx, started.run_id)
        assert receipt["result"] == expected_stack, (case, receipt)
        assert receipt["reason"] is None
        gate = next(g for g in receipt["gates"] if g["id"] == "receipt-test")
        if case == "observe":
            assert gate["mode"] == "observe"
        else:
            assert "mode" not in gate and "flaky" not in gate
        assert gate["required"] is expected_req
        assert (gate["outcome"], gate["reason"]) == ("fail", "signal_9")
        assert (gate["exit_code"], gate["signal"], gate["timed_out"]) == (None, signal.SIGKILL, False)
        assert gate["junit_source"] is None
        if case == "observe":
            assert gate["flaky"] is None
            assert len(_verify_receipts(ctx, started.run_id, _status_events(ctx, started.run_id))) == 1

    fifo_gates = [
        {"id": "enforce-test", "command": ["python3", "pass_gate.py"], "required": True},
        {"id": "observe-fifo", "command": ["python3", "fifo_gate.py"], "mode": "observe", "timeout_s": 5},
    ]
    fifo_files = {
        "pass_gate.py": "import os\np = os.environ.get('AF_VERIFY_JUNIT')\nif p:\n    with open(p, 'w') as f: f.write('<testsuite tests=\"1\"><testcase name=\"p\"/></testsuite>')\n",
        "fifo_gate.py": "import os\nos.mkfifo(os.environ['AF_VERIFY_JUNIT'])\n",
    }
    ctx_fifo, started_fifo, _ = _setup_run(
        tmp_path, gates=fifo_gates, gate_files=fifo_files, binary=af, subdir="t5-fifo",
    )
    res_fifo = harness.run_af_env(
        ["continue", "--run", started_fifo.run_id],
        cwd=ctx_fifo.path,
        binary=af,
        home=ctx_fifo.home,
        state_root=ctx_fifo.state_root,
        timeout=20.0,
    )
    assert res_fifo.returncode in (0, 2), res_fifo.stdout + res_fifo.stderr
    receipt_fifo = _latest_verify_receipt(ctx_fifo, started_fifo.run_id)
    assert receipt_fifo["result"] == "green"
    assert receipt_fifo["reason"] is None
    obs_fifo = next(g for g in receipt_fifo["gates"] if g["id"] == "observe-fifo")
    assert obs_fifo["mode"] == "observe"
    assert (obs_fifo["outcome"], obs_fifo["reason"]) == ("error", "no_receipt")
    assert (obs_fifo["exit_code"], obs_fifo["signal"], obs_fifo["timed_out"]) == (0, None, False)
    assert obs_fifo["junit_source"] is None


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
        assert (receipt_a["gates"][0]["mode"], receipt_a["gates"][0]["flaky"]) == ("enforce", False)
        assert all(
            "observed" not in record["payload"]
            for record in harness.ledger_records(ctx_a.common, started_a.run_id)
            if record["type"] == "evidence.verify"
        )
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
        receipt_b = _latest_verify_receipt(ctx_b, started_b.run_id)
        assert receipt_b["result"] == "fail"
        assert receipt_b["flaky"] is True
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

        ord_c.unlink()
        af_seam = harness.seam_af_bin()
        ctx_dis, started_dis, _ = _setup_run(
            tmp_path, gates=gates_pass, gate_files=files_pass, binary=af_seam, subdir="t6-order-disabled",
        )
        harness.run_af_env(
            ["continue", "--run", started_dis.run_id],
            cwd=ctx_dis.path, binary=af_seam, home=ctx_dis.home, state_root=ctx_dis.state_root,
            env={"AF_TEST_DISABLE": "observe_order"},
        )
        receipt_dis = _latest_verify_receipt(ctx_dis, started_dis.run_id)
        assert receipt_dis["result"] == "green"
        assert next(g for g in receipt_dis["gates"] if g["id"] == "observe-test")["mode"] == "observe"
        events = [json.loads(line) for line in ord_c.read_text(encoding="utf-8").splitlines()]
        assert [e[0] for e in events] == ["observe-start", "enforce-done"]

        ord_c.unlink()
        files_dirty = dict(files_pass)
        files_dirty["pass_gate.py"] += "open('pass_gate.py', 'a').write('DIRTY = True\\n')\n"
        ctx_dirty, started_dirty, _ = _setup_run(
            tmp_path, gates=gates_pass, gate_files=files_dirty, binary=af, subdir="t6-dirty",
        )
        harness.run_af_env(
            ["continue", "--run", started_dirty.run_id],
            cwd=ctx_dirty.path, binary=af, home=ctx_dirty.home, state_root=ctx_dirty.state_root,
        )
        receipt_dirty = _latest_verify_receipt(ctx_dirty, started_dirty.run_id)
        assert (receipt_dirty["result"], receipt_dirty["reason"]) == ("invalid", "checkout_changed")
        assert [(g["id"], g["exit_code"], g["outcome"]) for g in receipt_dirty["gates"]] == [
            ("enforce-test", 0, "green")
        ]
        events = [json.loads(line) for line in ord_c.read_text(encoding="utf-8").splitlines()]
        assert [e[0] for e in events] == ["enforce-done"]

        ord_c.unlink()
        java = tmp_path / "order-jdk" / "bin" / "java"
        java.parent.mkdir(parents=True)
        java.write_text(
            "#!/bin/sh\n"
            f"case \"$PWD\" in *-disp-*) printf '%s\\n' java >> {str(ord_c)!r}; exit 1;; esac\n"
            "echo 'java fixture'\n"
        )
        java.chmod(0o755)
        uv = tmp_path / "order-toolchain" / "uv"
        uv.parent.mkdir()
        uv.write_text(
            f"#!/bin/sh\nif [ \"$1\" = --version ]; then echo 'uv fixture'; exit 0; fi\n"
            f"case \"$PWD\" in *-disp-*) printf '%s\\n' uv >> {str(ord_c)!r}; exit 1;; esac\n"
        )
        uv.chmod(0o755)
        node_root = tmp_path / "order-node"
        node = node_root / "bin" / "node"
        node.parent.mkdir(parents=True)
        node.write_text(
            "#!/bin/sh\n"
            "if [ \"$1\" = --version ] || [ \"$1\" = -v ]; then echo 'v22.0.0'; exit 0; fi\n"
            "if [ \"$1\" = -e ] && [ \"$2\" = 0 ]; then exit 0; fi\n"
            "if [ \"$2\" != ci ]; then exit 99; fi\n"
            f"case \"$PWD\" in *-disp-*) printf '%s\\n' npm >> {str(ord_c)!r}; exit 1;; esac\n"
        )
        node.chmod(0o755)
        npm_bin = node_root / "lib" / "node_modules" / "npm" / "bin"
        npm_bin.mkdir(parents=True)
        for cli in ("npm-cli.js", "npx-cli.js"):
            (npm_bin / cli).touch()
        observers = [
            {"id": "uv", "command": ["uv", "run", "pytest"], "mode": "observe"},
            {"id": "npm", "command": ["npx", "playwright", "test"], "mode": "observe"},
            {"id": "java", "command": ["./gradlew"], "mode": "observe"},
        ]
        prep_files = {
            "uv.lock": "version = 1\n",
            "package-lock.json": json.dumps({"lockfileVersion": 3, "packages": {"": {}}}),
            "gradlew": "#!/bin/sh\nexit 99\n",
            "required.sh": "#!/bin/sh\nexec \"$@\"\n",
        }
        for name, required_code, expected_order in [
            ("failed", 1, ["required", "required"]),
            ("green", 0, ["required", "uv", "npm", "java"]),
            ("opaque", 0, ["required", "uv", "npm", "java"]),
        ]:
            command = [
                "python3", "-c",
                f"with open({str(ord_c)!r}, 'a') as log: log.write('required\\n')\n"
                f"raise SystemExit({required_code})",
            ]
            if name == "opaque":
                command = ["./required.sh", "/bin/sh", "-c", f"echo required >> {str(ord_c)!r}"]
            prep_gates = [{"id": "required", "command": command, "required": True}, *observers]
            ctx_prep, started_prep, _ = _setup_run(
                tmp_path, gates=prep_gates, gate_files=prep_files, binary=af, subdir=f"t6-prep-{name}",
                provision={"gradle": {}}, executable_files=("gradlew", "required.sh"),
                install_args=(
                    "--ci", "--toolchain", f"uv={uv}", "--toolchain", f"node={node}",
                    "--toolchain", f"java={java.parent.parent}",
                ),
            )
            continued = harness.run_af_env(
                ["continue", "--run", started_prep.run_id],
                cwd=ctx_prep.path, binary=af, home=ctx_prep.home, state_root=ctx_prep.state_root,
            )
            assert continued.returncode in (0, 2), continued.stdout + continued.stderr
            receipt_prep = _latest_verify_receipt(ctx_prep, started_prep.run_id)
            assert receipt_prep["result"] == ("fail" if required_code else "green"), receipt_prep
            assert receipt_prep["provisioning"]["kind"] == "uv_lock"
            assert receipt_prep["provisioning"]["npm"]["result"] == "ok"
            assert receipt_prep["toolchain_probe"]["result"] == "ok"
            assert ord_c.read_text(encoding="utf-8").splitlines() == expected_order
            gates_observed = {g["id"]: g for g in receipt_prep["gates"] if g["mode"] == "observe"}
            if required_code:
                assert not gates_observed
            else:
                assert {name: (g["outcome"], g["reason"]) for name, g in gates_observed.items()} == {
                    "uv": ("unavailable", "provisioning_failed"),
                    "npm": ("unavailable", "provisioning_failed"),
                    "java": ("unavailable", "toolchain_unreadable"),
                }
            ord_c.unlink()

        unpinned_uv_gates = [
            {"id": "required", "command": ["python3", "-c", "import sys; sys.exit(0)"], "required": True},
            {"id": "uv-obs", "command": ["pytest", "--version"], "mode": "observe"},
        ]
        ctx_uv, started_uv, _ = _setup_run(
            tmp_path,
            gates=unpinned_uv_gates,
            gate_files={"README.md": "changed\n"},
            binary=af,
            subdir="t6-stdlib-uv-unpinned",
            install_args=("--ci", "--toolchain", f"java={java.parent.parent}"),
        )
        res_uv = harness.run_af_env(
            ["continue", "--run", started_uv.run_id],
            cwd=ctx_uv.path,
            binary=af,
            home=ctx_uv.home,
            state_root=ctx_uv.state_root,
        )
        assert res_uv.returncode in (0, 2), res_uv.stdout + res_uv.stderr
        rec_uv = _latest_verify_receipt(ctx_uv, started_uv.run_id)
        assert rec_uv["result"] == "green", rec_uv
        assert rec_uv["provisioning"]["kind"] == "none"
        uv_obs = next(g for g in rec_uv["gates"] if g["id"] == "uv-obs")
        assert (uv_obs["outcome"], uv_obs["reason"]) == ("unavailable", "undeclared_project_tool")

        nested_log = Path("/dev/shm") / f"af-k30-nested-{uuid.uuid4().hex}.log"
        try:
            nested_java = tmp_path / "nested-jdk" / "bin" / "java"
            nested_java.parent.mkdir(parents=True)
            nested_java.write_text(
                f"#!/bin/sh\nif [ \"$1\" = --version ] || [ \"$1\" = -version ]; then echo 'java fixture'; exit 0; fi\n"
                f"printf '%s\\n' java >> {str(nested_log)!r}\nexit 0\n",
                encoding="utf-8",
            )
            nested_java.chmod(0o755)
            nested_files = {
                "obs.sh": "#!/bin/sh\nexec ./scripts/run-gradle.sh e2eTest\n",
                "scripts/run-gradle.sh": "#!/bin/sh\nexec ./gradlew \"$@\"\n",
                "gradlew": f"#!/bin/sh\nprintf '%s\\n' gradlew >> {str(nested_log)!r}\nexit 1\n",
            }
            for tag, req_code, want_log in [
                ("fail", 1, ["required", "required"]),
                ("pass", 0, ["required", "gradlew"]),
            ]:
                nested_gates = [
                    {
                        "id": "required",
                        "command": [
                            "python3",
                            "-c",
                            f"import pathlib\nwith open({str(nested_log)!r}, 'a') as f: f.write('required\\n')\nraise SystemExit({req_code})",
                        ],
                        "required": True,
                    },
                    {"id": "obs", "command": ["./obs.sh"], "mode": "observe"},
                ]
                ctx_n, started_n, _ = _setup_run(
                    tmp_path,
                    gates=nested_gates,
                    gate_files=nested_files,
                    binary=af,
                    subdir=f"t6-nested-jvm-{tag}",
                    provision={"gradle": {}},
                    install_args=("--ci", "--toolchain", f"java={nested_java.parent.parent}"),
                    executable_files=("obs.sh", "scripts/run-gradle.sh", "gradlew"),
                )
                res_n = harness.run_af_env(
                    ["continue", "--run", started_n.run_id],
                    cwd=ctx_n.path,
                    binary=af,
                    home=ctx_n.home,
                    state_root=ctx_n.state_root,
                )
                assert res_n.returncode in (0, 2), res_n.stdout + res_n.stderr
                rec_n = _latest_verify_receipt(ctx_n, started_n.run_id)
                assert rec_n["result"] == ("fail" if req_code else "green"), rec_n
                assert rec_n["toolchain_probe"]["result"] == "ok"
                assert nested_log.read_text(encoding="utf-8").splitlines() == want_log
                nested_log.unlink()
        finally:
            nested_log.unlink(missing_ok=True)

        npm_wrap_gates = [
            {"id": "unit-wrap", "command": ["./run.sh"], "required": True},
            {"id": "obs-pw", "command": ["npx", "playwright", "test"], "mode": "observe"},
        ]
        npm_wrap_files = {
            "package-lock.json": json.dumps({"lockfileVersion": 3, "packages": {"": {}}}),
            "run.sh": "#!/bin/sh\nexec ./scripts/check.sh\n",
            "scripts/check.sh": "#!/bin/sh\nexec npm test\n",
        }
        ctx_nw, started_nw, _ = _setup_run(
            tmp_path,
            gates=npm_wrap_gates,
            gate_files=npm_wrap_files,
            binary=af,
            subdir="t6-enforce-npm-wrapper",
            executable_files=("run.sh", "scripts/check.sh"),
        )
        res_nw = harness.run_af_env(
            ["continue", "--run", started_nw.run_id],
            cwd=ctx_nw.path,
            binary=af,
            home=ctx_nw.home,
            state_root=ctx_nw.state_root,
        )
        assert res_nw.returncode in (0, 2), res_nw.stdout + res_nw.stderr
        rec_nw = _latest_verify_receipt(ctx_nw, started_nw.run_id)
        assert rec_nw["provisioning"]["kind"] == "npm_lock", rec_nw
    finally:
        obs_a.unlink(missing_ok=True)
        enf_b.unlink(missing_ok=True)
        obs_b.unlink(missing_ok=True)
        ord_c.unlink(missing_ok=True)


@pytest.mark.parametrize("mode", ["enforce", "enforce-with-observe", "observe"])
def test_wrapper_keeps_locked_tools(tmp_path: Path, mode: str):
    af = harness.default_af_bin()
    uv = tmp_path / "uv"
    uv.write_text(
        "#!/bin/sh\n"
        "if [ \"$1\" = --version ]; then echo 'uv fixture'; exit 0; fi\n"
        "if [ \"$1\" != sync ]; then exit 99; fi\n"
        "/bin/mkdir -p .venv/bin\n"
        "printf '#!/bin/sh\\nprintf locked-pytest\\n' > .venv/bin/pytest\n"
        "/bin/chmod +x .venv/bin/pytest\n",
    )
    uv.chmod(0o755)
    gates = [{
        "id": "unit",
        "command": ["python3", "-c", "import subprocess; subprocess.run(['pytest'], check=True)"],
        "required": True,
    }]
    if mode == "observe":
        gates[0]["mode"] = "observe"
        del gates[0]["required"]
    elif mode == "enforce-with-observe":
        gates.append({"id": "e2e", "command": ["python3", "-c", "pass"], "mode": "observe"})
    ctx, started, _ = _setup_run(
        tmp_path, gates=gates, gate_files={"uv.lock": "version = 1\n"}, binary=af,
        install_args=("--ci", "--toolchain", f"uv={uv}"),
    )
    result = harness.run_af_env(
        ["continue", "--run", started.run_id], cwd=ctx.path, binary=af,
        home=ctx.home, state_root=ctx.state_root,
    )
    assert result.returncode in (0, 2), result.stdout + result.stderr
    receipt = _latest_verify_receipt(ctx, started.run_id)
    assert receipt["result"] == "green", receipt
    wrapper = receipt["gates"][0]
    assert (wrapper["id"], wrapper["outcome"], wrapper["exit_code"]) == ("unit", "green", 0)
    assert wrapper["stdout"] == "locked-pytest"
    if mode == "observe":
        assert wrapper["mode"] == "observe"
        assert wrapper["provisioning"]["kind"] == "uv_lock"
        assert receipt["provisioning"]["kind"] == "none"
        assert "VIRTUAL_ENV" not in receipt["env_keys"]
    else:
        if mode == "enforce-with-observe":
            assert (wrapper["mode"], wrapper["flaky"]) == ("enforce", False)
        else:
            assert "mode" not in wrapper and "flaky" not in wrapper
        assert receipt["provisioning"]["kind"] == "uv_lock"


def test_observe_node_wrapper_keeps_locked_tools(tmp_path: Path):
    af = harness.default_af_bin()
    real_node = shutil.which("node")
    assert real_node is not None
    node_root = tmp_path / "node-tool"
    node = node_root / "bin" / "node"
    node.parent.mkdir(parents=True)
    fixture_node = node.with_name("node-real")
    shutil.copy2(real_node, fixture_node)
    node.write_text(
        "#!/bin/sh\n"
        "case \"$1\" in\n"
        "*/npm-cli.js)\n"
        "  [ \"$2\" = ci ] || exit 99\n"
        "  /bin/mkdir -p node_modules/.bin\n"
        "  printf '#!/bin/sh\\nprintf locked-playwright\\n' > node_modules/.bin/playwright\n"
        "  /bin/chmod +x node_modules/.bin/playwright\n"
        "  ;;\n"
        f"*) exec {shlex.quote(str(fixture_node))} \"$@\" ;;\n"
        "esac\n",
        encoding="utf-8",
    )
    node.chmod(0o755)
    npm_bin = node_root / "lib" / "node_modules" / "npm" / "bin"
    npm_bin.mkdir(parents=True)
    for cli in ("npm-cli.js", "npx-cli.js"):
        (npm_bin / cli).touch()

    gates = [{
        "id": "unit",
        "command": [
            "node", "-e",
            "require('node:child_process').execFileSync('playwright', {stdio: 'inherit'})",
        ],
        "mode": "observe",
    }]
    ctx, started, _ = _setup_run(
        tmp_path, gates=gates,
        gate_files={"package-lock.json": json.dumps({"lockfileVersion": 3, "packages": {"": {}}})},
        binary=af, install_args=("--ci", "--toolchain", f"node={node}"),
    )
    result = harness.run_af_env(
        ["continue", "--run", started.run_id], cwd=ctx.path, binary=af,
        home=ctx.home, state_root=ctx.state_root,
    )
    assert result.returncode in (0, 2), result.stdout + result.stderr
    receipt = _latest_verify_receipt(ctx, started.run_id)
    assert receipt["result"] == "green", receipt
    assert receipt["provisioning"]["kind"] == "none"
    wrapper = receipt["gates"][0]
    assert (wrapper["id"], wrapper["mode"], wrapper["outcome"]) == ("unit", "observe", "green")
    assert wrapper["stdout"] == "locked-playwright"
    assert wrapper["provisioning"]["kind"] == "npm_lock"


@pytest.mark.parametrize(("entrypoint", "mode"), [
    ("inline", "observe"), ("file", "observe"), ("file", "enforce"),
])
def test_observe_node_wrapper_keeps_locked_uv_tools(tmp_path: Path, entrypoint: str, mode: str):
    af = harness.default_af_bin()
    node = shutil.which("node")
    assert node is not None
    uv = tmp_path / "uv"
    uv.write_text(
        "#!/bin/sh\n"
        "if [ \"$1\" = --version ]; then echo 'uv fixture'; exit 0; fi\n"
        "[ \"$1\" = sync ] && [ \"$2\" = --frozen ] || exit 99\n"
        "/bin/mkdir -p .venv/bin\n"
        "printf '#!/bin/sh\\nprintf locked-ruff\\n' > .venv/bin/ruff\n"
        "/bin/chmod +x .venv/bin/ruff\n",
        encoding="utf-8",
    )
    uv.chmod(0o755)
    source = "require('node:child_process').execFileSync('ruff', ['--version'], {stdio: 'inherit'})"
    gate_files = {"uv.lock": "version = 1\n"}
    if entrypoint == "file":
        gate_files["gate.cjs"] = source
    command = ["node", "gate.cjs"] if entrypoint == "file" else ["node", "-e", source]
    gates = [{"id": "lint", "command": command, "mode": mode}]
    ctx, started, _ = _setup_run(
        tmp_path, gates=gates, gate_files=gate_files, binary=af,
        install_args=("--ci", "--toolchain", f"node={node}", "--toolchain", f"uv={uv}"),
    )
    result = harness.run_af_env(
        ["continue", "--run", started.run_id], cwd=ctx.path, binary=af,
        home=ctx.home, state_root=ctx.state_root,
    )
    assert result.returncode in (0, 2), result.stdout + result.stderr
    receipt = _latest_verify_receipt(ctx, started.run_id)
    assert receipt["result"] == "green", receipt
    lint = receipt["gates"][0]
    assert (lint["id"], lint["outcome"]) == ("lint", "green"), lint
    assert lint["stdout"] == "locked-ruff"
    if mode == "observe":
        assert lint["mode"] == "observe"
        assert lint["provisioning"]["kind"] == "uv_lock"
        assert receipt["provisioning"]["kind"] == "none"
    else:
        assert "mode" not in lint and "flaky" not in lint
        assert "provisioning" not in lint
        assert receipt["provisioning"]["kind"] == "uv_lock"


@pytest.mark.parametrize("node_args", [
    ["-r", "node:path", "-e"],
    ["--require", "node:path", "--eval"],
    ["--input-type=commonjs", "--require=node:path", "--eval="],
    ["-r", "node:path", "-pe"],
    ["--trace-deprecation", "-r", "node:path", "-e"],
    ["--trace-exit", "--require", "node:path", "-e"],
    ["--no-trace_exit", "--title", "k30-observe", "--unhandled-rejections", "strict",
     "--max-old-space-size=128", "--require=node:path", "--eval="],
    ["--pending_deprecation", "-e", "{source}", "--trace-deprecation", "-r", "node:path"],
    ["--conditions=development", "-r", "node:path", "-e"],
    ["-e", "{source}", "--conditions", "development", "-r", "node:path"],
    ["--title=k30-observe", "--require=node:path", "--eval="],
    ["--preserve-symlinks", "--require=node:path", "-e"],
    ["--preserve-symlinks", "--require=node:path", "{file}"],
    ["--preserve-symlinks-main", "--require=node:path", "-e"],
    ["--preserve-symlinks-main", "--require=node:path", "{file}"],
    ["--no-global-search-paths", "--require=node:path", "-e"],
    ["--no-global-search-paths", "--require=node:path", "{file}"],
    ["--trace-sigint", "--title", "k30-observe", "--require=node:path", "-e"],
    ["--experimental-vm-modules", "--require", "node:path", "{file}"],
    ["--no-strip-types", "--input-type=commonjs", "--eval="],
    ["--trace-sigint", "--experimental-vm-modules", "--no-strip-types", "--", "{file}"],
    ["--test"],
    ["--preserve-symlinks", "--test"],
])
def test_observe_node_preload_uses_uv_lock(tmp_path: Path, node_args: list[str]):
    af = harness.default_af_bin()
    node = shutil.which("node")
    uv = shutil.which("uv")
    assert node and uv, "Node and uv are required"
    source = (
        "require('node:child_process').execFileSync('python', ['-c', "
        "'import os, sys; assert os.path.samefile(os.environ[\"VIRTUAL_ENV\"], sys.prefix); "
        "assert not os.path.samefile(sys.prefix, sys.base_prefix); "
        "print(\"locked-python\")'], {stdio: 'inherit'}); 'node-finished'"
    )
    gate_files = {
        "pyproject.toml": '[project]\nname = "k30-observed"\nversion = "0.0.0"\n'
        'requires-python = ">=3.11"\n\n[tool.uv]\npackage = false\n',
        "uv.lock": 'version = 1\nrevision = 3\nrequires-python = ">=3.11"\n\n'
        '[[package]]\nname = "k30-observed"\nversion = "0.0.0"\nsource = { virtual = "." }\n',
    }
    discovery = node_args[-1] == "--test"
    if discovery:
        gate_files["test/locked-python.test.cjs"] = (
            f"require('node:test')('locked python discovery', () => {{ {source}; }});"
        )
        args = node_args
    elif node_args[-1] == "{file}":
        gate_files["gate.cjs"] = source
        args = [*node_args[:-1], "gate.cjs"]
    elif "{source}" in node_args:
        args = [source if arg == "{source}" else arg for arg in node_args]
    elif node_args[-1] == "--eval=":
        args = [*node_args[:-1], f"--eval={source}"]
    else:
        args = [*node_args, source]
    ctx, started, _ = _setup_run(
        tmp_path, binary=af, gates=[{"id": "lint", "command": ["node", *args], "mode": "observe"}],
        gate_files=gate_files,
        install_args=("--ci", "--toolchain", f"node={node}", "--toolchain", f"uv={uv}"),
    )
    result = harness.run_af_env(
        ["continue", "--run", started.run_id], cwd=ctx.path, binary=af,
        home=ctx.home, state_root=ctx.state_root,
    )
    assert result.returncode in (0, 2), result.stdout + result.stderr
    receipt = _latest_verify_receipt(ctx, started.run_id)
    assert receipt["result"] == "green" and receipt["provisioning"]["kind"] == "none", receipt
    [lint] = receipt["gates"]
    assert (lint["id"], lint["mode"], lint["outcome"]) == ("lint", "observe", "green"), lint
    assert lint["provisioning"] == {"kind": "uv_lock", "result": "ok", "detail": None}
    stdout = lint["stdout"].splitlines()
    if discovery:
        assert lint["exit_code"] == 0
        assert {"locked-python", "tests 1", "pass 1"} <= {
            line.removeprefix("# ").removeprefix("ℹ ") for line in stdout
        }
        assert any(line.startswith(("ok 1 - locked python discovery", "✔ locked python discovery (")) for line in stdout)
    else:
        expected_stdout = ["locked-python", "node-finished"] if node_args[-1] == "-pe" else ["locked-python"]
        assert stdout == expected_stdout


def test_observe_node_flags_preserve_version_and_syntax(tmp_path: Path):
    af = harness.default_af_bin()
    node = shutil.which("node")
    assert node is not None
    version = subprocess.check_output([node, "--version"], text=True).strip()
    options = ["--trace-sigint", "--experimental-vm-modules", "--no-strip-types"]
    commands = {
        "version": [*options, "--title", "k30-observe", "--version"],
        "version-after-source": [*options, "-e", "process.exit(1)", "--version"],
        "syntax-stdin": [*options, "--title=k30-observe", "--check", "-"],
        "syntax-file": [*options, "--check", "--", "syntax.cjs", "--version"],
        "inline-argument": [*options, "--title=--version", "-e", 'console.log(process.argv[2])',
                            "arg", "--check"],
        "inline-boundary": [*options, "-e", 'console.log(process.argv[1])', "--", "--version"],
    }
    pkg = {"name": "k30-node-flags", "version": "1.0.0"}
    ctx, started, _ = _setup_run(
        tmp_path, binary=af,
        gates=[{"id": name, "command": ["node", *args], "mode": "observe"} for name, args in commands.items()],
        gate_files={
            "uv.lock": "fixture-invalid-uv-lock\n",
            "package.json": json.dumps(pkg),
            "package-lock.json": json.dumps({**pkg, "lockfileVersion": 3, "packages": {"": pkg}}),
            "syntax.cjs": 'throw new Error("syntax check must not run this");\n',
        },
        install_args=("--ci", "--toolchain", f"node={node}"),
    )
    result = harness.run_af_env(
        ["continue", "--run", started.run_id], cwd=ctx.path, binary=af,
        home=ctx.home, state_root=ctx.state_root,
    )
    assert result.returncode in (0, 2), result.stdout + result.stderr
    receipt = _latest_verify_receipt(ctx, started.run_id)
    assert receipt["result"] == "green" and receipt["provisioning"]["kind"] == "none", receipt
    assert [(g["id"], g["exit_code"], g["outcome"], g["stdout"], g["provisioning"]["kind"]) for g in receipt["gates"]] == [
        ("version", 0, "green", version + "\n", "none"),
        ("version-after-source", 0, "green", version + "\n", "none"),
        ("syntax-stdin", 0, "green", "", "npm_lock"),
        ("syntax-file", 0, "green", "", "npm_lock"),
        ("inline-argument", 0, "green", "--check\n", "none"),
        ("inline-boundary", 0, "green", "--version\n", "none"),
    ]


def test_observe_node_nonintrinsic_preloads_use_both_locks(tmp_path: Path):
    af = harness.default_af_bin()
    node = shutil.which("node")
    uv = shutil.which("uv")
    assert node and uv, "Node and uv are required"
    python = (
        'import os, sys; assert os.path.samefile(os.environ["VIRTUAL_ENV"], sys.prefix); '
        'assert not os.path.samefile(sys.prefix, sys.base_prefix); print("locked-preload")'
    )
    preload = f'execFileSync("python", ["-c", {json.dumps(python)}], {{stdio: "inherit"}});'
    module = f'import {{ execFileSync }} from "node:child_process";\n{preload}\n'
    inline = 'console.log("inline")'
    commands = {
        "require": ["--require", "./preload.cjs", "-e", inline],
        "import-url": ["--import=data:text/javascript," + quote(module, safe=""), "-e", inline],
        "import-check": ["--trace-sigint", "--import", "./preload.mjs", "--check", "syntax.cjs"],
    }
    pkg = {"name": "k30-node-preloads", "version": "1.0.0"}
    ctx, started, _ = _setup_run(
        tmp_path, binary=af,
        gates=[{"id": name, "command": ["node", *args], "mode": "observe"} for name, args in commands.items()],
        gate_files={
            "package.json": json.dumps(pkg),
            "package-lock.json": json.dumps({**pkg, "lockfileVersion": 3, "packages": {"": pkg}}),
            "pyproject.toml": (
                '[project]\nname = "k30-node-preloads"\nversion = "1.0.0"\nrequires-python = ">=3.11"\n'
                '\n[tool.uv]\npackage = false\n'
            ),
            "uv.lock": (
                'version = 1\nrevision = 3\nrequires-python = ">=3.11"\n\n'
                '[[package]]\nname = "k30-node-preloads"\nversion = "1.0.0"\nsource = { virtual = "." }\n'
            ),
            "preload.cjs": f'const {{ execFileSync }} = require("node:child_process");\n{preload}\n',
            "preload.mjs": module,
            "syntax.cjs": 'throw new Error("syntax check must not run this");\n',
        },
        install_args=("--ci", "--toolchain", f"node={node}", "--toolchain", f"uv={uv}"),
    )
    result = harness.run_af_env(
        ["continue", "--run", started.run_id], cwd=ctx.path, binary=af,
        home=ctx.home, state_root=ctx.state_root,
    )
    assert result.returncode in (0, 2), result.stdout + result.stderr
    receipt = _latest_verify_receipt(ctx, started.run_id)
    assert receipt["result"] == "green" and receipt["provisioning"]["kind"] == "none", receipt
    assert [gate["id"] for gate in receipt["gates"]] == list(commands)
    for gate in receipt["gates"]:
        assert (gate["exit_code"], gate["outcome"]) == (0, "green"), gate
        assert gate["stdout"].splitlines() == (
            ["locked-preload"] if gate["id"] == "import-check" else ["locked-preload", "inline"]
        )
        assert gate["provisioning"] == {
            "kind": "uv_lock", "result": "ok", "detail": None,
            "npm": {"kind": "npm_lock", "result": "ok", "detail": None},
        }


@pytest.mark.parametrize("with_observe", [False, True])
def test_enforce_wrapper_keeps_java_home(tmp_path: Path, with_observe: bool):
    af = harness.default_af_bin()
    java = tmp_path / "jdk" / "bin" / "java"
    java.parent.mkdir(parents=True)
    java.write_text("#!/bin/sh\necho 'java fixture'\n")
    java.chmod(0o755)
    gates = [{
        "id": "unit",
        "command": [
            "python3", "-c",
            "import os, subprocess; subprocess.run([os.environ['JAVA_HOME'] + '/bin/java'], check=True)",
        ],
        "required": True,
    }]
    if with_observe:
        gates.append({"id": "e2e", "command": ["./gradlew"], "mode": "observe"})
    ctx, started, _ = _setup_run(
        tmp_path, gates=gates, gate_files={"gradlew": "#!/bin/sh\nexit 0\n"}, binary=af,
        provision={"gradle": {}}, executable_files=("gradlew",),
        install_args=("--ci", "--toolchain", f"java={java.parent.parent}"),
    )
    result = harness.run_af_env(
        ["continue", "--run", started.run_id], cwd=ctx.path, binary=af,
        home=ctx.home, state_root=ctx.state_root,
    )
    assert result.returncode in (0, 2), result.stdout + result.stderr
    receipt = _latest_verify_receipt(ctx, started.run_id)
    assert receipt["result"] == "green", receipt
    assert receipt["toolchain_probe"]["result"] == "ok"
    assert (receipt["gates"][0]["id"], receipt["gates"][0]["exit_code"]) == ("unit", 0)


@pytest.mark.parametrize("changed_by", ["untracked", "lock", "self_import"])
def test_observe_checks_tracked_tree_after_provisioning(tmp_path: Path, changed_by: str):
    af = harness.default_af_bin()
    uv = tmp_path / "uv"
    uv.write_text(
        "#!/bin/sh\n"
        "if [ \"$1\" = --version ]; then echo 'uv fixture'; exit 0; fi\n"
        "case \"$PWD\" in *-disp-*) echo 'changed' > "
        + ("README.md" if changed_by == "lock" else "untracked.txt")
        + ";; esac\n",
    )
    uv.chmod(0o755)
    gates = [
        {"id": "unit", "command": ["python3", "-c", "pass"], "required": True},
        {"id": "e2e", "command": ["python3", "observe.py"], "mode": "observe"},
    ]
    gate_files = {"observe.py": "print('observed')\n"}
    provision = None
    if changed_by == "self_import":
        provision = {"packages": ["prepare_gate"]}
        gate_files["prepare_gate.py"] = (
            "from pathlib import Path\n"
            "if '-disp-' in str(Path.cwd()):\n"
            "    Path('README.md').write_text('changed\\n')\n"
        )
    else:
        gate_files["uv.lock"] = "version = 1\n"
    ctx, started, ws = _setup_run(
        tmp_path, gates=gates, binary=af, gate_files=gate_files, provision=provision,
        install_args=("--ci", "--toolchain", f"uv={uv}"),
    )
    result = harness.run_af_env(
        ["continue", "--run", started.run_id], cwd=ctx.path, binary=af,
        home=ctx.home, state_root=ctx.state_root,
    )
    assert result.returncode in (0, 2), result.stdout + result.stderr
    receipt = _latest_verify_receipt(ctx, started.run_id)
    assert receipt["result"] == "green", receipt
    assert receipt["tree_hash"] == harness.run_git(ws, "rev-parse", "HEAD^{tree}").stdout.strip()
    assert receipt["gates"][0]["outcome"] == "green"
    observed = next(g for g in receipt["gates"] if g["id"] == "e2e")
    assert observed["mode"] == "observe"
    assert observed["provisioning"]["result"] == "ok"
    if changed_by != "untracked":
        assert (observed["outcome"], observed["reason"], observed["exit_code"]) == (
            "error", "checkout_changed", None,
        )
        assert observed["changed_by"] == "provisioning"
        assert observed["observed_tree"] and observed["observed_tree"] != receipt["tree_hash"]
        assert observed["stdout"] == ""
    else:
        assert (observed["outcome"], observed["exit_code"]) == ("green", 0)
        assert "observed" in observed["stdout"]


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
        events = _status_events(ctx, started.run_id)
        assert len(_verify_receipts(ctx, started.run_id, events)) == 1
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
    def observed():
        result = harness.run_af_env(
            ["status", "--run", started.run_id, "--summary"],
            cwd=ctx.path, binary=af, home=ctx.home, state_root=ctx.state_root,
        )
        assert result.returncode == 0, result.stderr
        return json.loads(result.stdout)["summary"]["observed"]

    expected = [{"gate": "e2e", "outcome": "fail", "flaky": None}]
    assert observed() == expected
    records = harness.ledger_records(ctx.common, started.run_id)
    assert any(
        record["type"] == "evidence.verify" and record["payload"].get("observed") == expected
        for record in records
    )


def test_decl_profile_redacts_observe_ids_in_normalized_gates(tmp_path: Path):
    af = harness.default_af_bin()
    label = "token=k30-synthetic-observe"
    marker = "<redacted:secret_shaped>"
    profile_path = f".agent-flow/profiles/{PROFILE_ID}.yaml"
    source = _profile_yaml([
        {"id": "unit", "command": ["python3", "-c", "pass"]},
        {"id": label, "command": ["node", "--version"], "mode": "observe"},
    ]) + (
        "gate_variants:\n"
        "  - tool: node\n"
        "    gates:\n"
        f"      - {{id: {label}, command: [node, --version], mode: observe}}\n"
    )
    ctx = harness.new_repo(tmp_path / "repo", binary=af, files={profile_path: source})
    checked = harness.run_af_env(
        ["decl", "check", "profile", profile_path], cwd=ctx.path, binary=af,
        home=ctx.home, state_root=ctx.state_root,
    )
    assert checked.returncode == 0, checked.stdout + checked.stderr
    view = harness.run_af_env(
        ["decl", "profile", PROFILE_ID], cwd=ctx.path, binary=af,
        home=ctx.home, state_root=ctx.state_root,
    )
    assert view.returncode == 0, view.stdout + view.stderr
    assert label not in view.stdout + view.stderr
    declared = json.loads(checked.stdout)
    resolved = json.loads(view.stdout)
    assert resolved["digest"] == declared["digest"]
    profile = resolved["profile"]
    assert profile == declared["value"]
    assert [gate["id"] for gate in profile["gates"]] == ["unit", marker]
    assert profile["gate_variants"][0]["gates"][0]["id"] == marker


@pytest.mark.parametrize("with_public_gate", [False, True])
def test_secret_shaped_observe_id_is_redacted_without_blocking_green(tmp_path: Path, with_public_gate: bool):
    af = harness.default_af_bin()
    label = "token=k30-synthetic-observe"
    marker = "<redacted:secret_shaped>"
    ctx, started, _ = _setup_run(
        tmp_path, binary=af,
        gates=[
            {"id": "unit", "command": ["python3", "-c", "pass"], "required": True},
            {
                "id": label, "command": ["python3", "-c", "raise SystemExit(1)"],
                "mode": "observe", "required": True,
            },
            *([{"id": "public", "command": ["python3", "-c", "pass"], "mode": "observe"}] if with_public_gate else []),
        ],
        gate_files={"work.txt": "work\n"},
    )
    declaration = harness.run_af_env(
        ["decl", "check", "profile", f".agent-flow/profiles/{PROFILE_ID}.yaml"],
        cwd=ctx.path, binary=af, home=ctx.home, state_root=ctx.state_root,
    )
    assert declaration.returncode == 0, declaration.stdout + declaration.stderr
    assert label not in declaration.stdout + declaration.stderr
    declared = json.loads(declaration.stdout)
    assert declared["value"]["gates"][1]["id"] == marker
    assert marker in declared["warnings"][0]
    result = harness.run_af_env(
        ["continue", "--run", started.run_id], cwd=ctx.path, binary=af,
        home=ctx.home, state_root=ctx.state_root,
    )
    assert result.returncode in (0, 2), result.stdout + result.stderr
    assert label not in result.stdout + result.stderr
    run_dir = ctx.common / "agent-flow" / "runs" / started.run_id
    ledger = (run_dir / "ledger.jsonl").read_bytes()
    assert label.encode() not in ledger
    assert marker.encode() not in ledger
    [verified] = [
        record for record in harness.ledger_records(ctx.common, started.run_id)
        if record["type"] == "evidence.verify" and record["payload"].get("receipt")
    ]
    assert verified["payload"]["result"] == "green"
    if with_public_gate:
        assert verified["payload"]["observed"] == [{"gate": "public", "outcome": "green", "flaky": None}]
    else:
        assert "observed" not in verified["payload"]
    body = (run_dir / "verify" / f"{verified['seq']}.json").read_bytes()
    assert label.encode() not in body
    expected = [("unit", "green"), (marker, "fail")]
    if with_public_gate:
        expected.append(("public", "green"))
    assert [(g["id"], g["outcome"]) for g in json.loads(body)["gates"]] == expected
    aborted = harness.run_af_env(
        ["abort", "--run", started.run_id], cwd=ctx.path, binary=af,
        home=ctx.home, state_root=ctx.state_root,
    )
    assert aborted.returncode == 0, aborted.stdout + aborted.stderr
    summary = harness.run_af_env(
        ["status", "--run", started.run_id, "--summary"], cwd=ctx.path, binary=af,
        home=ctx.home, state_root=ctx.state_root,
    )
    assert summary.returncode == 0, summary.stderr
    assert label not in summary.stdout + summary.stderr
    expected_summary = (
        [{"gate": "public", "outcome": "green", "flaky": None}]
        if with_public_gate
        else [{"gate": marker, "outcome": "fail", "flaky": None}]
    )
    assert json.loads(summary.stdout)["summary"]["observed"] == expected_summary


def test_stack_commands_resolve_gate_modes_in_local_overrides(tmp_path: Path):
    af = harness.default_af_bin()
    base_profile = _profile_yaml([{"id": "unit", "command": ["python3", "-c", "pass"]}])
    override = 'gates:\n  - id: unit\n    command: ["python3", "-c", "pass"]\n    mode: enforce\n'
    stack_team = f"schema: 1\nstacks:\n  - {{id: default, profile: {PROFILE_ID}, root: .}}\n"

    def repo(name: str, team: str, *, local_override: bool = False) -> harness.RepoContext:
        files = {
            ".agent-flow/team.yaml": team,
            f".agent-flow/profiles/{PROFILE_ID}.yaml": base_profile,
        }
        if local_override:
            files[f".agent-flow/profiles/{PROFILE_ID}.local.yaml"] = override
        if name == "removed":
            files[".agent-flow/stacks.local.yaml"] = "remove: [default]\n"
        return harness.new_repo(tmp_path / name / "repo", binary=af, files=files)

    def run(ctx: harness.RepoContext, args: list[str]) -> subprocess.CompletedProcess:
        return harness.run_af_env(
            args, cwd=ctx.path, binary=af, home=ctx.home, state_root=ctx.state_root,
        )

    removed = repo(
        "removed",
        f"schema: 1\nprofile: {PROFILE_ID}\npolicy_envelope:\n  stacks:\n    allow_override: [local]\n",
        local_override=True,
    )
    result = run(removed, ["decl", "stacks"])
    assert result.returncode == 0, result.stdout + result.stderr
    assert json.loads(result.stdout)["stacks"] == []

    commands = (["stack", "check"], ["stack", "list", "--json"], ["decl", "stacks"])
    capable = repo("capable", stack_team, local_override=True)
    for args in commands:
        result = run(capable, args)
        assert result.returncode == 0, result.stdout + result.stderr
        assert json.loads(result.stdout)["stacks"][0]["profile"] == PROFILE_ID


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
    assert [g["id"] for g in receipt["gates"]] == ["test1", "test2"]
    legacy_gate_keys = {
        "argv", "cases", "cwd", "execution", "exit_code", "id", "junit_source", "network",
        "network_effective", "outcome", "phase", "reason", "required", "signal", "stderr",
        "stdout", "tests", "timed_out",
    }
    for gate in receipt["gates"]:
        assert set(gate) == legacy_gate_keys

    verify_facts = [
        record for record in harness.ledger_records(ctx.common, started.run_id)
        if record["type"] == "evidence.verify"
    ]
    assert verify_facts and all("observed" not in record["payload"] for record in verify_facts)
    pinned = [record for record in verify_facts if "receipt" in record["payload"]]
    assert pinned
    for record in pinned:
        path = ctx.common / "agent-flow" / "runs" / started.run_id / "verify" / f"{record['seq']}.json"
        body = path.read_bytes()
        assert all(set(gate) == legacy_gate_keys for gate in json.loads(body)["gates"])
        assert record["payload"]["receipt"] == {"bytes": len(body), "sha256": hashlib.sha256(body).hexdigest()}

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

    opt_kill_gates = [
        {"id": "pass", "command": ["python3", "pass_gate.py"], "required": True},
        {"id": "opt-killed", "command": ["python3", "-m", "pytest"], "required": False},
    ]
    opt_kill_files = {
        "pass_gate.py": "import os\np = os.environ.get('AF_VERIFY_JUNIT')\nif p:\n    with open(p, 'w') as f: f.write('<testsuite tests=\"1\"><testcase name=\"p\"/></testsuite>')\n",
        "pytest/__init__.py": "",
        "pytest/__main__.py": "import os, signal\nos.kill(os.getpid(), signal.SIGKILL)\n",
    }
    ctx_ok, started_ok, _ = _setup_run(
        tmp_path,
        gates=opt_kill_gates,
        gate_files=opt_kill_files,
        binary=af,
        subdir="t9-opt-sigkill",
        provision={"packages": ["pytest"]},
    )
    res_ok = harness.run_af_env(
        ["continue", "--run", started_ok.run_id],
        cwd=ctx_ok.path,
        binary=af,
        home=ctx_ok.home,
        state_root=ctx_ok.state_root,
    )
    assert res_ok.returncode in (0, 2), res_ok.stdout + res_ok.stderr
    rec_ok = _latest_verify_receipt(ctx_ok, started_ok.run_id)
    assert rec_ok["result"] == "green", rec_ok
    assert rec_ok["reason"] is None
    g_opt = next(g for g in rec_ok["gates"] if g["id"] == "opt-killed")
    assert "mode" not in g_opt and "flaky" not in g_opt
    assert g_opt["required"] is False
    assert (g_opt["outcome"], g_opt["reason"]) == ("fail", "signal_9")
    assert (g_opt["exit_code"], g_opt["signal"], g_opt["timed_out"]) == (None, signal.SIGKILL, False)
    assert g_opt["junit_source"] is None


ENFORCE_COMPATIBILITY_SCENARIOS = (
    "multiple-gates", "receipt-paths-valid", "receipt-paths-invalid", "generic-uv-ok", "generic-uv-error",
)


def _receipt_path_gates(*names: str, observe: bool = False) -> list[dict]:
    mode = {"mode": "observe"} if observe else {}
    return [
        {"id": name, "command": ["python3", "receipt.py", name], "required": True, **mode}
        for name in names
    ]


RECEIPT_PATH_FIXTURE = (
    "import os, sys\nfrom pathlib import Path\n"
    "path = Path(os.environ['AF_VERIFY_JUNIT'])\n"
    "xml = '<testsuite><testcase name=\"legacy_case\"/></testsuite>'\n"
    "if sys.argv[1] == 'link':\n"
    "    target = path.with_name('target.xml')\n"
    "    target.write_text(xml)\n"
    "    path.symlink_to(target.name)\n"
    "elif sys.argv[1] == 'dev-null':\n"
    "    path.symlink_to('/dev/null')\n"
    "else:\n"
    "    path.write_text(' ' * (16 * 1024 * 1024) + xml)\n"
)


def _enforce_verify(tmp_path: Path, scenario: str, binary: Path, subdir: str) -> tuple[int, list[tuple[bytes, bytes]]]:
    pid = PROFILE_ID
    provision = None
    install_args = ("--ci",)
    if scenario == "multiple-gates":
        gates = [
            {"id": "lint", "command": ["python3", "lint.py"], "required": False},
            *[
                {"id": name, "command": ["python3", "-m", "pytest", name], "required": True}
                for name in ("valid", "unreadable", "malformed")
            ],
            {"id": "lint-malformed", "command": ["python3", "lint.py", "malformed"], "required": False},
        ]
        gate_files = {
            "lint.py": (
                "import os, sys\nfrom pathlib import Path\n"
                "path = Path(os.environ['AF_VERIFY_JUNIT'])\n"
                "if sys.argv[1:]:\n    path.write_text('<testsuite')\n"
                "else:\n    path.mkdir()\n    path.with_name('2.xml').mkdir()\n"
            ),
            "pytest/__init__.py": "",
            "pytest/__main__.py": (
                "import os, sys\nfrom pathlib import Path\n"
                "path = Path(os.environ['AF_VERIFY_JUNIT'])\n"
                "if sys.argv[1] == 'unreadable':\n    assert path.is_dir()\n"
                "elif sys.argv[1] == 'malformed':\n    path.write_text('<testsuite')\n"
                "else:\n    path.write_text('<testsuite><testcase name=\"test_flag\"/></testsuite>')\n"
            ),
        }
        provision = {"packages": ["pytest"]}
    elif scenario in ("receipt-paths-valid", "receipt-paths-invalid"):
        names = ("link", "large") if scenario == "receipt-paths-valid" else ("dev-null",)
        gates = _receipt_path_gates(*names)
        gate_files = {"receipt.py": RECEIPT_PATH_FIXTURE}
    else:
        gates = None
        pid = "generic"
        uv = tmp_path / "uv"
        uv.write_text(
            "#!/bin/sh\n"
            "if [ \"$1\" = --version ]; then echo 'uv fixture'; exit 0; fi\n"
            "[ \"$#\" = 2 ] && [ \"$1\" = sync ] && [ \"$2\" = --frozen ] && [ -f uv.lock ] || exit 99\n"
            + ("/bin/mkdir -p .venv/bin && printf provisioned > .venv/bin/fixture\n"
               if scenario == "generic-uv-ok" else "echo fixture-sync-failed >&2\nexit 41\n"),
            encoding="utf-8",
        )
        uv.chmod(0o755)
        gate_files = {"uv.lock": "version = 1\n"}
        install_args += ("--toolchain", f"uv={uv}")

    ctx, started, _ = _setup_run(
        tmp_path, binary=binary, subdir=subdir, pid=pid, gates=gates, gate_files=gate_files,
        provision=provision, install_args=install_args,
    )
    result = harness.run_af_env(
        ["continue", "--run", started.run_id], cwd=ctx.path, binary=binary,
        home=ctx.home, state_root=ctx.state_root,
    )
    assert result.returncode in (0, 2), result.stdout + result.stderr
    run_dir = ctx.common / "agent-flow" / "runs" / started.run_id
    entries = []
    for line in (run_dir / "ledger.jsonl").read_bytes().splitlines():
        record = json.loads(line)
        if record["type"] == "evidence.verify" and record["payload"]["result"] != "incomplete":
            body = (run_dir / "verify" / f"{record['seq']}.json").read_bytes()
            payload = record["payload"]
            assert payload["receipt"] == {"bytes": len(body), "sha256": hashlib.sha256(body).hexdigest()}
            payload_bytes = json.dumps(payload, sort_keys=True, separators=(",", ":"), ensure_ascii=False).encode()
            assert b'"payload":' + payload_bytes + b',' in line
            entries.append((payload_bytes, body))
    assert entries, result.stdout + result.stderr
    for payload_bytes, _ in entries:
        assert set(json.loads(payload_bytes)) == {
            "sha", "tree_hash", "stack_id", "result", "reason", "flaky", "rerun_seq", "receipt",
        }
    payload_bytes, body = entries[-1]
    payload = json.loads(payload_bytes)
    receipt = json.loads(body)
    assert set(receipt) == {
        "sha", "stack_id", "root", "provision_root", "provisioning", "env_keys", "tree_hash",
        "toolchain_probe", "toolchain_probes", "network_probe", "result", "reason", "gates",
    }
    if scenario == "multiple-gates":
        assert (receipt["result"], receipt["reason"]) == ("error", "gate_error"), receipt
        assert [(gate["id"], gate["outcome"], gate["reason"], gate["junit_source"]) for gate in receipt["gates"]] == [
            ("lint", "green", "exit_0", None),
            ("valid", "green", "exit_0", "af_verify_junit"),
            ("unreadable", "error", "no_receipt", None),
            ("malformed", "error", "receipt_damaged", "af_verify_junit"),
            ("lint-malformed", "error", "receipt_damaged", "af_verify_junit"),
        ]
    elif scenario in ("receipt-paths-valid", "receipt-paths-invalid"):
        valid = scenario == "receipt-paths-valid"
        expected_stack = ("green", None) if valid else ("error", "gate_error")
        assert (receipt["result"], receipt["reason"]) == expected_stack, receipt
        expected_gates = [
            ("link", 0, "green", "exit_0", "af_verify_junit", 1),
            ("large", 0, "green", "exit_0", "af_verify_junit", 1),
        ] if valid else [
            ("dev-null", 0, "error", "receipt_damaged", "af_verify_junit", None),
        ]
        assert [(g["id"], g["exit_code"], g["outcome"], g["reason"], g["junit_source"], g["tests"])
                for g in receipt["gates"]] == expected_gates
    else:
        assert receipt["stack_id"] == "default" and receipt["gates"] == [], receipt
        provisioning = receipt["provisioning"]
        assert provisioning["kind"] == "uv_lock", receipt
        if scenario == "generic-uv-ok":
            assert (provisioning["result"], provisioning["detail"]) == ("ok", None), receipt
            assert receipt["tree_hash"] != payload["tree_hash"], receipt
        else:
            assert provisioning["result"] == "failed", receipt
            assert "fixture-sync-failed" in provisioning["detail"], receipt
    return result.returncode, entries


@pytest.mark.parametrize("scenario", ENFORCE_COMPATIBILITY_SCENARIOS)
def test_enforce_verify_matches_pre_k30(tmp_path: Path, scenario: str):
    _enforce_verify(tmp_path, scenario, harness.default_af_bin(), "current")


def test_observe_junit_paths_are_hardened(tmp_path: Path):
    af = harness.default_af_bin()
    ctx, started, _ = _setup_run(
        tmp_path, binary=af,
        gates=_receipt_path_gates("link", "dev-null", "large", observe=True),
        gate_files={"receipt.py": RECEIPT_PATH_FIXTURE},
    )
    result = harness.run_af_env(
        ["continue", "--run", started.run_id], cwd=ctx.path, binary=af,
        home=ctx.home, state_root=ctx.state_root,
    )
    assert result.returncode in (0, 2), result.stdout + result.stderr
    receipt = _latest_verify_receipt(ctx, started.run_id)
    assert receipt["result"] == "green", receipt
    assert [(g["id"], g["exit_code"], g["outcome"], g["reason"], g["junit_source"])
            for g in receipt["gates"]] == [
        ("link", 0, "error", "no_receipt", None),
        ("dev-null", 0, "error", "no_receipt", None),
        ("large", 0, "error", "receipt_damaged", "af_verify_junit"),
    ]


@pytest.mark.parametrize(("mode", "stack_result"), [("enforce", "error"), ("observe", "green")])
def test_non_test_malformed_junit(tmp_path: Path, mode: str, stack_result: str):
    af = harness.default_af_bin()
    ctx, started, _ = _setup_run(
        tmp_path, binary=af,
        gates=[
            {"id": "build", "command": ["python3", "-c", "pass"], "required": True},
            {"id": "lint", "command": ["python3", "gate.py"], "mode": mode, "required": True},
        ],
        gate_files={"gate.py": "import os\nwith open(os.environ['AF_VERIFY_JUNIT'], 'w') as f: f.write('<testsuite')\n"},
    )
    result = harness.run_af_env(
        ["continue", "--run", started.run_id], cwd=ctx.path, binary=af,
        home=ctx.home, state_root=ctx.state_root,
    )
    assert result.returncode in (0, 2), result.stdout + result.stderr
    receipt = _latest_verify_receipt(ctx, started.run_id)
    assert receipt["result"] == stack_result, receipt
    assert [(gate["id"], gate["outcome"], gate["reason"], gate["junit_source"]) for gate in receipt["gates"]] == [
        ("build", "green", "exit_0", None),
        ("lint", "error", "receipt_damaged", "af_verify_junit"),
    ]


def test_observe_gate_killed_by_cancel(tmp_path: Path):
    af = harness.default_af_bin()
    base = tmp_path / "t10"
    base.mkdir(parents=True, exist_ok=True)
    gates = [
        {"id": "enforce-test", "command": ["python3", "pass_gate.py"], "required": True},
        {"id": "observe-test", "command": ["python3", "hang_gate.py"], "mode": "observe"},
    ]
    ctx = harness.new_repo(
        base / "repo",
        binary=af,
        state_root=base / "state",
        home=base / "home",
        files={f".agent-flow/profiles/{PROFILE_ID}.yaml": _profile_yaml(gates)},
        install_args=("--ci",),
    )
    gate_files = {
        "pass_gate.py": "import os\np = os.environ.get('AF_VERIFY_JUNIT')\nif p:\n    with open(p, 'w') as f: f.write('<testsuite tests=\"1\"><testcase name=\"p\"/></testsuite>')\n",
        "hang_gate.py": "import time\ntime.sleep(60)\n",
    }
    with harness.scope_root_ctx(
        binary=af, state_root=ctx.state_root, home=ctx.home, repo=ctx
    ) as scope_root:
        ctx, started, ws = _prepare_run(
            ctx, base, gate_files=gate_files, binary=af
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
        worktree_rel = ws.resolve().relative_to((ctx.state_root / "worktrees").resolve())
        assert len(worktree_rel.parts) == 2 and worktree_rel.parts[1] == f"int-{started.run_id}"
        repo_id = worktree_rel.parts[0]
        p2_ok, p2_why = harness.p2_no_residue(
            ctx.common, ctx.state_root, started.run_id, repo_id=repo_id, leader=ctx.path
        )
        assert p2_ok, f"P2: {p2_why}"
        replay = harness.run_af_env(
            ["replay", "--run", started.run_id],
            cwd=ctx.path, binary=af, home=ctx.home, state_root=ctx.state_root,
        )
        assert replay.returncode == 0, f"P3: {replay.stdout}{replay.stderr}"
        names = [event["name"] for event in _status_events(ctx, started.run_id)]
        assert names.count("run.aborted") == 1 and names[-1] == "run.aborted", f"P3: {names}"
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
