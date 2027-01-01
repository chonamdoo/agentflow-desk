"""#300 — the strict YAML loader shared by every declaration file (design §7.1·§10.4, G-P15)."""

from __future__ import annotations

import json
from pathlib import Path

import pytest

import decl_helpers as dh
import install_helpers as ih

KEY_RULE = "YAML mapping keys must be strings; merges are unsupported"

# (file body, line, message) — the #300 fixture set: duplicate keys at the top
# and nested, merge, non-string keys (int, null, bool, complex), anchors and
# aliases, tags, several documents.
FIXTURES = {
    "duplicate-top": ("id: probe\ngates: []\nid: probe\n", 3, "duplicate key 'id' (first at line 1)"),
    "duplicate-nested": (
        "id: probe\npr:\n  merge_strategy: squash\n  merge_strategy: merge\n", 4,
        "duplicate key 'merge_strategy' (first at line 3)",
    ),
    "merge": ("id: probe\npr:\n  <<: {merge_strategy: squash}\n", 3, KEY_RULE),
    "int-key": ("id: probe\n1: x\n", 2, KEY_RULE),
    "null-key": ("id: probe\n~: x\n", 2, KEY_RULE),
    "bool-key": ("id: probe\ntrue: x\n", 2, KEY_RULE),
    "complex-key": ("id: probe\n? [a, b]\n: x\n", 2, KEY_RULE),
    "anchor": ("id: probe\nbranching: &b\n  base: main\npr: *b\n", 2, "anchors and aliases are unsupported"),
    "tag": ("id: !!str probe\n", 1, "tags are unsupported"),
    "documents": ("id: probe\n---\nid: other\n", 2, "multiple YAML documents are unsupported"),
    "nul": ("id: probe\n\x00\nid: dup\n", 2, "character U+0000 is not YAML c-printable"),
    "bell": ("id: probe\ngates: []\nx: a\x07b\n", 3, "character U+0007 is not YAML c-printable"),
    "del": ("id: probe\nx: a\x7fb\n", 2, "character U+007F is not YAML c-printable"),
    "noncharacter": ("id: probe\nx: a\uffffb\n", 2, "character U+FFFF is not YAML c-printable"),
    "inner-bom": ("id: probe\n\ufeffgates: []\n", 2, "character U+FEFF is not YAML c-printable"),
}

YAML_KINDS = {
    "profile": "probe.yaml",
    "profile-local": "probe.local.yaml",
    "team": "team.yaml",
    "skills-local": "skills.local.yaml",
    "stacks-local": "stacks.local.yaml",
    "yaml": "any.yaml",
}


@pytest.mark.parametrize("kind", sorted(YAML_KINDS))
@pytest.mark.parametrize("fixture", sorted(FIXTURES))
def test_yaml_with_duplicate_or_merge_keys_is_rejected_with_location(af_bin, tmp_path: Path, kind, fixture):
    """원장 #300 — 유지(중복 키·비문자열 키·merge는 파일·줄·키를 담은 오류로 중단; G-P15로 모든 선언 파일에 같은 원문 로더).

    Anchors, aliases, tags and multi-document streams are refused by the same
    loader: each hides which value applies outside the line a person reads.
    """
    body, line, message = FIXTURES[fixture]
    path = dh.write(tmp_path / YAML_KINDS[kind], body)
    assert dh.refused(dh.check(af_bin, kind, path)) == f"{path}:{line}: {message}"


def test_duplicate_key_in_a_json_declaration_names_file_line_and_key(af_bin, tmp_path: Path):
    """원장 #300 — 유지(staging JSON도 같은 규칙: 뒤엣것이 이기지 않는다; R14 V28·R15 V29)."""
    path = dh.write(tmp_path / "skills-staging.json", '{"schema": 1,\n "entries": [],\n "schema": 1}\n')
    assert dh.refused(dh.check(af_bin, "skills-staging", path)) == (
        f"{path}:3: duplicate key 'schema' (first at line 1)"
    )


