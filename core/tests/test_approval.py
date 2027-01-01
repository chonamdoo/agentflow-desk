"""Approval token and SPEC baseline guards (design §5 `status_json` 합성 규칙·§6 `continue --approve`·§7.2 status 축, §20.2 PR 9).

A token appears only in `approval_command` (the `approval_command:` line
and `status_json.approval_command`), never in `next_command`; it is bound to
the run and the reported leader status (`report_digest` of the recorded
`leader.observed`), so it approves exactly the displayed report. The
initial SPEC is a baseline without confirmation (#162).
"""

from __future__ import annotations

import hashlib
import re
from pathlib import Path

import pytest

import boundary_helpers as bh
import ledger_fixture as lf
import start_helpers as sh

PY = {"pyproject.toml": "[project]\nname = \"x\"\n"}
HOST = {"CLAUDECODE": "1"}  # a host session: the principal is the human at the chat


def _drifted(af_bin: Path, tmp_path: Path):
    rp = sh.setup(af_bin, tmp_path, files=PY)
    body, _ = sh.ok_start(rp)
    (rp.leader / "README.md").write_text("the user edits the leader\n")
    blocked = sh.af(rp, "continue", "--run", body["run"], cwd=sh.ws_of(body), extra_env=HOST)
    assert blocked.returncode == 2, blocked.stdout + blocked.stderr
    return rp, body, blocked


def _token(command: str) -> str:
    match = re.fullmatch(r"af continue --worktree int-\S+ --approve ([0-9a-f]{64})", command)
    assert match, command
    return match.group(1)


def test_next_command_never_carries_the_approve_token(af_bin: Path, tmp_path: Path):
    """원장 #290 — 유지(승인 token은 표시 artifact에 결속되고 `next_command`에 `--approve`가 없다 — pending·drift·다중 run·take-over 출력 전부)."""
    rp, body, blocked = _drifted(af_bin, tmp_path)
    run = body["run"]
    outputs = [blocked, sh.af(rp, "status", "--run", run), sh.af(rp, "status", cwd=sh.ws_of(body)),
               sh.af(rp, "continue", "--run", run, cwd=sh.ws_of(body), extra_env=HOST),
               sh.af(rp, "continue", "--worktree", f"int-{run}", "--take-over", extra_env=HOST)]
    second, _ = sh.ok_start(rp, "--allow-dirty")
    outputs.append(sh.af(rp, "status"))
    for result in outputs:
        assert "--approve" not in sh.lines(result).get("next_command", "")
        status = sh.status_json(result)
        if status is not None:
            assert "--approve" not in (status["next_command"] or "")
        for row in sh.report(result).get("runs", []):
            assert "--approve" not in (row.get("next_command") or "")
    approval = sh.lines(blocked)["approval_command"]
    token = _token(approval)
    assert sh.status_json(blocked)["approval_command"] == approval
    assert token not in sh.lines(blocked)["next_command"]
    assert token not in sh.report(blocked).__repr__().replace(approval, "")


