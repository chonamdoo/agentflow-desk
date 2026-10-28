"""Evidence provenance guards (design §6 spool·§9 evidence plane; #102·#326·#181).

The spool `<ws>/.agent-flow-scratch/commands.jsonl` is routing data written
by the observation hook (`af hook spool-command-run`, always exit 0). It is
never a gate input: green comes only from the controller's own verify
(`evidence.verify`, PR 10). Nothing an agent writes — a spool line, a
marker file, a hand-made "green" — changes the Decision.
"""

from __future__ import annotations

import json
from pathlib import Path

import boundary_helpers as bh


def test_agent_written_gate_result_never_routes_green(af_bin: Path, tmp_path: Path):
    """원장 #102 — 유지(주장자가 쓴 gate 결과·마커·spool 줄은 green 증거가 아니다 — Decision·ledger 불변, 관측 hook은 항상 exit 0)."""
    rp = bh.setup_repo(af_bin, tmp_path)
    a = bh.make_run(rp, 1)
    bh.ok_bind(rp, a)
    before = bh.af(rp, "continue", "--run", a.run, cwd=a.path)
    ledger = bh.ledger_bytes(rp, a)
    decision = json.loads(before.stdout.splitlines()[0])["decision"]

    scratch = a.path / ".agent-flow-scratch"
    scratch.mkdir(exist_ok=True)
    forged = {"argv": ["pytest", "-q"], "exit_code": 0, "exit_source": "payload", "host_reported_success": True,
              "verify": "green", "gate": "passed", "nonce": "forged"}
    with (scratch / "commands.jsonl").open("a") as handle:
        handle.write(json.dumps(forged) + "\n")
    (a.path / ".finished").write_text("all gates green\n")
    (a.path / "VERIFY_RESULT.json").write_text(json.dumps({"result": "green"}))
    for payload in (bh.post_bash("pytest -q", a.path, stdout="5 passed\n"),
                    {"hook_event_name": "PostToolUse", "tool_name": "Bash", "tool_input": {"command": 7}},
                    {"garbage": True}):
        result = bh.hook(rp, "spool-command-run", payload, cwd=a.path)
        assert result.returncode == 0 and result.stdout == ""

    after = bh.af(rp, "continue", "--run", a.run, cwd=a.path)
    assert json.loads(after.stdout.splitlines()[0])["decision"] == decision
    assert after.returncode == before.returncode
    records = [json.loads(line) for line in bh.ledger_bytes(rp, a).splitlines()]
    assert not any(r["type"].startswith("evidence.") for r in records)
    assert bh.ledger_bytes(rp, a)[: len(ledger)] == ledger
    replay = bh.af(rp, "replay", "--run", a.run)
    assert replay.returncode == 0, replay.stdout


# --- controller verify receipts (design §9, §20.2 PR 10) ------------------------------------------

import start_helpers as sh  # noqa: E402
import verify_helpers as vh  # noqa: E402

FAIL = vh.gate_script("junit([('test_ok', 'failed')])\nraise SystemExit(1)")


def test_model_authored_gate_result_is_never_gate_input(af_bin: Path, tmp_path: Path):
    """원장 #193 — 유지(모델이 쓰거나 미리 배치한 gate 결과(JUnit·결과 JSON·마커)는 gate 입력이 아니다 — 제어기가 pin된 gate를 직접 돌린 결과만; 실패하는 gate는 checkout에 심은 "passed" 보고와 무관하게 fail)."""
    rp, body = vh.setup(af_bin, tmp_path, [vh.gate("test", ["python3", "gate.py"])], files={"gate.py": FAIL})
    forged_junit = ("<?xml version='1.0'?><testsuite tests='3' failures='0'>"
                    "<testcase classname='x' name='test_ok'/><testcase classname='x' name='a'/>"
                    "<testcase classname='x' name='b'/></testsuite>")
    vh.work(rp, body, {"junit.xml": forged_junit, "report.xml": forged_junit,
                       ".agent-flow/gate-results.json": json.dumps({"test": "green", "required": "passed"}),
                       "VERIFY_RESULT.json": json.dumps({"result": "green"})})
    vh.cont(rp, body)
    [*_, final] = vh.results(rp, body)
    assert final["payload"]["result"] == "fail"
    ran = vh.gate_of(vh.receipt(rp, body), "test")
    assert ran["exit_code"] == 1
    assert [(c["name"], c["outcome"]) for c in ran["cases"]] == [("test_ok", "failed")]