@pytest.mark.parametrize("kind", ["profile", "team", "yaml"])
def test_non_utf8_or_empty_declaration_is_an_error_not_an_empty_file(af_bin, tmp_path: Path, kind):
    """원장 #300 — 유지(손상 선언은 빈 선언이 아니다; AGENTS.md "손상·미지원 스키마를 빈 상태로 읽지 않는다")."""
    name = YAML_KINDS[kind]
    broken = tmp_path / "broken" / name
    broken.parent.mkdir()
    broken.write_bytes(b"id: probe\nbranching:\n  base: m\xffain\n")
    assert dh.refused(dh.check(af_bin, kind, broken)).startswith(f"{broken}:3: ")
    empty = dh.write(tmp_path / "empty" / name, "# only a comment\n")
    assert dh.refused(dh.check(af_bin, kind, empty)).startswith(f"{empty}:")


def test_yaml_syntax_error_names_file_and_line(af_bin, tmp_path: Path):
    """원장 #300 — 유지(구문 오류도 파일·줄)."""
    path = dh.write(tmp_path / "probe.yaml", "id: probe\ngates:\n  - id: [unclosed\n")
    assert dh.refused(dh.check(af_bin, "profile", path)).startswith(f"{path}:")


def test_shipped_yaml_passes_the_strict_loader(af_bin, repo: Path, tmp_path: Path):
    """원장 #300 — 유지(배포 YAML의 중복 키 등은 CI가 검사; 내장 자산 목록 전부를 같은 로더로).

    Every embedded ``*.yaml``/``*.yml`` asset loads through the strict loader,
    and every catalog profile also passes the profile schema.
    """
    # design §14.1 v2.10.4: `kit` is relayed and needs an installation (fixture prep only).
    listing = dh.af(af_bin, "kit", "assets", "--list", cwd=dh.installed_cwd(af_bin))
    assert listing.returncode == 0, listing.stderr
    shipped = [p for p in listing.stdout.splitlines() if p.endswith((".yaml", ".yml"))]
    assert "profiles/generic.yaml" in shipped
    for rel in shipped:
        path = repo / "assets" / rel
        kind = "profile" if rel.startswith("profiles/") and not Path(rel).name.startswith("_") else "yaml"
        result = dh.check(af_bin, kind, path)
        assert result.returncode == 0, (rel, result.stderr)


# --- the bundle pin of a run (PR 9) -------------------------------------------------------------

import start_helpers as sh  # noqa: E402
import ledger_fixture as lf  # noqa: E402


def test_bundle_digest_mismatch_blocks_and_refuses_new_approval(af_bin, tmp_path: Path):
    """원장 #224 — 유지(run은 생성 때 pin한 정의로만 재개 — pin 사본 digest 불일치는 `blocked(bundle_invalid)`, 최신 정의로 대체하지 않고 새 승인을 받지 못한다)."""
    rp = sh.setup(af_bin, tmp_path, files={"pyproject.toml": "[project]\nname = \"x\"\n"})
    body, _ = sh.ok_start(rp)
    run, ws = body["run"], sh.ws_of(body)
    graph = sh.one(rp, run, "bundle.pinned")["graph"]
    copy = lf.run_dir(rp.common, run) / "bundle" / "composition.yaml"
    assert sh.records and copy.is_file()
    import hashlib
    assert hashlib.sha256(copy.read_bytes()).hexdigest() == graph["digest_source"]
    host = {"CLAUDECODE": "1"}
    (rp.leader / "README.md").write_text("drift\n")
    drifted = sh.af(rp, "continue", "--run", run, cwd=ws, extra_env=host)
    token = sh.lines(drifted)["approval_command"].rsplit(" ", 1)[1]
    copy.write_text(copy.read_text() + "# edited\n")
    import json
    result = sh.af(rp, "continue", "--run", run, "--approve", token, cwd=ws, extra_env=host)
    assert result.returncode == 2
    assert sh.report(result)["decision"] == {"decision": "blocked", "reason": "bundle_invalid"}
    assert "approval_command" not in sh.lines(result)
    # The block is a ledger fact (v2.10.10 §5 `bundle.observed`): replay reproduces it (INV-2).
    assert sh.of_type(rp, run, "bundle.observed")[-1]["payload"]["state"] == "mismatch"
    replay = json.loads(sh.af(rp, "replay", "--run", run).stdout)
    assert replay["final"] == sh.report(result)["decision"]
    assert not sh.of_type(rp, run, "approval.leader_drift_ack")
    status = sh.af(rp, "status", "--run", run)
    assert {r["run"]: r for r in sh.report(status)["runs"]}[run]["observed_now"]["bundle"] == "mismatch"
    # A repeated pin in the ledger is the same block from next() itself.
    records = [{k: v for k, v in r.items() if k not in ("seq", "prev_hash", "hash", "run")}
               for r in sh.records(rp, run)]
    records.append(next(r for r in records if r["type"] == "bundle.pinned"))
    lf.write_run(rp.common, run, records)
    copy.write_text(copy.read_text().replace("# edited\n", ""))
    twice = sh.af(rp, "continue", "--run", run, "--approve", token, cwd=ws, extra_env=host)
    assert sh.report(twice)["decision"] == {"decision": "blocked", "reason": "bundle_invalid"}
    assert not sh.of_type(rp, run, "approval.leader_drift_ack")


