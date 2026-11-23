"""Guards for U23-a ledger-only `judge_rules` compatibility across all 8 kit-check entry points."""

from __future__ import annotations

import json
import threading
import time
from pathlib import Path

import pytest

import guard_index
import ledger_fixture as lf
import start_helpers as sh

RESERVED_KEY = "af-judge-rules.json"


def _reseal_prompts(rp, run: str, new_prompts: dict[str, str]) -> None:
    ledger = sh.ledger_path(rp, run)
    records = lf.read_records(ledger)
    raw = []
    for rec in records:
        item = {
            "ts": rec["ts"],
            "actor": rec["actor"],
            "type": rec["type"],
            "payload": rec["payload"],
            "schema": rec["schema"],
        }
        if "task" in rec:
            item["task"] = rec["task"]
        if "attempt" in rec:
            item["attempt"] = rec["attempt"]
        if rec["type"] == "bundle.pinned":
            item["payload"]["graph"]["prompts"] = new_prompts
        raw.append(item)
    ledger.write_bytes(lf.ledger_bytes(lf.seal(run, raw)))


def _setup_run(af_bin: Path, tmp_path: Path, *, managed: bool = False):
    rp = sh.setup(af_bin, tmp_path, files={"gate.py": "pass\n"})
    args = ["--spec", str(sh.spec_file(rp))]
    if managed:
        args.append("--managed")
    body, _ = sh.ok_start(rp, *args)
    return rp, body


def test_all_eight_kit_check_sites_call_judge_rules_compat():
    """원장 해당 없음 — #149 i4′ 정적 위치 guard: `af-cli`의 kit 버전 검사 8곳 바로 뒤에 `judge_rules_compat` 호출이 있다."""
    assert guard_index.missing_kit_check_judge_rules_compat() == []


@pytest.mark.parametrize("mode", ["missing", "mismatch"])
def test_judge_rules_compat_enforced_from_ledger_only_and_allows_status_abort_replay(
    af_bin: Path, tmp_path: Path, mode: str
):
    """원장 해당 없음 — #149 §2.4 원장 전용 판별 + 8곳 거부/조회 허용: 원장의 `af-judge-rules.json` 누락·불일치 때 continue·verify-done·command·run-tasks·plan·spec·render가 고유 사유로 거부되고 action append가 없으며, 디스크 파일만 변경해도 표지 사유가 나지 않는다."""
    rp, body = _setup_run(af_bin, tmp_path)
    run = body["run"]
    ws = sh.ws_of(body)
    orig_prompts = dict(sh.one(rp, run, "bundle.pinned")["graph"]["prompts"])
    assert RESERVED_KEY in orig_prompts

    bad_prompts = dict(orig_prompts)
    if mode == "missing":
        bad_prompts.pop(RESERVED_KEY)
    else:
        bad_prompts[RESERVED_KEY] = "0" * 64
    _reseal_prompts(rp, run, bad_prompts)
    before_bytes = sh.ledger_path(rp, run).read_bytes()

    res_cont = sh.af(rp, "continue", "--run", run, cwd=ws)
    assert res_cont.returncode == 2
    assert "incompatible judge_rules" in res_cont.stderr, res_cont.stderr

    res_vd = sh.af(rp, "verify-done", "--run", run, cwd=ws)
    assert res_vd.returncode == 2
    assert "verify-done judge_rules mismatch" in res_vd.stderr, res_vd.stderr

    insp = sh.af(rp, "continue", "--worktree", body["ws"]["name"], "--inspect-action", "takeover")
    assert insp.returncode == 0, insp.stderr
    assert sh.ledger_path(rp, run).read_bytes() == before_bytes
    cmd_doc = {
        "schema": 1,
        "command_id": lf.run_id(901),
        "expected": sh.report(insp)["action"],
        "action": {"kind": "takeover"},
    }
    cmd_file = tmp_path / "cmd.json"
    cmd_file.write_text(json.dumps(cmd_doc), encoding="utf-8")
    res_cmd = sh.af(rp, "continue", "--worktree", body["ws"]["name"], "--command", str(cmd_file))
    assert res_cmd.returncode == 2
    cmd_out = json.loads(res_cmd.stdout)
    assert cmd_out["state"] == "rejected" and "judge_rules" in cmd_out["reason"], cmd_out

    plan_file = tmp_path / "plan.json"
    plan_file.write_text(json.dumps(sh.plan_body()), encoding="utf-8")
    res_plan = sh.af(rp, "plan", "submit", str(plan_file), "--run", run)
    assert res_plan.returncode == 2
    assert "judge_rules" in res_plan.stderr and "plan refused" in res_plan.stderr, res_plan.stderr

    res_spec = sh.af(
        rp,
        "spec",
        "confirm",
        "--worktree",
        body["ws"]["name"],
        "--run",
        run,
        "--spec-rev",
        "1",
        "--delta",
        "0" * 64,
    )
    assert res_spec.returncode == 2
    assert "incompatible judge_rules" in res_spec.stderr, res_spec.stderr

    res_render = sh.af(rp, "render", "--run", run, "--task", "t1", extra_env={"AF_ATTEMPT_TOKEN": "none"})
    assert res_render.returncode == 2
    assert "render bytes belong to the run's judge_rules" in res_render.stderr, res_render.stderr

    res_managed = sh.af(rp, "run-tasks", "--run", run, "--provider", "claude")
    assert res_managed.returncode != 0
    assert "managed run judge_rules mismatch" in res_managed.stderr, res_managed.stderr

    assert sh.ledger_path(rp, run).read_bytes() == before_bytes

    assert sh.af(rp, "status", "--run", run).returncode == 0
    assert sh.af(rp, "replay", "--run", run).returncode == 0
    assert sh.af(rp, "abort", "--run", run).returncode == 0


