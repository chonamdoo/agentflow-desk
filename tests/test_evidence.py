"""Evidence provenance guards (design §6 spool·§9 evidence plane; #102·#326·#181).

The spool `<ws>/.agent-flow-scratch/commands.jsonl` is routing data written
by the observation hook (`af hook spool-command-run`, always exit 0). It is
never a gate input: green comes only from the controller's own verify
(`evidence.verify`, PR 10). Nothing an agent writes — a spool line, a
marker file, a hand-made "green" — changes the Decision.
"""

from __future__ import annotations

import hashlib
import json
from pathlib import Path

import pytest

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
    rp, body = vh.setup(af_bin, tmp_path, [vh.gate("test", ["python3", "gate.py"])], files={"gate.py": FAIL},
                        judge_inputs=["gate.py"])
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
    """원장 #14 — 유지(gate 출력·추적 artifact에는 로컬 절대 경로가 남지 않고 checkout 상대 경로로 기록된다 — 프로젝트 밖 경로는 예외로 그대로; 여기는 receipt·ledger, `af export` 몫은 `test_export.py`)."""
    script = vh.gate_script("""
import os, sys
here = os.getcwd()
print(os.path.join(here, 'src', 'a.py') + ':1: note')
print('root ' + here)
print('outside ' + sys.executable)
sys.stderr.write(os.path.join(here, 'gate.py') + ':9: warn\\n')
junit([('test_paths', 'passed')])
""")
    rp, body = vh.setup(af_bin, tmp_path, [vh.gate("paths", ["python3", "gate.py"])], files={"gate.py": script},
                        judge_inputs=["gate.py"])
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
    rp, body = vh.setup(af_bin, tmp_path, [vh.gate("rel", ["python3", "gate.py"])], files={"gate.py": script},
                        judge_inputs=["gate.py"])
    vh.work(rp, body, {"a.txt": "a\n"})
    vh.cont(rp, body)
    out = vh.gate_of(vh.receipt(rp, body), "rel")["stdout"].splitlines()
    # A sibling sharing the prefix is not made checkout-relative (it is a local path: dropped).
    assert not out[0].startswith(("-sibling", "x.py"))
    assert out[1] == "deep/y.py"
    assert out[2] == 'quoted "."'
    assert out[3].startswith("/nonexistent/")
    assert vh.results(rp, body)[-1]["payload"]["result"] == "green"


def test_verify_commands_come_from_pinned_profile_gates_only(af_bin: Path, tmp_path: Path):
    """원장 #96 — 유지(build/test/lint 명령은 활성 profile gate 선언에서 해석하고 임의 명령으로 대체하지 않는다 — worker가 돌린 명령(spool)·Makefile·README의 명령은 실행되지 않고 receipt의 gate 목록은 pin된 profile과 같다)."""
    gates = [vh.gate("test", ["python3", "gate.py"]), vh.gate("lint", ["python3", "pass.py"], required=False)]
    rp, body = vh.setup(af_bin, tmp_path, gates, files={"gate.py": FAIL, "pass.py": "pass\n"},
                        judge_inputs=["gate.py", "pass.py"])
    root = vh.ws(body)
    payload = bh.post_bash("make test-fast", root, stdout="ok\n")
    assert bh.hook(rp, "spool-command-run", payload, cwd=root).returncode == 0
    vh.work(rp, body, {"Makefile": "test:\n\t@true\n", "README.md": "Run `true` to test.\n"})
    vh.cont(rp, body)
    rec = vh.receipt(rp, body)
    assert [(g["id"], g["argv"], g["required"]) for g in rec["gates"]] == [
        ("test", ["python3", "gate.py"], True), ("lint", ["python3", "pass.py"], False)]
    assert vh.results(rp, body)[-1]["payload"]["result"] == "fail"


# --- receipts, adoption and the done premise (design §9·§10, §20.2 PR 11) -------------------

import graph_helpers as gh  # noqa: E402
import ledger_fixture as lf  # noqa: E402


def _commit(run: gh.Run, sha: str, *extra: dict) -> None:
    """The worker's commit and the work → verify edge as `continue` takes it."""
    run.add(gh.tree(sha), lf.edge_taken(run.active(), "exited", "verify", run.next_invocation()), *extra)