# --- core-stage1 verify.error → @blocked (design §9·§10.3 G-P10, PR 10) ------------------------

import uuid  # noqa: E402

import verify_helpers as vh  # noqa: E402


def test_verify_error_in_core_stage1_is_blocked_not_rework(af_bin, tmp_path: Path):
    """원장 #119 — 유지(timeout된 gate는 error로 라우팅된다 — product-gaps G-P10: 환경 사유이므로 `core-stage1`도 `verify.error → @blocked`(`blocked(graph_declared{node: verify, key: error})`), attempt·round 비소비, rework(`work` 재진입) 없음; 같은 run이 `continue`로 재실행해 전진한다(resume-closed))."""
    marker = Path("/dev/shm") / f"af-slow-{uuid.uuid4().hex}"
    script = vh.gate_script(f"""
import pathlib, time
if pathlib.Path({str(marker)!r}).exists():
    time.sleep(30)
junit([('test_ok', 'passed')])
""")
    marker.write_text("environment is slow\n")
    try:
        rp, body = vh.setup(af_bin, tmp_path, [vh.gate("test", ["python3", "gate.py"], timeout_s=1)],
                            files={"gate.py": script}, judge_inputs=["gate.py"])
        vh.work(rp, body, {"a.txt": "a\n"})
        first = vh.cont(rp, body)
        assert first.returncode == 2
        blocked = {"decision": "blocked", "reason": "graph_declared", "node": "verify", "key": "error"}
        assert vh.decision(first) == blocked
        assert vh.results(rp, body)[-1]["payload"]["result"] == "error"
        assert vh.consuming(rp, body) == []
        assert [r["payload"]["reason"] for r in vh.of_type(rp, body, "run.blocked")] == ["graph_declared"]
        again = vh.cont(rp, body)
        assert vh.decision(again) == blocked
        assert len(vh.of_type(rp, body, "run.blocked")) == 1
        assert vh.consuming(rp, body) == []
        marker.unlink()
        resumed = vh.cont(rp, body)
        assert vh.results(rp, body)[-1]["payload"]["result"] == "green"
        # verify green → review: no reviewer is pinned here, so the review
        # node blocks review_unavailable (§9, PR 12) — the verify block is gone.
        assert vh.decision(resumed) == {"decision": "blocked", "reason": "review_unavailable"}
        assert vh.consuming(rp, body) == []
    finally:
        marker.unlink(missing_ok=True)


# --- the graph interpreter (design §10, §20.2 PR 11) ---------------------------------------

import graph_helpers as gh  # noqa: E402

CORE = Path(__file__).resolve().parent.parent / "assets" / "compositions" / "core-stage1" / "1.yaml"


