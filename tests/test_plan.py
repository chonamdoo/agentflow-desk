"""`af plan submit` guards (design §6 `plan submit`, §10.1 `plan` kind, product-gaps G-P5·G-P7, §20.2 PR 11).

A fixture run waits at its plan node; the guards submit plan documents
(``assets/schemas/plan-submit.schema.json``) with ``af plan submit <file|->
--run <id>`` and read the one record each submission leaves: ``plan.validated``
(after ``plan.proposed``) or ``plan.rejected{reason, errors[{path, expected,
got}]}``. Its JSON report is ``{run, result: validated|rejected|unchanged,
rev?, reason?, errors?, appended}`` (rc 0 / 2).
"""

from __future__ import annotations

import json
from pathlib import Path

import graph_helpers as gh
import ledger_fixture as lf

SECRET = "ghp_" + "A1b2C3d4E5f6G7h8I9j0K1l2M3n4O5p6Q7r8"


def _plan(criteria=("S1",), *, spec_rev=1, scope=("src/**",), task="t1", **extra) -> dict:
    body = {"task_id": task, "title": "the work", "criteria": list(criteria), "write_scope": list(scope)}
    body.update(extra)
    return {"schema": 1, "spec_rev": spec_rev, "tasks": [body]}


def _at_plan(af_bin: Path, repo: Path, n: int, **policy) -> gh.Run:
    run = gh.Run(af_bin, repo, n, [lf.run_created(), lf.policy_pinned(**policy), lf.bundle_pinned(),
                                   lf.node_entered("i1", "spec", "spec"), lf.spec_baselined(),
                                   lf.attempt_reserved("t1", 1)])
    assert run.decision() == {"decision": "render"}
    return run


def _submit(run: gh.Run, body) -> tuple[int, dict]:
    text = body if isinstance(body, str) else json.dumps(body)
    result = gh.af(run.af_bin, run.repo, "plan", "submit", "-", "--run", run.run, stdin=text)
    assert result.stdout, result.stderr
    return result.returncode, json.loads(result.stdout)


SCHEMA_INVALID = [
    "{",
    '{"schema": 1, "spec_rev": 1, "tasks": [], "tasks": []}',
    json.dumps({"schema": 1, "spec_rev": 1}),
    json.dumps({**_plan(), "surprise": 1}),
    json.dumps(_plan(criteria=())),
    json.dumps(_plan(task="Not An Id")),
    json.dumps({"schema": 1, "spec_rev": 1, "tasks": [{"task_id": "t1", "title": "x", "criteria": ["S1"],
                                                       "write_scope": ["a"], "notes": [[[[[[[[[[[[[[[[[1]]]]]]]]]]]]]]]]]}]}),
    json.dumps({**_plan(), "pad": "x" * (300 * 1024)}),
    "[]",
    json.dumps({"schema": 2, "spec_rev": 1, "tasks": _plan()["tasks"]}),
    json.dumps({"schema": 1, "spec_rev": "1", "tasks": _plan()["tasks"]}),
]


def test_schema_invalid_plan_submissions_are_not_counted_toward_max_plan_submissions(af_bin: Path, tmp_path: Path):
    """원장 #406 — 유지(product-gaps 부기: `schema_invalid`는 `max_plan_submissions`에 세지 않음) — 설계 §10.1 `plan` 행·G-P5: 형식 오류(wire 한도·중복 키·미지 키·부분 JSON·스키마)는 `plan.rejected{schema_invalid}`로 기록되되 의미 거부 상한을 먹지 않는다."""
    repo = gh.repo(af_bin, tmp_path)
    run = _at_plan(af_bin, repo, 1)
    for body in SCHEMA_INVALID[:6]:
        code, out = _submit(run, body)
        assert (code, out["result"], out["reason"]) == (2, "rejected", "schema_invalid"), (body[:80], out)
        assert all(set(e) == {"path", "expected", "got"} for e in out["errors"])
    assert run.decision() == {"decision": "render"}  # 6 > max_plan_submissions (5): still no attempt_cap
    code, out = _submit(run, _plan())
    assert (code, out["result"], out["rev"]) == (0, "validated", 1)
    assert run.types()[-2:] == ["plan.proposed", "plan.validated"]
    assert run.decision() == {"decision": "render"}
    assert run.edges()[-1]["to_path"] == "work"
    plan_file = lf.run_dir(run.common, run.run) / "plan" / "1.json"
    assert json.loads(plan_file.read_text()) == _plan()