def test_next_command_can_approve_only_the_displayed_artifact(af_bin: Path, tmp_path: Path):
    """원장 #291 — 유지(pause 중 `next_command`에는 token이 없어 실행해도 같은 pause·같은 token으로 막히고 승인 기록이 없으며, token은 `approval_command`에만 있고 표시된 보고만 승인한다)."""
    rp, body, blocked = _drifted(af_bin, tmp_path)
    run, ws = body["run"], sh.ws_of(body)
    token = _token(sh.lines(blocked)["approval_command"])
    # Running next_command keeps the same block and the same token, records nothing.
    ledger = sh.ledger_path(rp, run).read_bytes()
    again = sh.af(rp, *sh.lines(blocked)["next_command"].split()[1:], extra_env=HOST)
    assert again.returncode == 0
    assert _token(sh.lines(again)["approval_command"]) == token
    repeat = sh.af(rp, "continue", "--run", run, cwd=ws, extra_env=HOST)
    assert repeat.returncode == 2 and _token(sh.lines(repeat)["approval_command"]) == token
    assert sh.ledger_path(rp, run).read_bytes() == ledger
    assert not sh.of_type(rp, run, "approval.leader_drift_ack")
    # The leader changes again: the displayed report is stale, its token is refused.
    (rp.leader / "README.md").write_text("a second edit\n")
    stale = sh.af(rp, "continue", "--run", run, "--approve", token, cwd=ws, extra_env=HOST)
    assert stale.returncode == 2
    assert sh.report(stale)["appended"]  # the changed report was observed
    assert "approval and step execution skipped" in stale.stderr
    assert "nothing recorded" not in stale.stderr
    assert not sh.of_type(rp, run, "approval.leader_drift_ack")
    fresh = _token(sh.lines(stale)["approval_command"])
    assert fresh != token
    forged = sh.af(rp, "continue", "--run", run, "--approve", "0" * 64, cwd=ws, extra_env=HOST)
    assert forged.returncode == 2 and not sh.of_type(rp, run, "approval.leader_drift_ack")
    # The CI principal cannot approve.
    ci = sh.af(rp, "continue", "--run", run, "--approve", fresh, cwd=ws, extra_env={"CI": "true"})
    assert ci.returncode == 2 and not sh.of_type(rp, run, "approval.leader_drift_ack")
    ok = sh.af(rp, "continue", "--run", run, "--approve", fresh, cwd=ws, extra_env=HOST)
    assert ok.returncode == 0, ok.stdout + ok.stderr
    [ack] = [r["payload"] for r in sh.of_type(rp, run, "approval.leader_drift_ack")]
    observed = sh.of_type(rp, run, "leader.observed")[-1]["payload"]
    assert ack["report_digest"] == observed["report_digest"]
    assert ack["observation_seq"] == observed["observation_seq"]
    assert ack["authorized_by"]["kind"] == "human" and ack["recorded_by"]["kind"] == "agent"
    assert "approval_command" not in sh.lines(ok)
    # The token is single-report: replaying it after the ack records nothing more.
    sh.af(rp, "continue", "--run", run, "--approve", fresh, cwd=ws, extra_env=HOST)
    assert len(sh.of_type(rp, run, "approval.leader_drift_ack")) == 1


def test_parallel_continues_yield_one_valid_token_for_one_report(af_bin: Path, tmp_path: Path):
    """원장 #165 — 유지(병렬 호출이 같은 status 축 변화를 보면 fact는 `leader.observed` 1건·token 1개 — multi r1 K-M6)."""
    rp, body, blocked = _drifted(af_bin, tmp_path)
    run, ws = body["run"], sh.ws_of(body)
    import subprocess
    procs = [subprocess.Popen([str(rp.binary), "continue", "--run", run], cwd=ws,
                              env=__import__("install_helpers").env(rp.home, HOST),
                              stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True) for _ in range(3)]
    tokens = set()
    for proc in procs:
        out, _ = proc.communicate(timeout=60)
        line = [l for l in out.splitlines() if l.startswith("approval_command: ")]
        tokens.add(_token(line[0].split(": ", 1)[1]))
    assert tokens == {_token(sh.lines(blocked)["approval_command"])}
    assert len(sh.of_type(rp, run, "leader.observed")) == 2  # baseline + the one change


def test_valid_approval_can_still_take_over_the_reported_worktree(af_bin: Path, tmp_path: Path):
    """§6: combining valid approval and takeover preserves both operations."""
    rp, body, blocked = _drifted(af_bin, tmp_path)
    run = body["run"]
    token = _token(sh.lines(blocked)["approval_command"])
    result = sh.af(rp, "continue", "--worktree", body["ws"]["name"],
                   "--approve", token, "--take-over", extra_env=HOST)
    assert result.returncode == 0, result.stdout + result.stderr
    assert len(sh.of_type(rp, run, "approval.leader_drift_ack")) == 1
    assert len(sh.of_type(rp, run, "attempt.reserved")) == 2
    assert "binding_takeover" in sh.lines(result)
    assert not sh.of_type(rp, run, "edge.taken")