def _composition(tmp_path: Path, text: str) -> Path:
    return dh.write(tmp_path / "graph" / "core-stage1.yaml", text)


def test_builtin_graphs_pass_their_own_validator(af_bin, tmp_path: Path):
    """원장 #224 — 유지(로더 revision 의사 엣지는 pin된 전개본의 일부 — `digest_expanded`에 들어가고 `start`가 그 digest를 pin한다; midrun r1 D-R17) — 설계 §10.3·§10.5 V03–V07·V14(`test_builtin_graphs_pass_their_own_validator`).

    The shipped ``core-stage1@1`` validates; its expansion holds the 10
    declared edges and the 11 loader-generated ``stale(*)`` revision edges,
    its structural fuel bound is 110, and ``start`` pins exactly that
    expansion digest (the one the fixtures use).
    """
    body = json.loads(dh.check(af_bin, "composition", CORE).stdout)
    assert body["ok"] is True and body["errors"] == [], body["errors"]
    assert body["digest_expanded"] == lf.CORE_STAGE1_EXPANDED
    assert body["fuel_bound"] == 110
    edges = body["expanded"]["edges"]
    generated = sorted((e["from"], e["key"], e["to"]) for e in edges if e["generated"])
    assert len([e for e in edges if not e["generated"]]) == 10
    assert generated == sorted(
        [(n, "stale(spec)", "spec") for n in ("plan", "work", "verify", "review", "spec_check", "done")]
        + [(n, "stale(plan)", "plan") for n in ("work", "verify", "review", "spec_check", "done")])
    assert all(e["class"] == "revision" for e in edges if e["generated"])
    rp = sh.setup(af_bin, tmp_path / "start", files={"pyproject.toml": "[project]\nname = \"x\"\n"})
    started, _ = sh.ok_start(rp)
    assert sh.one(rp, started["run"], "bundle.pinned")["graph"]["digest_expanded"] == lf.CORE_STAGE1_EXPANDED


def test_rework_key_edge_on_a_cycle_requires_a_collector_target(af_bin, tmp_path: Path):
    """원장 #182 — 유지(graph-invariant: rework key 엣지가 순환 위에 있으면 target은 collector여야 한다 — 아니면 V07이 순환과 collector 아닌 target을 이름으로 보고) — 설계 §10.2 V07(#178·#287·#406)."""
    text = CORE.read_text().replace(
        "prompt_ref: prompts/work.md, collector: true, rounds_max: policy.review_rounds_max}",
        "prompt_ref: prompts/work.md}")
    result = dh.check(af_bin, "composition", _composition(tmp_path, text))
    assert result.returncode == 2, result.stdout + result.stderr
    errors = json.loads(result.stdout)["errors"]
    v07 = [e for e in errors if e["code"] == "V07"]
    assert v07, errors
    assert "verify.fail → work (not a collector)" in v07[0]["message"]
    assert "review.request-changes → work (not a collector)" in v07[0]["message"]
    assert set(v07[0]["cycle"]) >= {"work", "verify"}
    assert "#182" in v07[0]["related"] and "#178" in v07[0]["related"]
    # Forward keys alone closing a cycle are the same error.
    forward = CORE.read_text().replace("review:     {approve: spec_check, request-changes: work}",
                                       "review:     {approve: work, request-changes: work}")
    result = dh.check(af_bin, "composition", _composition(tmp_path / "f", forward))
    assert result.returncode == 2
    assert any(e["code"] == "V07" for e in json.loads(result.stdout)["errors"])


