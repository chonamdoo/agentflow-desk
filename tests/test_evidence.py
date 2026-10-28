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