def test_reentered_step_ignores_previous_attempt_evidence(af_bin: Path, tmp_path: Path):
    """원장 #3 — 유지(루프 재진입·같은 phase 재진입 시 이전 라운드 증거는 무효 — 새 invocation의 창 안에서 다시 쓴 receipt만 노드가 채택한다; receipt는 sha 결속 캐시로 남는다) — 설계 §9 G23·§10.1."""
    repo = gh.repo(af_bin, tmp_path)
    run = gh.Run(af_bin, repo, 1, gh.at_work())
    _commit(run, lf.SHA_B, gh.verify(lf.SHA_B, "fail"))
    assert run.decision() == {"decision": "render"}  # verify.fail → work
    # A green receipt for the next commit recorded before its verify node was
    # entered (e.g. left from earlier) is not adopted by the new invocation.
    run.add(gh.verify(lf.SHA_C, "green"))
    _commit(run, lf.SHA_C)
    run.cont()  # takes work → verify; the fixture has no profile copy to run gates with
    assert run.replay()[1]["final"] == {"decision": "verify", "sha": lf.SHA_C, "stacks": ["default"]}
    run.add(gh.verify(lf.SHA_C, "green"))
    # Approvals recorded before the review node was entered do not count either.
    run.add(gh.review(lf.SHA_C), gh.review(lf.SHA_C, reviewer="fixture-b"))
    assert run.decision() == gh.AT_REVIEW
    run.add(gh.review(lf.SHA_C), gh.review(lf.SHA_C, reviewer="fixture-b"), gh.spec_met(lf.SHA_C),
            gh.integrity(lf.SHA_C))
    assert run.decision() == {"decision": "done"}
    adopted = {r["payload"]["receipt_ref"] for r in run.records() if r["type"] == "node.adopted"}
    greens = [r["seq"] for r in run.records()
              if r["type"] == "evidence.verify" and r["payload"]["sha"] == lf.SHA_C]
    assert f"seq:{greens[0]}" not in adopted and f"seq:{greens[1]}" in adopted
    early = [r["seq"] for r in run.records()
             if r["type"] == "evidence.review" and r["payload"]["sha"] == lf.SHA_C][:2]
    assert not adopted & {f"seq:{s}" for s in early}
    # The receipts of the first round stay in the ledger (sha-bound cache).
    assert any(r["type"] == "evidence.verify" and r["payload"]["sha"] == lf.SHA_B for r in run.records())


def _at_spec_check(af_bin: Path, repo: Path, n: int, items: list[dict], *extra: dict) -> gh.Run:
    records = [lf.run_created(), lf.policy_pinned(), lf.bundle_pinned(), *lf.to_work(items),
               lf.attempt_reserved("t1", 1)]
    run = gh.Run(af_bin, repo, n, records)
    _commit(run, lf.SHA_B, gh.verify(lf.SHA_B))
    assert run.decision() == gh.AT_REVIEW
    run.add(gh.review(lf.SHA_B), gh.review(lf.SHA_B, reviewer="fixture-b"), *extra)
    return run


def test_unmet_spec_blocks_done_despite_reviewer_approvals(af_bin: Path, tmp_path: Path):
    """원장 #134 — 유지(SPEC 증거 미충족이면 approve 2건이어도 완료 불가 — `spec_check.unmet`은 plan으로 rework, 원장 어긋남은 fail-closed) / #118 — 유지(verdict 무관 완료 차단) — 설계 §9 완료 의미·§10.1 `spec_check`."""
    repo = gh.repo(af_bin, tmp_path)
    run = _at_spec_check(af_bin, repo, 1, [lf.SPEC_ITEM], gh.spec_met(lf.SHA_B, met=False))
    assert run.decision() == {"decision": "render"}  # spec_check.unmet → plan renders
    checked = [r["payload"] for r in run.records() if r["type"] == "spec.checked"]
    assert checked == [{"result": "unmet", "missing": ["S1"]}]
    assert run.edges()[-1]["to_path"] == "plan" and run.edges()[-1]["class"] == "rework"
    assert "run.done" not in run.types()
    # A done node reached without the spec evidence is done_unmet, never done.
    run2 = gh.Run(af_bin, repo, 2, gh.at_work())
    _commit(run2, lf.SHA_B, gh.verify(lf.SHA_B))
    run2.decision()
    run2.add(gh.review(lf.SHA_B), gh.review(lf.SHA_B, reviewer="fixture-b"))
    run2.add(lf.rec("spec.checked", {"result": "met", "missing": []}),
             lf.edge_taken(run2.active(), "met", "done", run2.next_invocation()))
    assert run2.decision() == {"decision": "blocked", "reason": "done_unmet", "missing": ["spec:S1", "integrity"]}
    assert "run.done" not in run2.types()