def test_refusal_reports_step_skipped_even_when_requested_lock_recovery_is_recorded(af_bin: Path, tmp_path: Path):
    """§6: explicit lock recovery may record, while refused approval cannot rotate."""
    import os

    rp, body, _ = _drifted(af_bin, tmp_path)
    run = body["run"]
    lock = rp.common / "worktrees" / f"int-{run}" / "index.lock"
    lock.write_text("")
    os.utime(lock, (1_700_000_000, 1_700_000_000))
    refused = sh.af(rp, "continue", "--worktree", f"int-{run}", "--take-over", "--clear-stale-lock",
                    "--approve", "invalid", cwd=sh.ws_of(body), extra_env=HOST)
    assert refused.returncode == 2, refused.stdout + refused.stderr
    assert not lock.exists() and len(sh.of_type(rp, run, "ws.lock_cleared")) == 1
    assert not sh.of_type(rp, run, "approval.leader_drift_ack")
    assert len(sh.of_type(rp, run, "attempt.reserved")) == 1
    assert not sh.of_type(rp, run, "edge.taken")
    assert "binding_takeover" not in sh.lines(refused)
    assert "approval and step execution skipped" in refused.stderr
    assert "nothing recorded" not in refused.stderr


@pytest.mark.parametrize("token_kind", ["applied", "forged"])
@pytest.mark.parametrize("delayed_plan", [False, True])
@pytest.mark.parametrize("take_over", [False, True])
def test_refused_approval_never_executes_a_new_action(af_bin: Path, tmp_path: Path,
                                                    token_kind, delayed_plan, take_over):
    """원장 #169·#291 — 유지: 승인 거부 뒤 전진/회전 0, 정상 새 명령은 진행 (#74)."""
    rp = sh.setup(af_bin, tmp_path, files=PY)
    body, _ = sh.ok_start(rp, "--spec", str(sh.spec_file(rp, "- S1: the work (verify: manual)\n")))
    run, ws = body["run"], sh.ws_of(body)
    (rp.leader / "README.md").write_text("the user edits the leader\n")
    blocked = sh.af(rp, "continue", "--run", run, extra_env=HOST)
    token = _token(sh.lines(blocked)["approval_command"])
    first = sh.af(rp, "continue", "--run", run, "--approve", token, extra_env=HOST)
    assert first.returncode == 0, first.stdout + first.stderr
    assert sh.of_type(rp, run, "edge.taken")[-1]["payload"]["to_path"] == "plan"
    # The first successful response is lost. Other legitimate work may arrive
    # before its old approval command is redelivered.
    if delayed_plan:
        plan = sh.submit_plan(rp, run, extra_env=HOST)
        assert plan.returncode == 0, plan.stdout + plan.stderr
    before = sh.ledger_path(rp, run).read_bytes()
    extra = ("--take-over",) if take_over else ()
    refused = sh.af(rp, "continue", "--worktree", body["ws"]["name"], "--approve",
                    token if token_kind == "applied" else "not-a-valid-approval-token",
                    *extra, extra_env=HOST)
    assert refused.returncode == 2, refused.stdout + refused.stderr
    assert sh.ledger_path(rp, run).read_bytes() == before
    assert sh.report(refused)["appended"] == []
    assert "continue_receipt" not in sh.lines(refused)
    assert "binding_takeover" not in sh.lines(refused)
    assert len(sh.of_type(rp, run, "approval.leader_drift_ack")) == 1
    # A fresh command remains usable: neither blanket refusal nor a stuck run
    # can satisfy this guard. No implementation imports or forged ledger facts.
    if not delayed_plan:
        assert sh.submit_plan(rp, run, extra_env=HOST).returncode == 0
    if take_over:
        rotated = sh.af(rp, "continue", "--worktree", body["ws"]["name"], "--take-over", extra_env=HOST)
        assert rotated.returncode == 0, rotated.stdout + rotated.stderr
        assert len(sh.of_type(rp, run, "attempt.reserved")) == 2
    resumed = sh.af(rp, "continue", "--run", run, extra_env=HOST)
    assert resumed.returncode == 0, resumed.stdout + resumed.stderr
    assert sh.of_type(rp, run, "edge.taken")[-1]["payload"]["to_path"] == "work"
    assert sh.af(rp, "replay", "--run", run).returncode == 0


