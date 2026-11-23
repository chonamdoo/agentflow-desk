"""Mid-run recorder guards (design §5 `spec.observed`·§6 recorders·§13(d), R11 midrun r1 §4·§5.2, §20.2 PR 13).

A started run (``af start --spec``) keeps its SPEC artifact in the int ws at
``.agent-flow/spec.md``. ``continue`` reads it every time and records
``spec.observed{observation_seq, artifact_digest, delta_digest|null, items[],
secret_shaped}`` only when ``(artifact_digest, delta_digest)`` differs from
the previous observation. A pending delta (latest ``delta_digest`` non-null
and no ``spec.delta_confirmed`` with that digest) withholds the run-scope
forward edges: Decision ``wait{on: spec_delta_pending}`` (exit 0), or
``blocked(approval_unavailable)`` for a CI-principal run. The recorders are
called by the agent after the user's chat confirmation, from the run's int
ws, and print one JSON line ``{run, result, ...}``:

- ``af spec confirm --worktree <int> --spec-rev <n> --delta <digest>`` →
  ``spec.delta_confirmed{rev n+1}``;
- ``af spec approve <spec-id> --worktree <int> --spec-rev <n>`` →
  ``approval.spec_item`` (a ``manual`` verifier);
- ``af policy override <key> <value> --worktree <int> [--run <id>]`` →
  ``policy.override{source: user, effective: true}`` (keys
  ``provider_retry.max``·``max_schema_errors``·``render.max_tokens``, inside
  the envelope, human/harness principal, allowed while blocked).

Every refusal is rc 2 and leaves the ledger bytes unchanged.
"""

from __future__ import annotations

import json
import re
from pathlib import Path

import pytest

import ledger_fixture as lf
import start_helpers as sh

PY = {"pyproject.toml": "[project]\nname = \"x\"\n"}
HOST = {"CLAUDECODE": "1"}  # a host session: the principal is the human at the chat
SPEC = "- S1: adds a --flag option (verify: test test_flag)\n- S2: the change works (verify: manual)\n"
# Built at run time: no credential-shaped literal sits in the repository.
SECRET = "ghp_" + "Zq9" * 12
CONFIRM = re.compile(r"af spec confirm --worktree (int-\S+) --spec-rev (\d+) --delta ([0-9a-f]{64})")


def _started(af_bin: Path, tmp_path: Path, spec: str = SPEC, *args: str):
    rp = sh.setup(af_bin, tmp_path, files=PY)
    body, _ = sh.ok_start(rp, "--spec", str(sh.write(tmp_path / "spec-in.md", spec)), *args)
    return rp, body


def _artifact(body: dict) -> Path:
    return sh.ws_of(body) / sh.SPEC_PATH


def _cont(rp, body, env=HOST):
    return sh.af(rp, "continue", "--worktree", body["ws"]["name"], cwd=sh.ws_of(body), extra_env=env)


def _af_ws(rp, body, *args, env=HOST, cwd=None):
    return sh.af(rp, *args, cwd=cwd or sh.ws_of(body), extra_env=env)


def _confirm(rp, body, rev, digest, env=HOST, cwd=None):
    return _af_ws(rp, body, "spec", "confirm", "--worktree", body["ws"]["name"], "--spec-rev", str(rev),
                  "--delta", digest, env=env, cwd=cwd)


def _observed(rp, run):
    return [r["payload"] for r in sh.of_type(rp, run, "spec.observed")]


def _ledger(rp, run) -> bytes:
    return sh.ledger_path(rp, run).read_bytes()


def _decision(result) -> dict:
    return sh.report(result)["decision"]


PENDING = {"decision": "wait", "on": "spec_delta_pending"}