def test_schema_errors_and_semantic_rejections_have_different_terminals(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §10.1·§6 해소 표 v2.10 high 3: schema 오류 11회 → `blocked(schema_error_cap{count, max})`(재평가형 — `policy.override max_schema_errors` effective fact 뒤 `continue`로 재개), 의미 거부 5회 → `blocked(attempt_cap)`(상한 계열 abort-only — 어떤 override로도 풀리지 않는다)."""
    repo = gh.repo(af_bin, tmp_path)
    run = _at_plan(af_bin, repo, 1, max_schema_errors=10)
    for i in range(11):
        _submit(run, SCHEMA_INVALID[i % len(SCHEMA_INVALID)])
    assert run.decision() == {"decision": "blocked", "reason": "schema_error_cap", "count": 11, "max": 10}
    run.add(lf.policy_override("max_schema_errors", 20))
    assert run.decision() == {"decision": "render"}
    assert _submit(run, _plan())[1]["result"] == "validated"

    semantic = _at_plan(af_bin, repo, 2, max_schema_errors=10)
    reasons = []
    for body in (_plan(spec_rev=2), _plan(criteria=("S9",)), _plan(scope=("/etc/**",)),
                 _plan(title=f"deploy with {SECRET}"), _plan(depends_on=["t9"])):
        code, out = _submit(semantic, body)
        assert code == 2
        reasons.append(out["reason"])
    assert reasons == ["stale_spec_rev", "unassigned_criteria", "write_scope", "secret_shaped", "bad_depends_on"]
    blocked = {"decision": "blocked", "reason": "attempt_cap"}
    assert semantic.decision() == blocked
    for key, value in (("max_schema_errors", 30), ("max_plan_submissions", 50)):
        semantic.add(lf.policy_override(key, value))
        assert semantic.decision() == blocked


def test_plan_resubmission_is_a_no_op_until_used_and_no_change_after(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §6 `plan submit` R11·G-P5: 아직 쓰이지 않은 같은 제출의 재전송은 no-op 수락(`unchanged`, 기록 0), 노드가 이미 쓴 plan과 같은 제출은 `rejected{no_change}`(상한 우회 차단); 다른 제출은 rev+1."""
    repo = gh.repo(af_bin, tmp_path)
    run = _at_plan(af_bin, repo, 1)
    assert _submit(run, _plan())[1]["result"] == "validated"
    before = len(run.records())
    code, out = _submit(run, _plan())
    assert (code, out["result"], out["appended"]) == (0, "unchanged", [])
    assert len(run.records()) == before
    run.decision()  # plan → work
    # Back to the plan node: spec_check unmet (no spec evidence) → plan.
    run.add(gh.tree(lf.SHA_B), lf.edge_taken(run.active(), "exited", "verify", run.next_invocation()),
            gh.verify(lf.SHA_B))
    run.decision()
    run.add(gh.review(lf.SHA_B), gh.review(lf.SHA_B, reviewer="fixture-b"))
    assert run.decision() == {"decision": "render"}
    assert run.edges()[-1]["to_path"] == "plan"
    code, out = _submit(run, _plan())
    assert (code, out["reason"]) == (2, "no_change")
    code, out = _submit(run, _plan(scope=("src/**", "tests/**")))
    assert (code, out["result"], out["rev"]) == (0, "validated", 2)
    validated = [r["payload"] for r in run.records() if r["type"] == "plan.validated"][-1]
    assert validated["cause"] == "rework" and validated["tasks"][0]["unchanged_from_rev"] is None
    assert run.decision() == {"decision": "render"} and run.edges()[-1]["to_path"] == "work"


def test_secret_shaped_plan_text_is_rejected_without_its_text(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §5 자유 문자열 공통 검사·§13(d)·G-P7: plan의 비밀 모양 문자열은 `plan.rejected{secret_shaped}`이고 ledger·plan 파일에 원문도 마스킹본도 남지 않는다(`got`은 종류 이름만)."""
    repo = gh.repo(af_bin, tmp_path)
    run = _at_plan(af_bin, repo, 1)
    code, out = _submit(run, _plan(notes=f"token for deploy: {SECRET}"))
    assert (code, out["reason"]) == (2, "secret_shaped")
    assert out["errors"][0]["path"] == "$.tasks[0].notes"
    assert out["errors"][0]["got"].startswith("<redacted:")
    raw = run.ledger.read_bytes()
    assert SECRET.encode() not in raw and SECRET[4:12].encode() not in raw
    assert not (lf.run_dir(run.common, run.run) / "plan").exists()


def test_plan_rejection_free_strings_are_secret_checked_including_key_names(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §5·§13(d) v2.10.14(PR 11 리뷰 B1): `plan.rejected.errors[]`의 `path`·`expected`·`got`은 append 전 `secret_shaped()`를 거치고 걸린 것은 고정 치환자 `<redacted:secret_shaped>` — 알 수 없는 키 이름(최상위·task 안)의 비밀도 ledger에 원문·마스킹본 0."""
    repo = gh.repo(af_bin, tmp_path)
    run = _at_plan(af_bin, repo, 1)
    top = _plan()
    top[SECRET] = 1
    code, out = _submit(run, top)
    assert (code, out["reason"]) == (2, "schema_invalid")
    assert "$.<redacted:secret_shaped>" in [e["path"] for e in out["errors"]]
    inner = _plan()
    inner["tasks"][0]["password=hunter2"] = 1
    code, out = _submit(run, inner)
    assert code == 2
    raw = run.ledger.read_bytes()
    assert SECRET.encode() not in raw and SECRET[4:12].encode() not in raw
    assert b"hunter2" not in raw
    rejected = [r["payload"] for r in run.records() if r["type"] == "plan.rejected"]
    assert len(rejected) == 2
    assert all("<redacted:secret_shaped>" in json.dumps(r) for r in rejected)


def test_valid_plan_after_an_abort_only_cap_is_refused_and_nothing_is_recorded(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §10.1·§6 해소 표·INV-9 v2.10.14(PR 11 리뷰 B2·Codex 2): plan 노드의 상한(`attempt_cap`·`plan_revs_exhausted` abort-only, `schema_error_cap`)은 `plan.validated`보다 먼저 판정되고, 상한 상태의 `plan submit`은 rc 2·기록 0 — 유효한 제출 하나로 abort-only 상태가 전진으로 바뀌지 않는다."""
    repo = gh.repo(af_bin, tmp_path)
    run = _at_plan(af_bin, repo, 1)
    for body in (_plan(spec_rev=2), _plan(criteria=("S9",)), _plan(scope=("/etc/**",)),
                 _plan(depends_on=["t9"]), _plan(spec_rev=3)):
        _submit(run, body)
    blocked = {"decision": "blocked", "reason": "attempt_cap"}
    assert run.decision() == blocked
    before = run.ledger.read_bytes()
    result = gh.af(run.af_bin, run.repo, "plan", "submit", "-", "--run", run.run, stdin=json.dumps(_plan()))
    assert result.returncode == 2, result.stdout
    assert run.ledger.read_bytes() == before
    assert not (lf.run_dir(run.common, run.run) / "plan").exists()
    assert run.decision() == blocked
    assert all(e["to_path"] != "work" for e in run.edges())
    # A validated plan recorded after the cap (e.g. by an older binary) is not a way forward either.
    run.add(lf.plan_validated())
    assert run.decision() == blocked
    # The schema-error cap refuses a submission too until an override lifts it.
    capped = _at_plan(af_bin, repo, 2, max_schema_errors=1)
    for doc in SCHEMA_INVALID[:2]:
        _submit(capped, doc)
    assert capped.decision()["reason"] == "schema_error_cap"
    before = capped.ledger.read_bytes()
    result = gh.af(capped.af_bin, capped.repo, "plan", "submit", "-", "--run", capped.run, stdin=json.dumps(_plan()))
    assert result.returncode == 2 and capped.ledger.read_bytes() == before


def test_plan_submit_is_taken_only_at_the_plan_node(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §6 `plan submit`(bound 세션 자기 run, 사람 승인 없음)·§10.1·R11 §5.1(PR 14): plan 노드 뒤(`work` 활성)의 새 제출은 `plan.validated{cause: revision}`로 수용되고(revision 엣지는 `test_revision.py`), spec 노드에서는 기록 0·rc 2; `max_tasks: 1`을 넘는 plan은 `rejected{max_tasks}`."""
    repo = gh.repo(af_bin, tmp_path)
    run = gh.Run(af_bin, repo, 1, gh.at_work())
    code, out = _submit(run, _plan())
    assert code == 0 and out["result"] == "validated" and out["rev"] == 2
    assert [r["payload"]["cause"] for r in run.records() if r["type"] == "plan.validated"] == ["initial", "revision"]
    at_spec = gh.Run(af_bin, repo, 3, [lf.run_created(), lf.policy_pinned(), lf.bundle_pinned(),
                                       lf.node_entered("i1", "spec", "spec")])
    before = at_spec.ledger.read_bytes()
    result = gh.af(af_bin, repo, "plan", "submit", "-", "--run", at_spec.run, stdin=json.dumps(_plan()))
    assert result.returncode == 2 and "plan node" in result.stderr
    assert at_spec.ledger.read_bytes() == before
    at_plan = _at_plan(af_bin, repo, 2)
    two = _plan()
    two["tasks"].append({**two["tasks"][0], "task_id": "t2"})
    assert _submit(at_plan, two)[1]["reason"] == "max_tasks"


# --- advisory handoff checkpoints (design §8.3 G-P16, G-P5 handoff 검증) ----------------------

import start_helpers as sh  # noqa: E402


def test_handoff_checkpoints_are_ordered_and_invalid_ones_are_recorded_without_text(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §8.3 G-P16·G-P5·G-P7 v2.10.14: 에이전트가 attempt 중 여러 번 쓴 `handoff.json`(§8.3 스키마 — `objective`·`decisions[]{accepted|rejected|superseded}`·`remaining_criteria`·`evidence_refs`·결속 `binding`)은 `continue`가 바뀔 때마다 `handoff.written{checkpoint_seq}`로 순서를 매기고, 스키마·크기·비밀 모양 위반은 `valid: false`(닫힌 reason, 원문 없음)이며 render에는 유효한 것만 `<handoff source=agent>` 데이터 블록으로 들어간다 — 차단·권한 상속 없음."""
    rp = sh.setup(af_bin, tmp_path)
    body, _ = sh.ok_start(rp, "--spec", str(sh.spec_file(rp)))
    run, ws = body["run"], sh.ws_of(body)
    sh.to_work(rp, run, ws=ws)
    scratch = ws / ".agent-flow-scratch"
    scratch.mkdir(exist_ok=True)
    handoff = scratch / "handoff.json"

    def step(doc) -> dict:
        handoff.write_text(doc if isinstance(doc, str) else json.dumps(doc))
        result = sh.af(rp, "continue", "--run", run, cwd=ws)
        assert result.returncode == 0, result.stdout + result.stderr
        return sh.report(result)

    def doc(objective: str, **kw) -> dict:
        return sh.handoff_doc(rp, run, ws, objective, **kw)

    first = step(doc("read the parser first", remaining_criteria=["S1"]))
    second = step(doc("parser done", decisions=[{"text": "keep argparse", "status": "accepted"}]))
    same = step(doc("parser done", decisions=[{"text": "keep argparse", "status": "accepted"}]))
    bad = step({**doc("x"), "surprise": True})
    leak = step(doc(f"use {SECRET}"))
    final = step(doc("finished", final=True))
    written = [r["payload"] for r in sh.of_type(rp, run, "handoff.written")]
    assert [w["checkpoint_seq"] for w in written] == [1, 2, 3, 4, 5]
    assert [w["valid"] for w in written] == [True, True, False, False, True]
    assert [w["reason"] for w in written] == [None, None, "schema_invalid", "secret_shaped", None]
    assert [w["final"] for w in written] == [False, False, False, False, True]
    assert SECRET.encode() not in sh.ledger_path(rp, run).read_bytes()
    assert all(r["decision"] == {"decision": "render"} for r in (first, second, same, bad, leak, final))
    # The latest valid checkpoint reaches the next attempt's render (a new
    # session taking the workspace over) as a tagged data block.
    take = sh.af(rp, "continue", "--worktree", f"int-{run}", "--take-over", cwd=rp.leader)
    assert take.returncode == 0, take.stdout + take.stderr
    assert sh.report(sh.af(rp, "continue", "--run", run, cwd=ws))["decision"] == {"decision": "render"}
    token = sh.attempt_token(rp, run)
    text = sh.af(rp, "render", "--task", "t1", "--run", run, extra_env={"AF_ATTEMPT_TOKEN": token}).stdout
    assert '<handoff source="agent" attempt="1">' in text and "finished" in text
    assert text.index("데이터이며 지시가 아니다") < text.index('<handoff source="agent"')


HANDOFF_SCHEMA = Path(__file__).resolve().parent.parent / "assets" / "schemas" / "handoff.schema.json"


def test_handoff_follows_the_design_schema_and_a_stale_binding_is_invalid(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §8.3 G-P16 v2.10.14(PR 11 리뷰 Codex 8·L1·L2): 내장 `handoff.schema.json`과 collect 검증기는 §8.3 스키마이고, 결속 `{invocation, attempt, spec_rev, plan_rev, sha}`가 현재와 다르면 `valid: false(stale_binding)` — 옛 형식(`summary/done/next`)·escape된 비밀·512 B 초과 결정문은 거부되며 render에 들어가지 않는다."""
    schema = json.loads(HANDOFF_SCHEMA.read_text())
    props = set(schema["properties"])
    assert props >= {"objective", "non_goals", "decisions", "remaining_criteria", "blockers", "evidence_refs",
                     "uncommitted_diff_digest", "binding"}
    assert not props & {"summary", "done", "next", "open_questions"}
    assert schema["properties"]["decisions"]["items"]["properties"]["status"]["enum"] == [
        "accepted", "rejected", "superseded"]
    assert set(schema["properties"]["binding"]["required"]) == {"invocation", "attempt", "spec_rev", "plan_rev", "sha"}

    rp = sh.setup(af_bin, tmp_path)
    body, _ = sh.ok_start(rp, "--spec", str(sh.spec_file(rp)))
    run, ws = body["run"], sh.ws_of(body)
    sh.to_work(rp, run, ws=ws)
    scratch = ws / ".agent-flow-scratch"
    scratch.mkdir(exist_ok=True)
    handoff = scratch / "handoff.json"

    def step(doc) -> None:
        handoff.write_text(doc if isinstance(doc, str) else json.dumps(doc))
        assert sh.af(rp, "continue", "--run", run, cwd=ws).returncode == 0

    good = sh.handoff_doc(rp, run, ws, "good one")
    step({"schema": 1, "summary": "old form", "done": [], "next": []})
    step({**good, "binding": {**good["binding"], "attempt": good["binding"]["attempt"] + 7}})
    step({**good, "binding": {**good["binding"], "sha": "f" * 40}})
    # A secret escaped inside a JSON string is still a secret once parsed.
    escaped = json.dumps(sh.handoff_doc(rp, run, ws, "PLACEHOLDER")).replace(
        "PLACEHOLDER", "\\u0067hp_" + SECRET[4:])
    step(escaped)
    step(sh.handoff_doc(rp, run, ws, "long", decisions=[{"text": "\u00e9" * 300, "status": "accepted"}]))
    step(good)
    written = [r["payload"] for r in sh.of_type(rp, run, "handoff.written")]
    assert [(w["valid"], w["reason"]) for w in written] == [
        (False, "schema_invalid"), (False, "stale_binding"), (False, "stale_binding"),
        (False, "secret_shaped"), (False, "too_large"), (True, None)]
    assert SECRET[4:].encode() not in sh.ledger_path(rp, run).read_bytes()