@pytest.mark.parametrize("phase", ["verify", "review"])
def test_refused_approval_does_not_start_controller_jobs(af_bin: Path, tmp_path: Path, phase):
    """§6: a refused token must not run a standing verify/review job either."""
    import graph_helpers as gh
    import subprocess

    repo = gh.repo(af_bin, tmp_path)
    sha = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=repo, text=True).strip()
    rows = gh.at_work()
    rows += [gh.tree(sha), lf.edge_taken("i3", "exited", "verify", "i4")]
    if phase == "review":
        rows += [gh.verify(sha), lf.edge_taken("i4", "green", "review", "i5")]
    run = gh.Run(af_bin, repo, 1, rows)
    before = run.ledger.read_bytes()
    refused = gh.af(af_bin, run.repo, "continue", "--run", run.run, "--approve", "invalid", extra=HOST)
    assert refused.returncode == 2, refused.stdout + refused.stderr
    assert run.ledger.read_bytes() == before
    assert sh.report(refused)["appended"] == []
    assert "verify" not in sh.report(refused)["observed"]
    assert "review" not in sh.report(refused)["observed"]
    # The same fixture without the token reaches the controller job. This
    # ledger fixture has no profile copy or providers: verify reports the
    # missing copy, review records unavailable slots. No real gates/models run.
    normal = run.cont()
    if phase == "verify":
        assert sh.report(normal)["observed"]["verify"] == "profile_copy_invalid"
    else:
        assert "evidence.review" in run.types(), normal.stdout + normal.stderr


def test_tripwire_passes_once_the_reported_status_is_approved(af_bin: Path, tmp_path: Path):
    """원장 #169 — 유지(status 축만 승인 가능하고 승인은 보고된 상태만 재기준선 — bound 세션의 tripwire도 승인 뒤 통과)."""
    rp = sh.setup(af_bin, tmp_path, files=PY)
    body, result = sh.ok_start(rp)
    run, ws = body["run"], sh.ws_of(body)
    assert sh.bind_output(rp, result, "af start --composition core-stage1", rp.leader).returncode == 0
    (rp.leader / "README.md").write_text("the user edits the leader\n")
    assert bh.tripwire(rp, "ls", ws).returncode == 2
    blocked = sh.af(rp, "continue", "--run", run, cwd=ws, extra_env=HOST)
    token = _token(sh.lines(blocked)["approval_command"])
    assert sh.af(rp, "continue", "--run", run, "--approve", token, cwd=ws, extra_env=HOST).returncode == 0
    for _ in range(3):
        assert bh.tripwire(rp, "ls", ws).returncode == 0
    (rp.leader / "README.md").write_text("an unreported edit\n")
    assert bh.tripwire(rp, "ls", ws).returncode == 2


def test_initial_spec_is_baselined_without_separate_confirmation(af_bin: Path, tmp_path: Path):
    """원장 #162 — 유지(초기 SPEC은 별도 승인 없이 rev 1 baseline; 사용자 터미널 실행·특정 승인 문구를 요구하지 않는다)."""
    rp = sh.setup(af_bin, tmp_path, files=PY)
    spec = sh.write(tmp_path / "spec.md", sh.SPEC)
    body, result = sh.ok_start(rp, "--spec", str(spec))
    baselined = sh.one(rp, body["run"], "spec.baselined")
    assert baselined["rev"] == 1 and baselined["cause"] == "initial"
    assert baselined["artifact_path"] == ".agent-flow/spec.md"
    assert [i["spec_id"] for i in baselined["items"]] == ["S1", "S2"]
    assert baselined["items"][0] == {"spec_id": "S1", "requirement": "adds a --flag option",
                                     "verifier": {"kind": "test", "target": "test_flag"}}
    assert baselined["items"][1]["verifier"] == {"kind": "manual", "target": None}
    artifact = sh.ws_of(body) / ".agent-flow" / "spec.md"
    assert artifact.read_bytes() == spec.read_bytes()
    assert baselined["artifact_digest"] == hashlib.sha256(spec.read_bytes()).hexdigest()
    kinds = [r["type"] for r in sh.records(rp, body["run"])]
    assert not any(k.startswith("approval.") or k == "spec.delta_confirmed" for k in kinds)
    assert body["spec_rev"] == 1
    assert sh.status_json(result)["approval_command"] is None
    assert lf.read_records(sh.ledger_path(rp, body["run"]))[0]["type"] == "run.created"


