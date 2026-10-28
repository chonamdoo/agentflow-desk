"""#300 — the strict YAML loader shared by every declaration file (design §7.1·§10.4, G-P15)."""

from __future__ import annotations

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
                            files={"gate.py": script})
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
        assert vh.decision(resumed)["decision"] != "blocked"
        assert vh.consuming(rp, body) == []
    finally:
        marker.unlink(missing_ok=True)