def test_command_post_lock_site_rejects_mismatched_judge_rules(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — #149 §2.4 `command.rs` post-lock 표지 검사 RED: pre-observe 뒤 barrier에서 원장이 재봉인되면 post-lock 검사에서 거부되고 action을 쓰지 않는다."""
    rp, body = _setup_run(af_bin, tmp_path / "cmd-post")
    run = body["run"]
    insp = sh.af(rp, "continue", "--worktree", body["ws"]["name"], "--inspect-action", "takeover")
    assert insp.returncode == 0
    cmd_doc = {
        "schema": 1,
        "command_id": lf.run_id(902),
        "expected": sh.report(insp)["action"],
        "action": {"kind": "takeover"},
    }
    cmd_file = tmp_path / "cmd.json"
    cmd_file.write_text(json.dumps(cmd_doc), encoding="utf-8")
    barrier = tmp_path / "cmd-barrier"
    barrier.mkdir()

    def reseal_after_ready():
        deadline = time.time() + 10.0
        while not (barrier / "ready").exists():
            assert time.time() < deadline
            time.sleep(0.02)
        orig = dict(sh.one(rp, run, "bundle.pinned")["graph"]["prompts"])
        orig[RESERVED_KEY] = "f" * 64
        _reseal_prompts(rp, run, orig)
        (barrier / "release").write_text("go", encoding="utf-8")

    t = threading.Thread(target=reseal_after_ready, daemon=True)
    t.start()
    res = sh.af(
        rp,
        "continue",
        "--worktree",
        body["ws"]["name"],
        "--command",
        str(cmd_file),
        extra_env={"AF_TEST_COMMAND_BARRIER": str(barrier)},
    )
    t.join(timeout=10)
    assert res.returncode == 2
    out = json.loads(res.stdout)
    assert out["state"] == "rejected" and "post-lock" in out["reason"], out
    assert not sh.of_type(rp, run, "evidence.command")


def test_disk_only_file_tamper_yields_bundle_invalid_not_judge_rules_mismatch(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — #149 §2.4 (3)-(4) 원장 전용 판별: 원장 값은 유효하고 디스크 `bundle/af-judge-rules.json`만 손상·삭제되면 표지 사유가 아니라 `blocked(bundle_invalid)`가 된다."""
    for damage in ("modified", "deleted"):
        sub = tmp_path / damage
        rp, body = _setup_run(af_bin, sub)
        run = body["run"]
        ws = sh.ws_of(body)
        copy = rp.common / "agent-flow" / "runs" / run / "bundle" / RESERVED_KEY
        if damage == "modified":
            copy.write_text('{"version": 999}\n', encoding="utf-8")
        else:
            copy.unlink()
        res = sh.af(rp, "continue", "--run", run, cwd=ws)
        assert "judge_rules" not in res.stderr, res.stderr
        assert sh.report(res)["decision"] == {"decision": "blocked", "reason": "bundle_invalid"}, res.stdout