# --- the spec recorders (design §6 `spec approve`·`spec confirm`, R11 §4.1·§4.2, §20.2 PR 13) ---


def _approve(rp, ws_name: str, spec_id: str, rev: int, cwd: Path, env=HOST):
    return sh.af(rp, "spec", "approve", spec_id, "--worktree", ws_name, "--spec-rev", str(rev), cwd=cwd,
                 extra_env=env)


def test_spec_recorder_writes_only_the_active_run_of_its_checkout(af_bin: Path, tmp_path: Path):
    """원장 #370 — 유지(spec approve/confirm은 자기 checkout의 active run에만 기록; leader·sibling·다른 run의 int ws cwd와 다른 run을 가리키는 `--worktree`는 거부·레코드 0)."""
    rp = sh.setup(af_bin, tmp_path, files=PY)
    a, _ = sh.ok_start(rp, "--spec", str(sh.write(tmp_path / "a.md", sh.SPEC)))
    b, _ = sh.ok_start(rp, "--spec", str(sh.write(tmp_path / "b.md", sh.SPEC)), "--allow-dirty")
    sibling = tmp_path / "sibling"
    rp.git("worktree", "add", "-q", "-b", "sibling", str(sibling))
    ledgers = {r: sh.ledger_path(rp, r).read_bytes() for r in (a["run"], b["run"])}
    for cwd in (rp.leader, sibling, sh.ws_of(b)):
        refused = _approve(rp, a["ws"]["name"], "S2", 1, cwd)
        assert refused.returncode == 2, (cwd, refused.stdout, refused.stderr)
    for cwd in (sibling, sh.ws_of(b)):
        refused = sh.af(rp, "spec", "approve", "S2", "--worktree", a["ws"]["name"], "--run", a["run"],
                        "--spec-rev", "1", cwd=cwd, extra_env=HOST)
        assert refused.returncode == 2, (cwd, refused.stdout, refused.stderr)
    assert _approve(rp, b["ws"]["name"], "S2", 1, sh.ws_of(a)).returncode == 2
    assert {r: sh.ledger_path(rp, r).read_bytes() for r in ledgers} == ledgers
    ok = _approve(rp, a["ws"]["name"], "S2", 1, sh.ws_of(a))
    assert ok.returncode == 0, ok.stdout + ok.stderr
    assert len(sh.of_type(rp, a["run"], "approval.spec_item")) == 1
    assert sh.ledger_path(rp, b["run"]).read_bytes() == ledgers[b["run"]]


def test_concurrent_manual_spec_approvals_are_all_preserved(af_bin: Path, tmp_path: Path):
    """원장 #210 — 유지(서로 다른 manual 항목 16개의 동시 `spec approve`는 전부 보존 — 낡은 tail에 append하지 않고 lock 안에서 다시 읽는다; 같은 항목 중복은 no-op)."""
    import subprocess

    import install_helpers as ih

    rp = sh.setup(af_bin, tmp_path, files=PY)
    text = "".join(f"- S{i}: manual item {i} (verify: manual)\n" for i in range(16))
    body, _ = sh.ok_start(rp, "--spec", str(sh.write(tmp_path / "spec.md", text)))
    ws, name = sh.ws_of(body), body["ws"]["name"]
    procs = [subprocess.Popen([str(rp.binary), "spec", "approve", f"S{i}", "--worktree", name, "--spec-rev", "1"],
                              cwd=ws, env=ih.env(rp.home, HOST), stdout=subprocess.PIPE,
                              stderr=subprocess.PIPE, text=True) for i in range(16)]
    for proc in procs:
        out, err = proc.communicate(timeout=120)
        assert proc.returncode == 0, out + err
    approvals = [r["payload"]["spec_id"] for r in sh.of_type(rp, body["run"], "approval.spec_item")]
    assert sorted(approvals) == sorted(f"S{i}" for i in range(16))
    lf.read_records(sh.ledger_path(rp, body["run"]))  # one valid chain
    again = _approve(rp, name, "S3", 1, ws)
    assert again.returncode == 0
    assert len(sh.of_type(rp, body["run"], "approval.spec_item")) == 16