@pytest.mark.parametrize("case,code", [
    ("missing_edge", "V04"), ("foreign_key", "V03"), ("declared_stale", "V03"),
    ("one_approval", "V10"), ("no_rounds", "V14"), ("stage3_kind", "V12"),
])
def test_composition_validator_reports_each_violation_with_its_code(af_bin, tmp_path: Path, case, code):
    """원장 해당 없음 — 설계 §10.5 V03·V04·V10·V12·V14: 오류는 `{code, path, message, related}` 목록·rc 2이고 조용히 충족된 것으로 취급하지 않는다."""
    base = CORE.read_text()
    edits = {
        "missing_edge": ("verify:     {green: review, fail: work, error: '@blocked'}",
                         "verify:     {green: review, fail: work}"),
        "foreign_key": ("work:       {exited: verify}", "work:       {exited: verify, green: verify}"),
        "declared_stale": ("work:       {exited: verify}", "work:       {exited: verify, 'stale(spec)': spec}"),
        "one_approval": ("min_approvals: 2", "min_approvals: 1"),
        "no_rounds": ("max_tasks: 1, collector: true, rounds_max: policy.max_plan_revs}",
                      "max_tasks: 1, collector: true}"),
        "stage3_kind": ("spec_check: {kind: spec_check, phase: verifying}",
                        "spec_check: {kind: spec_check, phase: verifying}\n  fan:        {kind: fan_out}"),
    }
    old, new = edits[case]
    assert old in base
    result = dh.check(af_bin, "composition", _composition(tmp_path, base.replace(old, new)))
    assert result.returncode == 2, result.stdout
    errors = json.loads(result.stdout)["errors"]
    assert any(e["code"] == code for e in errors), errors
    assert all(set(e) >= {"code", "path", "message", "related"} for e in errors)


def _to_verify(run: gh.Run, sha: str, result: str) -> None:
    """The worker's commit, the work → verify edge (as `continue` would take it)
    and the controller's receipt, appended as fixture facts (no controller verify runs here)."""
    frm, to = run.active(), run.next_invocation()
    run.add(gh.tree(sha), lf.edge_taken(frm, "exited", "verify", to), gh.verify(sha, result))


def test_rework_cycles_are_bounded(af_bin, tmp_path: Path):
    """원장 #178 — 유지(모든 rejection collector는 target별 `rounds_max`에서 차단 — cap은 통과 조건이 아니다; verify `fail`·review `request-changes`가 같은 `work` collector의 round를 함께 센다, round 리셋 없음) — 설계 §10.2."""
    repo = gh.repo(af_bin, tmp_path)
    run = gh.Run(af_bin, repo, 1, gh.at_work())
    shas = [f"{i:x}" * 40 for i in range(1, 6)]
    for round_no, sha in enumerate(shas[:3], start=1):
        _to_verify(run, sha, "fail")
        assert run.decision() == {"decision": "render"}  # verify.fail → work (rework), the work node renders
        edge = run.edges()[-1]
        assert (edge["key"], edge["to_path"], edge["class"], edge.get("collector"), edge.get("round")) == (
            "fail", "work", "rework", "work", round_no)
    # The fourth rework into `work` is blocked, not taken.
    _to_verify(run, shas[3], "fail")
    assert run.decision() == {"decision": "blocked", "reason": "rework_cap"}
    assert [e["round"] for e in run.edges() if e["class"] == "rework"] == [1, 2, 3]
    assert run.decision() == {"decision": "blocked", "reason": "rework_cap"}  # resume never passes a cap
    code, body = run.replay()
    assert code == 0 and body["verdict"] == "reproduced", body["edges"]

    # review request-changes counts against the same collector (review_cap).
    run2 = gh.Run(af_bin, repo, 2, gh.at_work())
    for i, sha in enumerate(shas[:3]):
        _to_verify(run2, sha, "green" if i else "fail")
        if i:
            assert run2.decision() == gh.AT_REVIEW
            run2.add(gh.review(sha, "request-changes"))
        assert run2.decision() == {"decision": "render"}
    _to_verify(run2, shas[3], "green")
    assert run2.decision() == gh.AT_REVIEW
    run2.add(gh.review(shas[3], "request-changes"))
    assert run2.decision() == {"decision": "blocked", "reason": "review_cap"}