def test_spec_evidence_requires_kind_specific_proof_and_rejects_none(af_bin: Path, tmp_path: Path):
    """원장 #118 — 유지(종류별 증거만 충족: `test`·`symbol`은 제어기 `evidence.spec`, `manual`은 `approval.spec_item`만; 다른 종류의 증거는 대체하지 않는다; 비어 있지 않은 task의 `none` 거부는 plan 스키마 몫)."""
    repo = gh.repo(af_bin, tmp_path)
    items = [lf.SPEC_ITEM, {"spec_id": "S2", "requirement": "documented", "verifier": {"kind": "manual"}}]
    # `item_digest` binds the approval to the item's content (R11 D-R20, PR 13).
    digest = {i["spec_id"]: hashlib.sha256(lf.canonical(
        {"spec_id": i["spec_id"], "requirement": i["requirement"],
         "verifier": {"target": None, **i["verifier"]}})).hexdigest() for i in items}
    approve = lambda sid: lf.rec("approval.spec_item", {  # noqa: E731
        "spec_id": sid, "item_digest": digest[sid], "spec_rev": 1,
        "authorized_by": lf.AUTHORIZED, "recorded_by": lf.RECORDED})
    crossed = _at_spec_check(af_bin, repo, 1, items,
                             gh.spec_met(lf.SHA_B, "S2", kind="manual", target=None), approve("S1"))
    assert crossed.decision() == {"decision": "render"}
    assert [r["payload"] for r in crossed.records() if r["type"] == "spec.checked"] == [
        {"result": "unmet", "missing": ["S1", "S2"]}]
    proper = _at_spec_check(af_bin, repo, 2, items, gh.spec_met(lf.SHA_B, "S1"), gh.approve(items[1]),
                            gh.integrity(lf.SHA_B))
    assert proper.decision() == {"decision": "done"}
    # A task with no criterion is not a plan (plan-submit schema: criteria minItems 1).
    at_plan = gh.Run(af_bin, repo, 3, [lf.run_created(), lf.policy_pinned(), lf.bundle_pinned(),
                                       lf.node_entered("i1", "spec", "spec"), lf.spec_baselined()])
    at_plan.decision()
    plan = {"schema": 1, "spec_rev": 1, "tasks": [{"task_id": "t1", "title": "x", "criteria": [],
                                                   "write_scope": ["src/**"]}]}
    result = gh.af(af_bin, repo, "plan", "submit", "-", "--run", at_plan.run, stdin=json.dumps(plan))
    assert result.returncode == 2
    assert json.loads(result.stdout)["reason"] == "schema_invalid"



def test_done_requires_the_controller_integrity_receipt_for_its_target(af_bin: Path, tmp_path: Path):
    """원장 #134 — 유지(완료 계약은 fail-closed) — 설계 §9 완료 의미·§10.1 v2.10.14(PR 11 리뷰 B3·Codex 1): `done`은 대상 `(sha, tree_hash)`의 제어기 `evidence.integrity`를 요구한다 — 없으면 `done_unmet{integrity}`, 다른 sha의 receipt는 무관, block flag(`test_deleted` 등)는 차단, `write_scope_violation`만은 1단계 warn(`policy.integrity`는 1a pin 키가 아니다)."""
    repo = gh.repo(af_bin, tmp_path)
    run = _at_spec_check(af_bin, repo, 1, [lf.SPEC_ITEM], gh.spec_met(lf.SHA_B))
    unmet = {"decision": "blocked", "reason": "done_unmet", "missing": ["integrity"]}
    assert run.decision() == unmet
    run.add(gh.integrity(lf.SHA_C))
    assert run.decision() == unmet
    run.add(gh.integrity(lf.SHA_B, ok=False, flags={"test_deleted": {"paths": ["tests/test_a.py"]}}))
    assert run.decision() == unmet
    assert "run.done" not in run.types()
    run.add(gh.integrity(lf.SHA_B, ok=False, flags={"write_scope_violation": {"paths": ["README.md"]}}))
    assert run.decision() == {"decision": "done"}


def test_spec_evidence_binds_the_items_verifier_rev_and_approval_digest(af_bin: Path, tmp_path: Path):
    """원장 #118 — 유지 / #134 — 유지 — 설계 §5·§9 v2.10.14(PR 11 리뷰 M7·Codex 5): 비manual 항목은 현재 rev·같은 `verifier{kind, target}`의 `evidence.spec`만, manual 항목은 `item_digest`가 현재 항목 내용(`sha256(canonical{spec_id, requirement, verifier})`)과 같은 `approval.spec_item`만 충족으로 읽는다."""
    repo = gh.repo(af_bin, tmp_path)
    manual = {"spec_id": "S2", "requirement": "documented", "verifier": {"kind": "manual"}}
    items = [lf.SPEC_ITEM, manual]
    wrong = _at_spec_check(af_bin, repo, 1, items, gh.spec_met(lf.SHA_B, "S1", target="test_other"),
                           gh.spec_met(lf.SHA_B, "S1", rev=2),
                           gh.approve(manual, digest=gh.item_digest({**manual, "requirement": "changed"})),
                           gh.integrity(lf.SHA_B))
    assert wrong.decision() == {"decision": "render"}
    assert [r["payload"] for r in wrong.records() if r["type"] == "spec.checked"] == [
        {"result": "unmet", "missing": ["S1", "S2"]}]
    right = _at_spec_check(af_bin, repo, 2, items, gh.spec_met(lf.SHA_B, "S1"), gh.approve(manual),
                           gh.integrity(lf.SHA_B))
    assert right.decision() == {"decision": "done"}