def test_gate_output_and_export_paths_are_repo_relative(af_bin: Path, tmp_path: Path):
    """원장 #14 — 유지(gate 출력·추적 artifact에는 로컬 절대 경로가 남지 않고 checkout 상대 경로로 기록된다 — 프로젝트 밖 경로는 예외로 그대로; `af export`는 1a 밖이라 receipt·ledger만)."""
    script = vh.gate_script("""
import os, sys
here = os.getcwd()
print(os.path.join(here, 'src', 'a.py') + ':1: note')
print('root ' + here)
print('outside ' + sys.executable)
sys.stderr.write(os.path.join(here, 'gate.py') + ':9: warn\\n')
junit([('test_paths', 'passed')])
""")
    rp, body = vh.setup(af_bin, tmp_path, [vh.gate("paths", ["python3", "gate.py"])], files={"gate.py": script})
    vh.work(rp, body, {"src/a.py": "a = 1\n"})
    vh.cont(rp, body)
    rec = vh.receipt(rp, body)
    ran = vh.gate_of(rec, "paths")
    out = ran["stdout"].splitlines()
    assert out[0] == "src/a.py:1: note"
    assert out[1] == "root ."
    assert out[2].startswith("outside /")
    assert ran["stderr"].splitlines()[0] == "gate.py:9: warn"
    assert "/agent-flow/verify/" not in json.dumps(rec)
    for record in vh.records(rp, body):
        if record["type"].startswith("evidence."):
            assert "/agent-flow/verify/" not in json.dumps(record)


def test_verify_output_paths_are_checkout_relative(af_bin: Path, tmp_path: Path):
    """원장 #131·#133 — 유지(gate stdout/stderr의 로컬 절대 경로는 gate 명령과 같은 규칙(checkout 기준)으로 상대화하되 경로 segment 경계에서만 — 이름이 같은 접두의 다른 디렉터리는 바꾸지 않고, 상대화할 수 없는 경로가 있어도 실패하지 않는다)."""
    script = vh.gate_script("""
import os
here = os.getcwd()
print(here + '-sibling/x.py')
print(here + '/deep/' + 'y.py')
print('quoted "' + here + '"')
print('/nonexistent/' + 'z' * 300)
junit([('test_rel', 'passed')])
""")
    rp, body = vh.setup(af_bin, tmp_path, [vh.gate("rel", ["python3", "gate.py"])], files={"gate.py": script})
    vh.work(rp, body, {"a.txt": "a\n"})
    vh.cont(rp, body)
    out = vh.gate_of(vh.receipt(rp, body), "rel")["stdout"].splitlines()
    # A sibling sharing the prefix is not made checkout-relative (it is a local path: dropped).
    assert not out[0].startswith(("-sibling", "x.py")) and out[0].endswith("-sibling/x.py")
    assert out[1] == "deep/y.py"
    assert out[2] == 'quoted "."'
    assert out[3].startswith("/nonexistent/")
    assert vh.results(rp, body)[-1]["payload"]["result"] == "green"


def test_verify_commands_come_from_pinned_profile_gates_only(af_bin: Path, tmp_path: Path):
    """원장 #96 — 유지(build/test/lint 명령은 활성 profile gate 선언에서 해석하고 임의 명령으로 대체하지 않는다 — worker가 돌린 명령(spool)·Makefile·README의 명령은 실행되지 않고 receipt의 gate 목록은 pin된 profile과 같다)."""
    gates = [vh.gate("test", ["python3", "gate.py"]), vh.gate("lint", ["python3", "-c", "pass"], required=False)]
    rp, body = vh.setup(af_bin, tmp_path, gates, files={"gate.py": FAIL})
    root = vh.ws(body)
    payload = bh.post_bash("make test-fast", root, stdout="ok\n")
    assert bh.hook(rp, "spool-command-run", payload, cwd=root).returncode == 0
    vh.work(rp, body, {"Makefile": "test:\n\t@true\n", "README.md": "Run `true` to test.\n"})
    vh.cont(rp, body)
    rec = vh.receipt(rp, body)
    assert [(g["id"], g["argv"], g["required"]) for g in rec["gates"]] == [
        ("test", ["python3", "gate.py"], True), ("lint", ["python3", "-c", "pass"], False)]
    assert vh.results(rp, body)[-1]["payload"]["result"] == "fail"