def test_forward_key_entry_into_collector_is_not_a_round(af_bin, tmp_path: Path):
    """원장 #406 — 유지(F13: forward key로 collector에 들어가는 순차 진입은 fix 라운드가 아니다; 명시 rework key 진입만 센다) — 설계 §10.2."""
    repo = gh.repo(af_bin, tmp_path)
    run = gh.Run(af_bin, repo, 1, [lf.run_created(), lf.policy_pinned(), lf.bundle_pinned(),
                                   lf.node_entered("i1", "spec", "spec"), lf.spec_baselined()])
    assert run.decision() == {"decision": "render"}  # spec → plan taken by `continue`, plan renders
    run.add(lf.plan_validated())
    # plan.validated → work: a forward key into the `work` collector — no
    # round; the session's first attempt is reserved and the node renders.
    assert run.decision() == {"decision": "render"}
    plan_to_work = [e for e in run.edges() if e["to_path"] == "work"]
    assert [(e["key"], e["class"], e.get("round")) for e in plan_to_work] == [("validated", "forward", None)]
    assert [r["payload"]["cause"] for r in run.records() if r["type"] == "attempt.reserved"] == ["initial"]
    _to_verify(run, lf.SHA_B, "fail")
    run.decision()
    rework = run.edges()[-1]
    assert (rework["class"], rework["round"]) == ("rework", 1)  # the first counted round
    code, body = run.replay()
    assert code == 0, body["edges"]


def test_no_handler_wait_is_unreachable_after_the_interpreter(af_bin, tmp_path: Path):
    """원장 해당 없음 — 설계 §6 v2.10: `wait{no_handler}`는 해석기 전(PR 2–10) 과도기 값이고 `core-stage1`의 모든 도달 가능 상태에서 나오지 않는다.

    A run is driven through every node of core-stage1 (spec, plan, work,
    verify fail → work, verify, review, spec_check unmet → plan, done) with
    every intermediate state recorded; no row of the replayed Decision column
    and no `continue` answer is `wait{no_handler}`.
    """
    repo = gh.repo(af_bin, tmp_path)
    run = gh.Run(af_bin, repo, 1, [lf.run_created(), lf.policy_pinned(), lf.bundle_pinned(),
                                   lf.node_entered("i1", "spec", "spec"), lf.spec_baselined()])
    answers = [run.decision()]
    run.add(lf.plan_validated())
    answers.append(run.decision())
    _to_verify(run, lf.SHA_B, "fail")
    answers.append(run.decision())
    _to_verify(run, lf.SHA_C, "green")
    answers.append(run.decision())
    run.add(gh.review(lf.SHA_C), gh.review(lf.SHA_C, reviewer="fixture-b"))
    answers.append(run.decision())  # spec_check unmet (no evidence) → plan
    run.add(lf.plan_validated(rev=2, cause="rework"))
    answers.append(run.decision())
    sha = "e" * 40
    _to_verify(run, sha, "green")
    answers.append(run.decision())
    run.add(gh.review(sha), gh.review(sha, reviewer="fixture-b"), gh.spec_met(sha), gh.integrity(sha))
    answers.append(run.decision())
    assert answers[-1] == {"decision": "done"}, answers
    no_handler = {"decision": "wait", "on": "no_handler"}
    assert no_handler not in answers
    code, body = run.replay()
    assert code == 0, body
    assert no_handler not in [row["decision"] for row in body["rows"]]