def test_pending_spec_delta_withholds_run_scope_forward_transitions(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §5 `spec.observed`·§6 `wait.on`·§14.1 대기 행(R11 §5.2): artifact가 최신 rev와 다르면 `continue`가 `spec.observed`를 변화 시만 기록하고 run-scope forward 전이를 보류한다(`wait(spec_delta_pending)`, exit 0, 전진 0)."""
    rp, body = _started(af_bin, tmp_path)
    run = body["run"]
    _artifact(body).write_text(SPEC + "- S3: logs the flag (verify: test test_log)\n", encoding="utf-8")
    first = _cont(rp, body)
    assert first.returncode == 0, first.stdout + first.stderr
    assert _decision(first) == PENDING
    [obs] = _observed(rp, run)
    assert obs["observation_seq"] == 1 and obs["secret_shaped"] is False
    assert re.fullmatch(r"[0-9a-f]{64}", obs["delta_digest"])
    assert obs["items"] == [{"kind": "added", "spec_id": "S3", "requirement_before": None,
                             "requirement_after": "logs the flag",
                             "verifier": {"kind": "test", "target": "test_log"}}]
    assert not sh.of_type(rp, run, "edge.taken")
    ledger = _ledger(rp, run)
    again = _cont(rp, body)
    assert _decision(again) == PENDING
    assert _ledger(rp, run) == ledger  # same observation, same Decision: nothing recorded


def test_reverting_the_spec_artifact_clears_pending_with_an_observation_record(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — R11 §4.1·§5.2(J C1): 복원은 다른 관측이라 `spec.observed{delta_digest: null}` 1건이 남고 상태 fact 없이 `wait`가 풀린다."""
    rp, body = _started(af_bin, tmp_path)
    run = body["run"]
    _artifact(body).write_text(SPEC.replace("a --flag option", "a --flag switch"), encoding="utf-8")
    assert _decision(_cont(rp, body)) == PENDING
    assert _observed(rp, run)[0]["items"][0]["kind"] == "modified"
    _artifact(body).write_text(SPEC, encoding="utf-8")
    resumed = _cont(rp, body)
    assert resumed.returncode == 0, resumed.stdout + resumed.stderr
    assert _decision(resumed) != PENDING
    assert [o["delta_digest"] for o in _observed(rp, run)][1] is None
    assert not sh.of_type(rp, run, "spec.delta_confirmed")
    assert sh.of_type(rp, run, "edge.taken")


def test_status_during_pending_delta_is_read_only_and_carries_no_token(af_bin: Path, tmp_path: Path):
    """원장 #291 — 유지(pending delta의 `status`는 읽기 전용·token 없음) — 설계 §5 pending spec delta: `status`는 blocked가 아니고 `reason: spec_delta_pending`·`next_command = af status --worktree <int>`·`approval_command` 없음·`detail`에 since seq·delta 요약·에이전트 향 recorder 명령."""
    rp, body = _started(af_bin, tmp_path)
    run, ws = body["run"], body["ws"]["name"]
    _artifact(body).write_text(SPEC + "- S3: logs the flag (verify: test test_log)\n", encoding="utf-8")
    pending = _cont(rp, body)
    status = sh.status_json(pending)
    assert status["status"] == "running" and status["reason"] == "spec_delta_pending"
    assert status["next_command"] == f"af status --worktree {ws}"
    assert status["approval_command"] is None and "approval_command" not in sh.lines(pending)
    ledger = _ledger(rp, run)
    shown = sh.af(rp, "status", "--worktree", ws, extra_env=HOST)
    assert _ledger(rp, run) == ledger
    detail = sh.status_json(shown)["detail"]
    [obs] = _observed(rp, run)
    seq = sh.of_type(rp, run, "spec.observed")[0]["seq"]
    assert f"since seq {seq}" in detail and "added S3" in detail
    match = CONFIRM.search(detail)
    assert match and match.groups() == (ws, "1", obs["delta_digest"])
    assert "--approve" not in detail


def test_spec_delta_recorder_requires_spec_rev_and_delta_and_recomputes_under_lock(af_bin: Path, tmp_path: Path):
    """원장 #162 — 유지(delta는 대화 승인 뒤 run-local confirm; 두 인자 필수·lock 안 재계산·변조 거부): 인자 생략·digest 불일치·stale rev·관측 뒤 artifact 변경은 rc 2·레코드 0; 일치하면 `spec.delta_confirmed{rev 2, supersedes_rev 1}`이고 둘째 confirm은 거부."""
    rp, body = _started(af_bin, tmp_path)
    run, ws = body["run"], body["ws"]["name"]
    _artifact(body).write_text(SPEC + "- S3: logs the flag (verify: test test_log)\n", encoding="utf-8")
    _cont(rp, body)
    digest = _observed(rp, run)[0]["delta_digest"]
    ledger = _ledger(rp, run)
    for args in (["spec", "confirm", "--worktree", ws, "--spec-rev", "1"],
                 ["spec", "confirm", "--worktree", ws, "--delta", digest],
                 ["spec", "confirm", "--spec-rev", "1", "--delta", digest]):
        assert _af_ws(rp, body, *args).returncode == 2
    assert _confirm(rp, body, 1, "0" * 64).returncode == 2
    assert _confirm(rp, body, 2, digest).returncode == 2
    _artifact(body).write_text(SPEC + "- S3: logs the flag twice (verify: test test_log)\n", encoding="utf-8")
    changed = _confirm(rp, body, 1, digest)
    assert changed.returncode == 2, changed.stdout + changed.stderr
    assert _ledger(rp, run) == ledger
    _artifact(body).write_text(SPEC + "- S3: logs the flag (verify: test test_log)\n", encoding="utf-8")
    ok = _confirm(rp, body, 1, digest)
    assert ok.returncode == 0, ok.stdout + ok.stderr
    assert json.loads(ok.stdout.splitlines()[0])["result"] == "confirmed"
    [confirmed] = [r["payload"] for r in sh.of_type(rp, run, "spec.delta_confirmed")]
    assert confirmed["rev"] == 2 and confirmed["supersedes_rev"] == 1
    assert confirmed["delta_digest"] == digest and confirmed["items"] == _observed(rp, run)[0]["items"]
    assert confirmed["authorized_by"]["kind"] == "human" and confirmed["authorized_by"]["channel"] == "chat"
    assert confirmed["recorded_by"]["kind"] == "agent"
    again = _confirm(rp, body, 1, digest)
    assert again.returncode == 2 and len(sh.of_type(rp, run, "spec.delta_confirmed")) == 1
    resumed = _cont(rp, body)
    assert _decision(resumed) != PENDING


def test_spec_delta_recorder_writes_only_the_active_run_of_its_int_checkout(af_bin: Path, tmp_path: Path):
    """원장 #370 — 유지(spec confirm은 자기 checkout의 active run에만; leader·sibling·다른 run의 ws cwd 거부) + 설계 §13 D-R15: CI principal 거부."""
    rp, body = _started(af_bin, tmp_path)
    run = body["run"]
    _artifact(body).write_text(SPEC + "- S3: logs the flag (verify: test test_log)\n", encoding="utf-8")
    _cont(rp, body)
    digest = _observed(rp, run)[0]["delta_digest"]
    ledger = _ledger(rp, run)
    sibling = rp.tmp / "sibling"
    rp.git("worktree", "add", "-q", "-b", "sibling", str(sibling))
    other, _ = sh.ok_start(rp, "--allow-dirty")
    for cwd in (rp.leader, sibling, sh.ws_of(other)):
        refused = _confirm(rp, body, 1, digest, cwd=cwd)
        assert refused.returncode == 2, (cwd, refused.stdout, refused.stderr)
    for cwd in (sibling, sh.ws_of(other)):
        refused = sh.af(rp, "spec", "confirm", "--worktree", body["ws"]["name"], "--run", run,
                        "--spec-rev", "1", "--delta", digest, cwd=cwd, extra_env=HOST)
        assert refused.returncode == 2, (cwd, refused.stdout, refused.stderr)
    assert _confirm(rp, body, 1, digest, env={"CI": "true"}).returncode == 2
    assert _ledger(rp, run) == ledger
    assert _confirm(rp, body, 1, digest).returncode == 0


def test_recorder_refuses_secret_shaped_spec_items_before_append(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §13(d)·§5 공통 비밀 검사(product-gaps G-P7): recorder는 비밀 모양 요구문을 append 전에 거부한다(rc 2·필드 경로 표시·레코드 0·원문도 마스킹본도 ledger에 없음)."""
    rp, body = _started(af_bin, tmp_path)
    run = body["run"]
    _artifact(body).write_text(SPEC + f"- S3: call the api with {SECRET} (verify: manual)\n", encoding="utf-8")
    _cont(rp, body)
    [obs] = _observed(rp, run)
    ledger = _ledger(rp, run)
    refused = _confirm(rp, body, 1, obs["delta_digest"])
    assert refused.returncode == 2
    assert "secret" in (refused.stdout + refused.stderr)
    assert "items[0].requirement_after" in (refused.stdout + refused.stderr)
    assert SECRET not in refused.stdout + refused.stderr
    assert _ledger(rp, run) == ledger
    assert SECRET.encode() not in ledger and SECRET[4:].encode() not in ledger
    assert not sh.of_type(rp, run, "spec.delta_confirmed")


def test_secret_shaped_spec_artifact_is_observed_without_text_and_the_run_resumes_after_cleanup(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §5·§9·§13(d) v2.10 high 1: 비밀 모양 문자열이 든 spec.md는 원문 없는 fact `spec.observed{items: [], secret_shaped: true, artifact_digest, delta_digest}`로 관측되고 `status.detail`이 치우라고 안내하며, 파일을 고치면 같은 run이 다음 관측에서 재개한다."""
    rp, body = _started(af_bin, tmp_path)
    run = body["run"]
    _artifact(body).write_text(SPEC + f"- S3: call the api with {SECRET} (verify: manual)\n", encoding="utf-8")
    waiting = _cont(rp, body)
    assert waiting.returncode == 0, waiting.stdout + waiting.stderr
    assert _decision(waiting) == PENDING
    [obs] = _observed(rp, run)
    assert obs["secret_shaped"] is True and obs["items"] == []
    assert re.fullmatch(r"[0-9a-f]{64}", obs["artifact_digest"]) and obs["delta_digest"]
    ledger = _ledger(rp, run)
    assert SECRET.encode() not in ledger and SECRET[4:].encode() not in ledger
    assert b"***" not in ledger and b"REDACTED" not in ledger.upper()
    detail = sh.status_json(sh.af(rp, "status", "--worktree", body["ws"]["name"], extra_env=HOST))["detail"]
    assert "secret-shaped" in detail and SECRET not in detail
    assert not CONFIRM.search(detail)  # nothing to confirm: clean the file first
    assert _confirm(rp, body, 1, obs["delta_digest"]).returncode == 2
    _artifact(body).write_text(SPEC + "- S3: call the api with the configured key (verify: manual)\n",
                               encoding="utf-8")
    cleaned = _cont(rp, body)
    assert _decision(cleaned) == PENDING
    clean = _observed(rp, run)[-1]
    assert clean["secret_shaped"] is False and clean["items"][0]["spec_id"] == "S3"
    assert _confirm(rp, body, 1, clean["delta_digest"]).returncode == 0
    resumed = _cont(rp, body)
    assert resumed.returncode == 0 and _decision(resumed) != PENDING
    assert SECRET[4:].encode() not in _ledger(rp, run)


def test_spec_item_over_1kib_is_rejected_by_the_recorder(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §8.3 G-P6 필드 상한(잠정 §31): spec item 요구문은 1 KiB 이하 — 1025 바이트는 `spec confirm` rc 2·레코드 0, 1024 바이트는 확정된다."""
    rp, body = _started(af_bin, tmp_path)
    run = body["run"]
    _artifact(body).write_text(SPEC + "- S3: " + "x" * 1025 + " (verify: manual)\n", encoding="utf-8")
    _cont(rp, body)
    ledger = _ledger(rp, run)
    over = _confirm(rp, body, 1, _observed(rp, run)[-1]["delta_digest"])
    assert over.returncode == 2 and "1024" in over.stdout + over.stderr
    assert _ledger(rp, run) == ledger
    _artifact(body).write_text(SPEC + "- S3: " + "x" * 1024 + " (verify: manual)\n", encoding="utf-8")
    _cont(rp, body)
    assert _confirm(rp, body, 1, _observed(rp, run)[-1]["delta_digest"]).returncode == 0


def test_ci_principal_pending_delta_is_blocked_approval_unavailable(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — R11 §4.3·D13(§14.1 대기 행): `--no-approval`(CI principal) run의 pending delta는 자동 확정 없이 `blocked(approval_unavailable)` exit 2."""
    rp = sh.setup(af_bin, tmp_path, files=PY)
    body, _ = sh.ok_start(rp, "--spec", str(sh.write(tmp_path / "s.md", SPEC)), "--no-approval",
                          extra_env={"CI": "true"})
    _artifact(body).write_text(SPEC + "- S3: logs the flag (verify: test test_log)\n", encoding="utf-8")
    blocked = _cont(rp, body, env={"CI": "true"})
    assert blocked.returncode == 2, blocked.stdout + blocked.stderr
    assert _decision(blocked) == {"decision": "blocked", "reason": "approval_unavailable"}


def test_deleted_criterion_is_not_required_after_confirmation(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — R11 §5.4 삭제 criterion: `deleted` 확정 뒤 그 항목은 rev 2 집합에서 빠져 `done`·`spec_check`가 요구하지 않는다(pending 동안은 `done_unmet{spec_delta_unconfirmed}`)."""
    rp, body = _started(af_bin, tmp_path)
    run = body["run"]
    _artifact(body).write_text("- S1: adds a --flag option (verify: test test_flag)\n", encoding="utf-8")
    _cont(rp, body)
    [obs] = _observed(rp, run)
    assert obs["items"] == [{"kind": "deleted", "spec_id": "S2", "requirement_before": "the change works",
                             "requirement_after": None, "verifier": {"kind": "manual", "target": None}}]
    assert _confirm(rp, body, 1, obs["delta_digest"]).returncode == 0
    _cont(rp, body)
    plan = sh.submit_plan(rp, run, sh.plan_body(("S1",), spec_rev=2), extra_env=HOST)
    assert plan.returncode == 0, plan.stdout + plan.stderr
    s2 = sh.submit_plan(rp, run, sh.plan_body(("S1", "S2"), spec_rev=2), extra_env=HOST, name="p2.json")
    assert json.loads(s2.stdout)["result"] != "validated"


def test_manual_approval_is_bound_to_item_digest_and_survives_unchanged_revisions(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — R11 §4.2 D-R20: `spec approve`는 rev n의 `manual` 항목에만 `approval.spec_item{spec_id, item_digest, spec_rev}`를 남기고(같은 항목 중복은 no-op, 비-manual·없는 항목·stale rev·CI는 rc 2), 내용이 같은 항목은 다음 rev에서도 유효하다."""
    rp, body = _started(af_bin, tmp_path)
    run, ws = body["run"], body["ws"]["name"]

    def approve(spec_id, rev, env=HOST):
        return _af_ws(rp, body, "spec", "approve", spec_id, "--worktree", ws, "--spec-rev", str(rev), env=env)

    ledger = _ledger(rp, run)
    for args, env in ((("S1", 1), HOST), (("S9", 1), HOST), (("S2", 2), HOST), (("S2", 1), {"CI": "true"})):
        assert approve(*args, env=env).returncode == 2, args
    assert _ledger(rp, run) == ledger
    ok = approve("S2", 1)
    assert ok.returncode == 0, ok.stdout + ok.stderr
    [a] = [r["payload"] for r in sh.of_type(rp, run, "approval.spec_item")]
    assert a["spec_id"] == "S2" and a["spec_rev"] == 1 and re.fullmatch(r"[0-9a-f]{64}", a["item_digest"])
    assert a["authorized_by"]["kind"] == "human" and a["recorded_by"]["kind"] == "agent"
    ledger = _ledger(rp, run)
    dup = approve("S2", 1)
    assert dup.returncode == 0 and json.loads(dup.stdout.splitlines()[0])["result"] == "unchanged"
    assert _ledger(rp, run) == ledger


def test_policy_override_recorder_accepts_only_enumerated_keys_within_envelope_from_human_or_harness(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §6 `policy override`(v2.10 high 2)·§16 envelope(잠정 §31): 열거 키 `{provider_retry.max, max_schema_errors, render.max_tokens}`만, `override_max`(10·30) 안, principal human/harness(CI rc 2)일 때 `policy.override{source: user, effective: true, authorized_by, recorded_by}` 1건; 열거 밖 키·범위 밖·정수 아님·같은 값 중복·leader cwd(`--run` 없이)는 rc 2·레코드 0."""
    rp, body = _started(af_bin, tmp_path)
    run, ws = body["run"], body["ws"]["name"]

    def override(key, value, env=HOST, cwd=None, *extra):
        return _af_ws(rp, body, "policy", "override", key, str(value), "--worktree", ws, *extra, env=env, cwd=cwd)

    ledger = _ledger(rp, run)
    for key, value, env in (("max_attempts", 9, HOST), ("model", 1, HOST), ("provider_retry.max", 11, HOST),
                            ("max_schema_errors", 31, HOST), ("provider_retry.max", "five", HOST),
                            ("provider_retry.max", -1, HOST), ("provider_retry.max", 3, HOST),
                            ("provider_retry.max", 5, {"CI": "true"})):
        refused = override(key, value, env)
        assert refused.returncode == 2, (key, value, refused.stdout, refused.stderr)
    assert override("provider_retry.max", 5, HOST, rp.leader).returncode == 2
    assert _ledger(rp, run) == ledger
    ok = override("provider_retry.max", 10)
    assert ok.returncode == 0, ok.stdout + ok.stderr
    [o] = [r["payload"] for r in sh.of_type(rp, run, "policy.override")]
    assert {k: o[k] for k in ("key", "value", "source", "effective")} == {
        "key": "provider_retry.max", "value": 10, "source": "user", "effective": True}
    assert o["authorized_by"]["kind"] == "human" and o["recorded_by"]["kind"] == "agent"
    assert override("provider_retry.max", 10).returncode == 2  # the same value again
    from_leader = override("max_schema_errors", 30, HOST, rp.leader, "--run", run)
    assert from_leader.returncode == 0, from_leader.stdout + from_leader.stderr
    assert len(sh.of_type(rp, run, "policy.override")) == 2

    # The harness principal is recorded as `harness` (§13 D-R15: the run pins it).
    records = sh.records(rp, run)
    records[0]["payload"]["principal"] = "harness"
    lf.write_run(rp.common, run, records)
    harness = override("max_schema_errors", 20, {})
    assert harness.returncode == 0, harness.stdout + harness.stderr
    last = sh.of_type(rp, run, "policy.override")[-1]["payload"]
    assert last["authorized_by"]["kind"] == "harness" and last["authorized_by"]["channel"] == "harness"


def test_exhausted_provider_retry_resumes_only_after_an_effective_override_fact(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §6 해소 표 `provider_unavailable`·INV-9(v2.10 high 2): 재시도 소진(`exhausted: true`)은 단순 `continue`·`effective: false` fact로 풀리지 않고, blocked 상태에서 허용되는 recorder `af policy override provider_retry.max`의 effective fact 뒤 `continue`로 같은 run이 재개한다(resume-closed, 사람 파일 수정 0)."""
    rp, body = _started(af_bin, tmp_path)
    run = body["run"]
    sh.commit_spec(rp, sh.ws_of(body))
    assert _cont(rp, body).returncode == 0
    assert sh.submit_plan(rp, run, sh.plan_body(("S1", "S2")), extra_env=HOST).returncode == 0
    assert _decision(_cont(rp, body)) == {"decision": "render"}
    records = sh.records(rp, run)
    attempt = [r for r in records if r["type"] == "attempt.reserved"][-1]["payload"]["attempt"]
    errors = [lf.provider_error(f"c{i}", "overloaded", attempt=attempt) for i in range(4)]
    lf.write_run(rp.common, run, records + errors)
    blocked = _cont(rp, body)
    assert blocked.returncode == 2
    assert _decision(blocked)["reason"] == "provider_unavailable" and _decision(blocked)["exhausted"] is True
    again = _cont(rp, body)
    assert again.returncode == 2 and _decision(again)["exhausted"] is True
    records = sh.records(rp, run)
    lf.write_run(rp.common, run, records + [lf.policy_override("provider_retry.max", 6, effective=False)])
    assert _decision(_cont(rp, body))["exhausted"] is True
    raised = _af_ws(rp, body, "policy", "override", "provider_retry.max", "6", "--worktree", body["ws"]["name"])
    assert raised.returncode == 0, raised.stdout + raised.stderr
    resumed = _cont(rp, body)
    assert _decision(resumed)["exhausted"] is False
    records = sh.records(rp, run)
    lf.write_run(rp.common, run, records + [lf.cost_call("ok1", attempt=attempt)])
    done = _cont(rp, body)
    assert done.returncode == 0, done.stdout + done.stderr
    assert _decision(done)["decision"] != "blocked"


def _observed_pending(digest: str = lf.DIGEST) -> dict:
    return lf.rec("spec.observed", {"observation_seq": 1, "artifact_digest": lf.DIGEST, "delta_digest": digest,
                                    "items": [{"kind": "added", "spec_id": "S9", "requirement_before": None,
                                               "requirement_after": "one more",
                                               "verifier": {"kind": "manual", "target": None}}],
                                    "secret_shaped": False})


def test_pending_spec_delta_blocks_done_as_done_unmet(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §9 완료 의미·R11 §5.2(fixture ledger): pending delta는 run-scope forward 전이(`review.approve`)를 `wait`로 보류하고(`replay`도 같은 Decision), 이미 `done` 노드에 있으면 `done_unmet{spec_delta_unconfirmed}`이다."""
    import graph_helpers as gh

    repo = gh.repo(af_bin, tmp_path)

    def at_review(n: int) -> gh.Run:
        run = gh.Run(af_bin, repo, n, [lf.run_created(), lf.policy_pinned(), lf.bundle_pinned(), *lf.to_work(),
                                       lf.attempt_reserved("t1", 1)])
        run.add(gh.tree(lf.SHA_B), lf.edge_taken(run.active(), "exited", "verify", run.next_invocation()),
                gh.verify(lf.SHA_B))
        assert run.decision() == gh.AT_REVIEW  # no pinned reviewer → empty pool
        return run

    waiting = at_review(1)
    waiting.add(gh.review(lf.SHA_B), gh.review(lf.SHA_B, reviewer="fixture-b"), gh.spec_met(lf.SHA_B),
                _observed_pending())
    assert waiting.decision() == PENDING
    assert waiting.replay()[1]["final"] == PENDING  # the ledger's Decision (INV-1·2)
    assert "run.done" not in waiting.types()

    at_done = at_review(2)
    at_done.add(gh.review(lf.SHA_B), gh.review(lf.SHA_B, reviewer="fixture-b"), gh.spec_met(lf.SHA_B),
                lf.rec("spec.checked", {"result": "met", "missing": []}),
                lf.edge_taken(at_done.active(), "met", "done", at_done.next_invocation()), _observed_pending())
    decision = at_done.decision()
    assert decision["reason"] == "done_unmet" and "spec_delta_unconfirmed" in decision["missing"]
    assert "run.done" not in at_done.types()


def _pending_digest(rp, body) -> tuple[int, str]:
    status = sh.af(rp, "status", "--worktree", body["ws"]["name"], cwd=sh.ws_of(body), extra_env=HOST)
    m = CONFIRM.search(status.stdout)
    assert m, status.stdout
    return int(m.group(2)), m.group(3)


def test_a_past_confirmation_does_not_resolve_a_new_observation_of_the_same_delta(af_bin: Path, tmp_path: Path):
    """원장 #162 — 유지(확정은 그것이 확정하는 pending 관측의 `delta_digest`에 결속) — R11 §5.2 "최신 관측 **뒤** 같은 digest의 확정": A→B 확정·B→A 확정 뒤 다시 A→B로 편집한 관측은 첫 A→B 확정의 digest와 같아도 pending이다(run-scope 전진·DONE 우회 없음)."""
    rp, body = _started(af_bin, tmp_path)
    a, b = SPEC, SPEC.replace("a --flag option", "a --flag switch")
    first = None
    for text in (b, a):
        _artifact(body).write_text(text, encoding="utf-8")
        assert _decision(_cont(rp, body)) == PENDING
        rev, digest = _pending_digest(rp, body)
        first = first or digest
        confirmed = _confirm(rp, body, rev, digest)
        assert confirmed.returncode == 0, confirmed.stdout + confirmed.stderr
    _artifact(body).write_text(b, encoding="utf-8")
    again = _cont(rp, body)
    assert _decision(again) == PENDING, again.stdout
    assert _pending_digest(rp, body)[1] == first  # the same delta, observed after both confirmations


def test_override_cap_is_the_envelope_pinned_at_start(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §6·§16 `policy_envelope.override_max`: `start`가 `team.yaml` ∩ kit 상수를 `bundle.pinned.policy_envelope.override_max`에 pin하고 recorder는 그 pin만 읽는다 — 팀 상한 4를 넘는 값은 rc 2·레코드 0, run 중 `team.yaml`을 올려도 상한은 그대로."""
    rp = sh.setup(af_bin, tmp_path, files=PY)
    sh.team(rp, "schema: 1\npolicy_envelope:\n  override_max: {provider_retry.max: 4}\n")
    body, _ = sh.ok_start(rp, "--spec", str(sh.write(tmp_path / "spec-in.md", SPEC)))
    run, ws = body["run"], body["ws"]["name"]
    [pinned] = sh.of_type(rp, run, "bundle.pinned")
    assert pinned["payload"]["policy_envelope"]["override_max"] == {
        "provider_retry.max": 4, "max_schema_errors": 30, "render.max_tokens": 32000,
        "decisions.max_total": 12}

    def override(key, value):
        return _af_ws(rp, body, "policy", "override", key, str(value), "--worktree", ws)

    ledger = _ledger(rp, run)
    assert override("provider_retry.max", 5).returncode == 2
    assert _ledger(rp, run) == ledger
    sh.team(rp, "schema: 1\npolicy_envelope:\n  override_max: {provider_retry.max: 10}\n")
    assert override("provider_retry.max", 6).returncode == 2
    assert _ledger(rp, run) == ledger
    ok = override("provider_retry.max", 4)
    assert ok.returncode == 0, ok.stdout + ok.stderr


def test_a_deleted_or_unreadable_spec_artifact_is_a_fail_closed_pending_observation(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §5 관측(R11 §5.2, fail-closed): baseline 뒤 artifact를 지우면 `continue`가 원문 없는 `spec.observed`(pending)를 남기고 전진을 보류하며 `spec confirm`은 거부한다; 읽을 수 없는 경로(디렉터리)도 같다; 되돌리면 같은 run이 재개한다."""
    rp, body = _started(af_bin, tmp_path)
    run = body["run"]
    path = _artifact(body)
    path.unlink()
    gone = _cont(rp, body)
    assert gone.returncode == 0, gone.stdout + gone.stderr
    assert _decision(gone) == PENDING
    [obs] = _observed(rp, run)
    assert obs["items"] == [] and re.fullmatch(r"[0-9a-f]{64}", obs["delta_digest"])
    ledger = _ledger(rp, run)
    assert _confirm(rp, body, 1, obs["delta_digest"]).returncode == 2
    assert _ledger(rp, run) == ledger
    path.mkdir()
    assert _decision(_cont(rp, body)) == PENDING
    path.rmdir()
    path.write_text(SPEC, encoding="utf-8")
    resumed = _cont(rp, body)
    assert _decision(resumed) != PENDING, resumed.stdout
    assert sh.of_type(rp, run, "edge.taken")


def test_plan_submit_is_refused_while_a_spec_delta_is_pending(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — R11 §5.2 보류 대상 `plan.validated`: plan 노드에서 SPEC이 바뀌어 pending이면 `af plan submit`은 rc 2이고 `plan.proposed`·`plan.validated`를 포함해 아무것도 기록하지 않는다(ledger 바이트 불변)."""
    rp, body = _started(af_bin, tmp_path)
    run = body["run"]
    sh.commit_spec(rp, sh.ws_of(body))
    assert _cont(rp, body).returncode == 0
    _artifact(body).write_text(SPEC + "- S3: logs the flag (verify: test test_log)\n", encoding="utf-8")
    assert _decision(_cont(rp, body)) == PENDING
    ledger = _ledger(rp, run)
    refused = sh.submit_plan(rp, run, sh.plan_body(("S1", "S2")), extra_env=HOST)
    assert refused.returncode == 2, refused.stdout + refused.stderr
    assert _ledger(rp, run) == ledger
    assert not sh.of_type(rp, run, "plan.validated")


# --- §18 R11 names closed by `feat/1a-guard-coherence` (design §32.x) ---------------------


def test_superseding_delta_replaces_the_pending_digest(af_bin: Path, tmp_path: Path):
    """원장 #162 — 유지(확정은 그것이 확정하는 pending 관측의 `delta_digest`에 결속) — R11 §5.2: 확정 전에 artifact가 다시 바뀌면 다음 `continue`가 새 `spec.observed`(새 `delta_digest`)를 남기고 pending은 그 digest로 바뀐다 — 옛 digest의 confirm은 rc 2·기록 0, 새 digest의 confirm은 rev 2를 확정한다."""
    rp, body = _started(af_bin, tmp_path)
    run = body["run"]
    _artifact(body).write_text(SPEC + "- S3: logs the flag (verify: test test_log)\n", encoding="utf-8")
    assert _decision(_cont(rp, body)) == PENDING
    _artifact(body).write_text(SPEC + "- S3: logs the flag twice (verify: test test_log)\n", encoding="utf-8")
    assert _decision(_cont(rp, body)) == PENDING
    first, second = [o["delta_digest"] for o in _observed(rp, run)]
    assert first and second and first != second
    assert _observed(rp, run)[1]["items"][0]["requirement_after"] == "logs the flag twice"
    ledger = _ledger(rp, run)
    old = _confirm(rp, body, 1, first)
    assert old.returncode == 2, old.stdout + old.stderr
    assert _ledger(rp, run) == ledger
    new = _confirm(rp, body, 1, second)
    assert new.returncode == 0, new.stdout + new.stderr
    [confirmed] = [r["payload"] for r in sh.of_type(rp, run, "spec.delta_confirmed")]
    assert confirmed["delta_digest"] == second and confirmed["rev"] == 2
    assert _decision(_cont(rp, body)) != PENDING


def test_concurrent_spec_confirms_keep_the_first_and_refuse_the_second(af_bin: Path, tmp_path: Path):
    """원장 #210 — 유지(동시 전이는 낡은 tail에 커밋하지 않는다; midrun r1: 동시 `spec confirm`은 첫째 보존·둘째 거부) — 설계 §5 CAS·§6 recorder: 같은 delta의 confirm 8개가 동시에 돌면 `spec.delta_confirmed`는 정확히 1건(rev 2)이고 나머지는 rc 2, hash chain은 `replay`가 재현한다."""
    import subprocess

    import install_helpers as ih

    rp, body = _started(af_bin, tmp_path)
    run = body["run"]
    _artifact(body).write_text(SPEC + "- S3: logs the flag (verify: test test_log)\n", encoding="utf-8")
    assert _decision(_cont(rp, body)) == PENDING
    digest = _observed(rp, run)[0]["delta_digest"]
    argv = [str(rp.binary), "spec", "confirm", "--worktree", body["ws"]["name"], "--spec-rev", "1",
            "--delta", digest]
    procs = [subprocess.Popen(argv, cwd=sh.ws_of(body), env=ih.env(rp.home, HOST), stdout=subprocess.PIPE,
                              stderr=subprocess.PIPE, text=True) for _ in range(8)]
    codes = [p.wait(timeout=60) for p in procs]
    for p in procs:
        p.stdout.close()
        p.stderr.close()
    assert sorted(codes) == [0] + [2] * 7, codes
    [confirmed] = [r["payload"] for r in sh.of_type(rp, run, "spec.delta_confirmed")]
    assert confirmed["rev"] == 2 and confirmed["delta_digest"] == digest
    replay = sh.af(rp, "replay", "--run", run)
    assert json.loads(replay.stdout)["verdict"] == "reproduced", replay.stdout


def test_run_aborted_after_pending_delta_leaves_delta_unconfirmed(af_bin: Path, tmp_path: Path):
    """원장 #371 — 유지(abort는 그 run만 닫는다) — R11 §6.1: pending delta가 있는 run의 `abort`는 delta를 확정하지 않는다 — `spec.delta_confirmed` 0건, abort 뒤 confirm은 rc 2·기록 0이고 `status`는 그 run을 비활성으로 보인다."""
    rp, body = _started(af_bin, tmp_path)
    run = body["run"]
    _artifact(body).write_text(SPEC + "- S3: logs the flag (verify: test test_log)\n", encoding="utf-8")
    assert _decision(_cont(rp, body)) == PENDING
    digest = _observed(rp, run)[0]["delta_digest"]
    aborted = sh.af(rp, "abort", "--run", run)
    assert aborted.returncode == 0, aborted.stdout + aborted.stderr
    ledger = _ledger(rp, run)
    late = _confirm(rp, body, 1, digest)
    assert late.returncode == 2, late.stdout + late.stderr
    assert _ledger(rp, run) == ledger
    assert sh.of_type(rp, run, "spec.delta_confirmed") == []
    assert [r["type"] for r in sh.records(rp, run)][-1] == "run.aborted"
    rows = {r["run"]: r for r in sh.report(sh.af(rp, "status", "--run", run))["runs"]}
    assert rows[run]["active"] is False


@pytest.mark.parametrize("line", ["- S3: logs the flag (verify: none)\n", "- S3: logs the flag\n",
                                  "- S3: logs it (verify: test test_log)\n- S3: twice (verify: manual)\n"])
def test_delta_items_need_exactly_one_verifier_and_none_is_rejected(af_bin: Path, tmp_path: Path, line: str):
    """원장 #118·#134 — 유지(criterion마다 verifier 정확히 1개, `none`은 verifier가 아니다) — R11 §4.1(delta 항목도 baseline과 같은 문법): verifier 없는·`none`·중복 id 항목이 든 artifact는 원문 없는 pending 관측(`items: []`)으로 전진을 보류하고, `spec confirm`은 그 줄을 짚어 rc 2·기록 0이며, `status.detail`이 고칠 곳을 안내한다."""
    rp, body = _started(af_bin, tmp_path)
    run = body["run"]
    _artifact(body).write_text(SPEC + line, encoding="utf-8")
    assert _decision(_cont(rp, body)) == PENDING
    [obs] = _observed(rp, run)
    assert obs["items"] == [] and obs["delta_digest"]
    ledger = _ledger(rp, run)
    refused = _confirm(rp, body, 1, obs["delta_digest"])
    assert refused.returncode == 2, refused.stdout + refused.stderr
    assert "spec.md: line " in refused.stderr and "nothing was recorded" in refused.stderr, refused.stderr
    assert _ledger(rp, run) == ledger
    assert sh.of_type(rp, run, "spec.delta_confirmed") == []
    detail = sh.status_json(sh.af(rp, "status", "--run", run))["detail"]
    assert "does not parse as SPEC items" in detail, detail