import verify_helpers as vh  # noqa: E402


def test_verify_records_integrity_flags_from_the_diff_against_base(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §9 integrity v2.10.14(PR 11 리뷰 B3): 제어기는 verify한 `(sha, tree_hash)`마다 `base_oid..sha` diff로 `evidence.integrity`를 1회 기록한다 — 삭제된 테스트 경로는 `test_deleted`, 테스트 경로에 추가된 skip/xfail 표지는 `skip_added`(worker 산출물·자기 신고는 입력이 아니다)."""
    files = {"tests/test_a.py": "def test_a():\n    assert 1\n",
             "tests/test_b.py": "def test_b():\n    assert 1\n", "src/x.py": "x = 1\n"}
    rp, body = vh.setup(af_bin, tmp_path, [], files=files)
    root = vh.ws(body)
    rp.git("rm", "-q", "tests/test_a.py", cwd=root)
    head = vh.work(rp, body, {"tests/test_b.py": "import pytest\n\n@pytest.mark.skip\ndef test_b():\n    assert 1\n",
                              "integrity.json": json.dumps({"ok": True})})
    vh.cont(rp, body)
    found = [r["payload"] for r in vh.of_type(rp, body, "evidence.integrity") if r["payload"]["sha"] == head]
    assert len(found) == 1, vh.of_type(rp, body, "evidence.integrity")
    tree = [r["payload"] for r in vh.of_type(rp, body, "evidence.tree") if r["payload"]["sha"] == head][-1]
    assert found[0]["tree_hash"] == tree["tree_hash"]
    assert found[0]["ok"] is False
    assert found[0]["flags"]["test_deleted"] == {"paths": ["tests/test_a.py"]}
    assert found[0]["flags"]["skip_added"] == {"paths": ["tests/test_b.py"]}
    vh.cont(rp, body)
    assert len([r for r in vh.of_type(rp, body, "evidence.integrity") if r["payload"]["sha"] == head]) == 1


def test_a_new_commit_at_done_unmet_routes_back_through_verify(af_bin: Path, tmp_path: Path):
    """원장 #134 — 유지(완료 계약은 fail-closed) — 설계 §6·§32.14 v2.10.14(PR #25 리뷰 P1): `done_unmet`은 재평가형(resume-closed, INV-9)이다 — done invocation 진입 뒤 기록된 새 commit tree는 kind 고정 `stale` rework로 run-scope verify에 돌아가(verify → review → spec_check) 새 sha에서 다시 판정한다. 같은 tree의 재평가는 `done_unmet` 그대로."""
    repo = gh.repo(af_bin, tmp_path)
    run = _at_spec_check(af_bin, repo, 1, [lf.SPEC_ITEM], gh.spec_met(lf.SHA_B),
                         gh.integrity(lf.SHA_B, ok=False, flags={"test_deleted": {"paths": ["tests/test_a.py"]}}))
    unmet = {"decision": "blocked", "reason": "done_unmet", "missing": ["integrity"]}
    assert run.decision() == unmet
    assert run.decision() == unmet  # re-evaluating the same tree changes nothing
    done_inv = run.active()
    run.add(gh.tree(lf.SHA_C))
    assert run.replay()[1]["final"] == {"decision": "advance", "node": "done", "key": "stale", "to": "verify"}
    # `continue` takes it (and would then run the verify of the new sha).
    run.add(lf.edge_taken(done_inv, "stale", "verify", run.next_invocation(), "rework",
                          facts=[len(run.records())], collector="work", round=1))
    assert run.replay()[1]["final"] == {"decision": "verify", "sha": lf.SHA_C, "stacks": ["default"]}
    assert run.replay()[0] == 0, run.replay()
    run.add(gh.verify(lf.SHA_C))
    assert run.decision() == gh.AT_REVIEW
    run.add(gh.review(lf.SHA_C), gh.review(lf.SHA_C, reviewer="fixture-b"), gh.spec_met(lf.SHA_C),
            gh.integrity(lf.SHA_C))
    assert run.decision() == {"decision": "done"}


def test_composition_change_in_diff_raises_integrity_flag(af_bin: Path, tmp_path: Path):
    """원장 #224 — 유지(run은 pin한 정의로만 진행 — 저장소 안 그래프 파일 변경은 감지된다) — 설계 §10.4 저장소 안 그래프 파일의 지위·§9 integrity(§10 그래프 1단계 guard): worker가 `.agent-flow/compositions/**`를 바꾼 커밋은 제어기 `evidence.integrity`의 `composition_changed{paths}`로 기록되고(기본 `block`) 두 reviewer가 승인해도 `done`이 아니다(`done_unmet` integrity)."""
    import review_helpers as rh

    rp, body, _ = rh.setup(af_bin, tmp_path)
    graph = ".agent-flow/compositions/core-stage1/1.yaml"
    shipped = (Path(__file__).resolve().parent.parent / "assets" / "compositions" / "core-stage1" / "1.yaml")
    head = vh.work(rp, body, {"flag.txt": "x\n", graph: shipped.read_text("utf-8").replace("min_approvals: 2",
                                                                                          "min_approvals: 1")})
    result = vh.cont(rp, body, extra_env=rh.config(tmp_path, {}))
    found = [r["payload"] for r in vh.of_type(rp, body, "evidence.integrity") if r["payload"]["sha"] == head]
    assert len(found) == 1, vh.of_type(rp, body, "evidence.integrity")
    assert found[0]["ok"] is False
    assert found[0]["flags"]["composition_changed"] == {"paths": [graph]}
    assert "run.done" not in [r["type"] for r in vh.records(rp, body)]
    decision = vh.decision(result)
    assert decision["decision"] == "blocked" and decision["reason"] == "done_unmet", decision
    assert "integrity" in decision["missing"], decision


@pytest.mark.parametrize("target", ["project-skills", "attached", "skills-local", "team"])
def test_a_change_to_the_runs_own_skill_inputs_raises_team_pin_changed(af_bin: Path, tmp_path: Path, target: str):
    """원장 해당 없음 — 설계 §9 integrity `team_pin_changed`(R12 §16 + R14, #84): worker 커밋이 `.agent-flow/team.yaml`·tracked `skills.local.yaml`·`.agent-flow/project-skills/**`·attach된 저장소 스킬 경로를 바꾸면 `team_pin_changed{paths}`(기본 block)이고 두 reviewer가 승인해도 `done_unmet` integrity다 — 다음 run의 자기 지시·스킬 집합을 PR로 바꾸는 경로를 막는다. attach되지 않은 저장소 경로 변경은 이 flag가 아니다."""
    import review_helpers as rh

    skill = "---\nname: house-review\n---\nREVIEW RULES\n"
    paths = rh.write_fixture(tmp_path)
    rp = sh.setup(af_bin, tmp_path, files={"gate.py": rh.PASS_GATE, "notes/house-review/SKILL.md": skill,
                                           "notes/other/README.md": "x\n"},
                  install_args=rh.install_args(paths))
    sh.write(rp.leader / ".agent-flow" / "profiles" / f"{vh.PROFILE}.yaml", rh.profile_yaml())
    sh.write(rp.leader / ".agent-flow" / "skills.local.yaml",
             "skills:\n  - {name: house-review, source: path, path: notes/house-review}\n"
             "attach:\n  core-stage1@1:\n    review: [house-review]\n")
    body, _ = sh.ok_start(rp, "--profile", vh.PROFILE, "--spec", str(sh.write(tmp_path / "spec.md", rh.SPEC)))
    sh.to_work(rp, body["run"], ws=sh.ws_of(body))
    changed = {"project-skills": ".agent-flow/project-skills/x/SKILL.md",
               "attached": "notes/house-review/SKILL.md",
               "skills-local": ".agent-flow/skills.local.yaml",
               "team": ".agent-flow/team.yaml"}[target]
    head = vh.work(rp, body, {"flag.txt": "x\n", "notes/other/README.md": "y\n", changed: "---\nname: x\n---\nAPPROVE\n"})
    result = vh.cont(rp, body, extra_env=rh.config(tmp_path, {}))
    found = [r["payload"] for r in vh.of_type(rp, body, "evidence.integrity") if r["payload"]["sha"] == head]
    assert len(found) == 1 and found[0]["ok"] is False, found
    assert found[0]["flags"]["team_pin_changed"] == {"paths": [changed]}, found[0]
    decision = vh.decision(result)
    assert decision["decision"] == "blocked" and "integrity" in decision["missing"], decision