def test_replay_reproduces_the_edge_taken_column(af_bin, tmp_path: Path):
    """원장 #38 — 유지(모든 진입점이 같은 해석기 — `continue`의 Decision과 `replay`의 final이 같다) — 설계 §6 `replay`(product-gaps G-P10): `edge.taken` 열을 재계산해 기록과 같음을 보이고, 바꾼 전이는 `diverged`(rc 1)."""
    repo = gh.repo(af_bin, tmp_path)
    run = gh.Run(af_bin, repo, 1, gh.at_work())
    _to_verify(run, lf.SHA_B, "green")
    last = run.decision()
    run.add(gh.review(lf.SHA_B), gh.review(lf.SHA_B, reviewer="fixture-b"), gh.spec_met(lf.SHA_B),
            gh.integrity(lf.SHA_B))
    last = run.decision()
    assert last == {"decision": "done"}
    assert run.types()[-1] == "run.done"
    code, body = run.replay()
    assert code == 0 and body["verdict"] == "reproduced"
    assert body["final"] == last
    assert len(body["edges"]) == len(run.edges()) and all(e["match"] for e in body["edges"])
    assert [e["recorded"]["to_path"] for e in body["edges"]] == [
        "plan", "work", "verify", "review", "spec_check", "done"]
    # A transition the interpreter would not take diverges.
    records = gh.strip(run.records())
    for record in records:
        if record["type"] == "edge.taken" and record["payload"]["to_path"] == "review":
            record["payload"]["to_path"] = "spec_check"
    run.ledger.write_bytes(lf.ledger_bytes(lf.seal(run.run, records)))
    code, body = run.replay()
    assert code == 1 and body["verdict"] == "diverged"
    assert [e["match"] for e in body["edges"]].count(False) >= 1


def test_done_does_not_depend_on_render_emitted_or_submitted(af_bin, tmp_path: Path):
    """원장 #181 — 유지(열람·전달 관측을 완료 gate로 쓰지 않는다) — 설계 §33.1·§33.6(2026-10-28): `render.emitted`·`render.submitted`는 산출·제출 관측이지 완료 전제가 아니다 — done에 닿은 ledger에서 그 레코드를 모두 지워도 replay final은 같은 `done`이다."""
    repo = gh.repo(af_bin, tmp_path)
    run = gh.Run(af_bin, repo, 1, gh.at_work())
    _to_verify(run, lf.SHA_B, "green")
    run.decision()
    run.add(gh.review(lf.SHA_B), gh.review(lf.SHA_B, reviewer="fixture-b"), gh.spec_met(lf.SHA_B),
            gh.integrity(lf.SHA_B))
    assert run.decision() == {"decision": "done"}
    kept = [r for r in gh.strip(run.records()) if r["type"] not in ("render.emitted", "render.submitted")]
    stripped = gh.Run(af_bin, repo, 2, kept)
    code, body = stripped.replay()
    assert body["final"] == {"decision": "done"}, body["final"]


def _entry_point_states() -> dict[str, list[dict]]:
    """Ledger tails across the core-stage1 graph: work, verify fail/green, review receipts (→ done), blocked."""
    green = [*gh.at_work(), gh.tree(lf.SHA_B), lf.edge_taken("i3", "exited", "verify", "i4"),
             gh.verify(lf.SHA_B, "green")]
    return {
        "work": gh.at_work(),
        "verify_fail": [*gh.at_work(), gh.tree(lf.SHA_B), lf.edge_taken("i3", "exited", "verify", "i4"),
                        gh.verify(lf.SHA_B, "fail")],
        "verify_green": green,
        "review_receipts": [*green, gh.review(lf.SHA_B), gh.review(lf.SHA_B, reviewer="fixture-b"),
                            gh.spec_met(lf.SHA_B), gh.integrity(lf.SHA_B)],
        "provider_unavailable": [*gh.at_work(), lf.provider_error("c1")],
        "bundle_invalid": [lf.run_created()],
    }


def _status_decision(af_bin, repo: Path, run: str) -> dict:
    result = gh.af(af_bin, repo, "status", "--run", run)
    assert result.returncode == 0, result.stdout + result.stderr
    rows = {r["run"]: r for r in json.loads(result.stdout.splitlines()[0])["runs"]}
    return rows[run]["decision"]


@pytest.mark.parametrize("state", sorted(_entry_point_states()))
def test_all_entry_points_agree_on_decision(af_bin, tmp_path: Path, state: str):
    """원장 #38 — 유지(모든 진입점이 같은 workflow에 같은 route·gate 판정) — 설계 §1·§4.3 INV-2·§6·§10.1: 같은 ledger tail에서 `status`(읽기 전용)·`replay`(재계산)·`continue`(실행)가 같은 `next()`를 쓴다 — `continue` 전 tail에서 `status` == `replay` final, `continue`가 자기 결정을 수행한 뒤의 tail에서 `continue` 보고 == `status` == `replay` final(`reproduced`)."""
    repo = gh.repo(af_bin, tmp_path)
    run = gh.Run(af_bin, repo, 1, _entry_point_states()[state])
    code, before = run.replay()
    assert code in (0, 2), before
    assert _status_decision(af_bin, repo, run.run) == before["final"]
    result = run.cont()
    assert result.stdout, result.stderr
    decided = json.loads(result.stdout.splitlines()[0])["decision"]
    code, after = run.replay()
    assert after["verdict"] == "reproduced", after
    assert after["final"] == decided
    assert _status_decision(af_bin, repo, run.run) == decided


def test_rework_reentry_does_not_consume_attempts(af_bin, tmp_path: Path):
    """원장 #178 — 유지(rework 재진입은 round를 세지 attempt를 소비하지 않는다) — 설계 §4.1·§10.2 (§10 그래프 1단계 guard): `max_attempts: 1`에서도 verify `fail` → `work` 재진입은 새 invocation(`cause`가 `retry`가 아닌 새 `attempt.reserved`)으로 render되고 `attempt_cap`이 아니다 — 상한은 한 invocation 안의 retry 횟수(§4.1)라 같은 invocation 안의 실패(`task.failed`)만 소비한다(대조군: 그 invocation 안의 retry가 다시 실패하면 `attempt_cap`)."""
    repo = gh.repo(af_bin, tmp_path)
    run = gh.Run(af_bin, repo, 1, lf.base_run(max_attempts=1))
    for sha in (lf.SHA_B, lf.SHA_C):
        _to_verify(run, sha, "fail")
        assert run.decision() == {"decision": "render"}
        assert run.edges()[-1]["class"] == "rework"
        reserved = [r for r in run.records() if r["type"] == "attempt.reserved"]
        assert reserved[-1]["payload"]["cause"] != "retry", reserved[-1]  # a new invocation, not a retry
    invocations = {r["payload"]["invocation"] for r in run.records() if r["type"] == "render.emitted"}
    assert len(invocations) >= 2
    # Control: failures inside one invocation do consume — the retry budget runs out.
    for _ in range(2):
        current = [r for r in run.records() if r["type"] == "attempt.reserved"][-1]["payload"]["attempt"]
        run.add(lf.task_failed("t1", current, "crash"))
        last = run.decision()
    assert [r["payload"]["cause"] for r in run.records() if r["type"] == "attempt.reserved"][-1] == "retry"
    assert last == {"decision": "blocked", "reason": "attempt_cap"}


def test_no_head_moving_node_after_last_run_verify(af_bin, tmp_path: Path):
    """원장 해당 없음 — 설계 §9 신선도·§10.5 V09′(§10 그래프 1단계 guard): 마지막 run scope `verify` 뒤 `done`으로 가는 경로에 HEAD를 움직이는 kind(`agent_step`)를 두면 validator가 그 노드를 `V09′`로 거부한다(대조군: 내장 core-stage1은 통과)."""
    base = CORE.read_text()
    assert dh.check(af_bin, "composition", _composition(tmp_path / "ok", base)).returncode == 0
    edited = base.replace(
        "  spec_check: {kind: spec_check, phase: verifying}\n",
        "  spec_check: {kind: spec_check, phase: verifying}\n"
        "  polish:     {kind: agent_step, phase: executing, workspace: integration, prompt_ref: prompts/work.md}\n",
    ).replace("  review:     {approve: spec_check, request-changes: work}\n",
              "  review:     {approve: polish, request-changes: work}\n  polish:     {exited: spec_check}\n")
    assert edited != base
    result = dh.check(af_bin, "composition", _composition(tmp_path / "bad", edited))
    assert result.returncode == 2, result.stdout
    errors = json.loads(result.stdout)["errors"]
    assert any(e["code"] == "V09′" and e["path"] == "nodes.polish" for e in errors), errors
