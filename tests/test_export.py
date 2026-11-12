"""`af export` guards (design §16.1, §32.x `feat/1b-export`; product-gaps G-P18 `--support`, G-P22 `--redact-free-text`).

Output contract read here (design §32.x `feat/1b-export`):

* ``af export --run <id> --out <file> [--redact-free-text] [--support]``
  writes one uncompressed POSIX ustar file and prints one JSON line
  ``{run, out, sha256, bytes, items, omitted, redacted, replayable}``;
  refusals are rc 2 with nothing written;
* members: ``manifest.json`` first, then every other member in path byte
  order; fixed headers (mode 0644, uid/gid 0, empty uname/gname, mtime 0,
  regular files only); the archive is a multiple of 10240 bytes;
* ``manifest.json``: ``{format, version, run, kit_version, mode{redact_identity,
  redact_free_text, support}, ledger{state, records, sha256, bytes, ended,
  error_line, dropped_lines}, chain_root, redacted, chain_verified,
  replay{replayable, verdict, records, decisions_sha256, llm_reproducible},
  items[{path, sha256, bytes}], omitted[{path, reason, sha256?, bytes?}],
  missing[{item, reason}], redactions{free_text, identity}}``;
* a redacted free string is ``<redacted:free_text:sha256:<hex>>`` (secret-shaped
  originals: ``<redacted:secret_shaped>``);
* ``af replay --export <file>`` checks the archive and replays its ledger:
  rc 0 ``{…replay report…, export_match: true}``, rc 2 ``{verdict:
  unverifiable, reason, decisions_sha256}`` for a redacted or unreadable one;
  ``af replay --run`` prints ``decisions_sha256`` too.
"""

from __future__ import annotations

import hashlib
import io
import json
import os
import shutil
import tarfile
from pathlib import Path

import pytest

import graph_helpers as gh
import install_helpers as ih
import ledger_fixture as lf

SECRET_TEXT = "deploy with password=hunter2"
FILE_SECRET = "Authorization: Bearer sk-ant-api03-QWERTYUIOPASDFGHJKLZXCVBNM1234567890abcd"
TOP_CANARY = "top-level-notes-canary-0c1f"
OUTSIDE_CANARY = "outside-runtime-root-canary-9d2e"


def _sha(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def _export(run: gh.Run, out: Path, *flags: str):
    return gh.af(run.af_bin, run.repo, "export", "--run", run.run, "--out", str(out), *flags)


def _ok(run: gh.Run, out: Path, *flags: str) -> dict:
    result = _export(run, out, *flags)
    assert result.returncode == 0, result.stderr
    report = json.loads(result.stdout.splitlines()[0])
    assert report["sha256"] == _sha(out.read_bytes()) and report["bytes"] == out.stat().st_size
    return report


def _members(out: Path) -> dict[str, bytes]:
    with tarfile.open(out, "r:") as tar:
        return {m.name: tar.extractfile(m).read() for m in tar.getmembers()}


def _manifest(out: Path) -> dict:
    return json.loads(_members(out)["manifest.json"])


def _run_dir(run: gh.Run) -> Path:
    return lf.run_dir(run.common, run.run)


def _review_copy(run: gh.Run, text: str) -> tuple[dict, str]:
    data = text.encode()
    digest = _sha(data)
    path = _run_dir(run) / "render" / f"review-{digest}.txt"
    path.parent.mkdir(parents=True, exist_ok=True, mode=0o700)
    path.write_bytes(data)
    record = gh.review(lf.SHA_B, "request-changes", "fixture-a")
    record["payload"]["output"] = {"sha256": digest, "bytes": len(data)}
    return record, f"render/review-{digest}.txt"


def _rework_run(af_bin: Path, repo: Path, n: int) -> gh.Run:
    """A fixture run the interpreter drove to a review rework (edges appended by `af continue`)."""
    run = gh.Run(af_bin, repo, n, gh.at_work())
    run.add(gh.tree(lf.SHA_B), lf.edge_taken("i3", "exited", "verify", "i4"), gh.verify(lf.SHA_B))
    assert run.decision() == gh.AT_REVIEW
    record, _ = _review_copy(run, "must-fix: the flag is never read\n\nverdict: request-changes\n")
    run.add(record)
    assert run.decision() == {"decision": "render"}
    assert run.edges()[-1]["key"] == "request-changes"
    rendered = run.render(run.token())
    assert rendered.returncode == 0, rendered.stderr
    return run


def _out(tmp_path: Path, name: str) -> Path:
    directory = tmp_path / "exports"
    directory.mkdir(exist_ok=True)
    return directory / name


def test_export_is_a_deterministic_ustar_with_a_manifest_of_every_member(af_bin: Path, tmp_path: Path):
    """원장 #14 — 유지(export가 만든 manifest·replay·support 구성원에 로컬 절대 경로 없음 — run 파일은 digest에 묶인 원본 바이트) — 설계 §16.1·§32.x `feat/1b-export` 형식: 같은 run 상태는 같은 아카이브 바이트(digest)를 낸다(`--out` 이름·파일 mtime 무관); 구성원은 `manifest.json` 먼저·경로 순·고정 헤더이고 manifest `items[]`는 manifest 밖 모든 구성원의 `{path, sha256, bytes}`이며 run 파일 바이트는 원본 그대로다."""
    repo = gh.repo(af_bin, tmp_path)
    run = _rework_run(af_bin, repo, 1)
    first = _out(tmp_path, "a.tar")
    report = _ok(run, first)
    for path in _run_dir(run).rglob("*"):
        os.utime(path, (1, 1), follow_symlinks=False)
    second = _out(tmp_path, "other-name.tar")
    again = _ok(run, second)
    assert first.read_bytes() == second.read_bytes() and report["sha256"] == again["sha256"]
    assert first.stat().st_size % 10240 == 0
    with tarfile.open(first, "r:") as tar:
        infos = tar.getmembers()
    names = [i.name for i in infos]
    assert names[0] == "manifest.json"
    assert names[1:] == sorted(names[1:], key=lambda n: n.encode())
    for info in infos:
        assert info.isreg() and (info.mode, info.uid, info.gid, info.mtime) == (0o644, 0, 0, 0), info.name
        assert (info.uname, info.gname) == ("", ""), info.name
    members = _members(first)
    manifest = json.loads(members["manifest.json"])
    assert manifest["format"] == "af-export" and manifest["version"] == 1 and manifest["run"] == run.run
    assert manifest["mode"] == {"redact_identity": True, "redact_free_text": False, "support": False}
    assert {i["path"]: (i["sha256"], i["bytes"]) for i in manifest["items"]} == {
        name: (_sha(data), len(data)) for name, data in members.items() if name != "manifest.json"}
    directory = _run_dir(run)
    expected = {"ledger.jsonl", "replay.json"} | {
        p.relative_to(directory).as_posix() for sub in ("bundle", "render", "verify", "review", "plan", "handoff")
        for p in (directory / sub).rglob("*") if p.is_file() and not p.is_symlink()}
    assert set(members) - {"manifest.json"} == expected
    for name in expected - {"replay.json"}:
        assert members[name] == (directory / name).read_bytes(), name
    ledger = (directory / "ledger.jsonl").read_bytes()
    records = lf.read_records(directory / "ledger.jsonl")
    assert manifest["ledger"]["state"] == "valid" and manifest["ledger"]["records"] == len(records)
    assert (manifest["ledger"]["sha256"], manifest["ledger"]["bytes"]) == (_sha(ledger), len(ledger))
    assert manifest["chain_root"] == records[-1]["hash"]
    assert manifest["redacted"] is False and manifest["chain_verified"] is True
    assert manifest["replay"]["replayable"] is True and manifest["replay"]["llm_reproducible"] is False
    assert {m["item"] for m in manifest["missing"]} >= {"transcripts", "integration_diff"}
    assert report["items"] == len(manifest["items"]) and report["redacted"] is False
    # #14: what the export generates names no local absolute path.
    for name in ("manifest.json", "replay.json"):
        text = members[name].decode()
        for local in (str(repo), str(tmp_path), os.path.realpath(tmp_path), str(first)):
            assert local not in text, (name, local)


def test_export_replays_to_the_same_decisions(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §32.x `feat/1b-export` `af replay`와의 관계(INV-2, G-P18): redaction 없는 export는 `af replay --export`로 같은 Decision 열(`decisions_sha256`·rows·edges·final)을 재현하고, 풀어낸 ledger를 다른 저장소에 둔 `af replay --run`도 같다; 바뀐 구성원은 rc 2; redaction된 export는 rc 2 `unverifiable`이되 원본과 같은 `decisions_sha256`를 증언한다."""
    repo = gh.repo(af_bin, tmp_path)
    run = _rework_run(af_bin, repo, 1)
    direct = gh.af(af_bin, repo, "replay", "--run", run.run)
    assert direct.returncode == 0, direct.stderr
    original = json.loads(direct.stdout)
    assert original["verdict"] == "reproduced" and len(original["decisions_sha256"]) == 64
    out = _out(tmp_path, "run.tar")
    _ok(run, out)
    members = _members(out)
    manifest = json.loads(members["manifest.json"])
    assert manifest["replay"]["decisions_sha256"] == original["decisions_sha256"]
    recorded = json.loads(members["replay.json"])
    for key in ("rows", "checked", "edges", "final", "verdict", "records"):
        assert recorded[key] == original[key], key
    # Replayed from the archive alone (no repository needed: run from an empty directory).
    empty = tmp_path / "empty"
    empty.mkdir()
    replayed = gh.af(af_bin, empty, "replay", "--export", str(out))
    assert replayed.returncode == 0, replayed.stderr
    body = json.loads(replayed.stdout)
    assert body["export_match"] is True and body["verdict"] == "reproduced"
    for key in ("rows", "checked", "edges", "final", "decisions_sha256"):
        assert body[key] == original[key], key
    assert any(e["recorded"]["key"] == "request-changes" and e["match"] for e in body["edges"])
    # The extracted ledger in another repository replays to the same column.
    other = gh.repo(af_bin, tmp_path / "second")
    target = lf.run_dir(other / ".git", run.run)
    target.mkdir(parents=True, mode=0o700)
    (target / "ledger.jsonl").write_bytes(members["ledger.jsonl"])
    there = gh.af(af_bin, other, "replay", "--run", run.run)
    assert there.returncode == 0, there.stderr
    elsewhere = json.loads(there.stdout)
    for key in ("rows", "checked", "edges", "final", "verdict", "decisions_sha256"):
        assert elsewhere[key] == original[key], key
    # A changed member is never replayed.
    tampered = _out(tmp_path, "tampered.tar")
    with tarfile.open(out, "r:") as src, tarfile.open(tampered, "w:", format=tarfile.USTAR_FORMAT) as dst:
        for info in src.getmembers():
            data = src.extractfile(info).read()
            if info.name == "ledger.jsonl":
                data = data.replace(b'"t1"', b'"t2"', 1)
            info.size = len(data)
            dst.addfile(info, io.BytesIO(data))
    bad = gh.af(af_bin, empty, "replay", "--export", str(tampered))
    assert bad.returncode == 2 and "ledger.jsonl" in bad.stderr, (bad.stdout, bad.stderr)
    # A redacted export testifies the column by digest only.
    redacted = _out(tmp_path, "redacted.tar")
    _ok(run, redacted, "--redact-free-text")
    refused = gh.af(af_bin, empty, "replay", "--export", str(redacted))
    assert refused.returncode == 2, refused.stderr
    answer = json.loads(refused.stdout)
    assert answer["verdict"] == "unverifiable" and answer["reason"] == "redacted"
    assert answer["decisions_sha256"] == original["decisions_sha256"]


def _all_bytes(out: Path) -> bytes:
    return out.read_bytes()


def test_export_never_carries_secrets_or_anything_outside_the_run_file_set(af_bin: Path, tmp_path: Path):
    """원장 #381 — 비해당 유지(보관 원자료의 비밀 제거 사례는 G-P7 fixture로만) — 설계 §13(d)·§32.x `feat/1b-export` 비밀·파일 집합(I4): run `secret`(token 키)·lock·최상위 미지 파일·runtime root 밖을 가리키는 symlink(따르지 않음)·비밀 모양 줄의 review 사본은 아카이브의 어떤 바이트에도 없다; writer를 우회해 ledger에 들어간 비밀 모양 필드는 기본 export가 거부(rc 2, 필드 경로만·원문 0·`--out` 없음)하고 `--redact-free-text`는 digest 없는 표지로 치환한다."""
    repo = gh.repo(af_bin, tmp_path)
    run = _rework_run(af_bin, repo, 1)
    directory = _run_dir(run)
    (directory / "notes.txt").write_text(TOP_CANARY + "\n")
    outside = tmp_path / "outside.txt"
    outside.write_text(OUTSIDE_CANARY + "\n")
    (directory / "render" / "leak.md").symlink_to(outside)
    (directory / "verify").mkdir(exist_ok=True, mode=0o700)
    (directory / "verify" / "linked").symlink_to(tmp_path, target_is_directory=True)
    _, leaky = _review_copy(run, f"must-fix: rotate it\n{FILE_SECRET}\n\nverdict: request-changes\n")
    out = _out(tmp_path, "clean.tar")
    _ok(run, out)
    data = _all_bytes(out)
    for needle in (gh.SECRET, TOP_CANARY.encode(), OUTSIDE_CANARY.encode(), FILE_SECRET.encode(), b"sk-ant-api03"):
        assert needle not in data, needle
    members = _members(out)
    assert not {"secret", "notes.txt", "ledger.lock", "ledger.lock.anchor"} & set(members)
    omitted = {o["path"]: o for o in _manifest(out)["omitted"]}
    assert omitted["render/leak.md"]["reason"] == "symlink"
    assert omitted["verify/linked"]["reason"] == "symlink"
    assert omitted[leaky]["reason"] == "secret_shaped" and "sha256" not in omitted[leaky]
    assert "notes.txt" not in json.dumps(_manifest(out))
    # A secret-shaped ledger field (written past the writer) refuses the default export.
    failing = lf.evidence_verify(lf.SHA_B, "fail")
    failing["payload"]["reason"] = SECRET_TEXT
    run.add(failing)
    seq = run.records()[-1]["seq"]
    refused_out = _out(tmp_path, "refused.tar")
    refused = _export(run, refused_out)
    assert refused.returncode == 2 and refused.stdout == ""
    assert "secret_shaped" in refused.stderr and "payload.reason" in refused.stderr and f"line {seq}" in refused.stderr
    assert "hunter2" not in refused.stderr and not refused_out.exists()
    assert not list(refused_out.parent.glob(".*")), "no temporary file is left"
    redacted = _out(tmp_path, "redacted.tar")
    _ok(run, redacted, "--redact-free-text")
    data = _all_bytes(redacted)
    for needle in (b"hunter2", gh.SECRET, TOP_CANARY.encode(), OUTSIDE_CANARY.encode(), FILE_SECRET.encode()):
        assert needle not in data, needle
    exported = [json.loads(line) for line in _members(redacted)["ledger.jsonl"].splitlines()]
    assert exported[seq - 1]["payload"]["reason"] == "<redacted:secret_shaped>"


# --- redaction completeness against the FREE_STRING_FIELDS registry ----------------------------

def _canary(struct: str, field: str) -> str:
    return f"cnry-{struct}-{field}-{_sha(f'{struct}.{field}'.encode())[:8]}"


def _free_text_records() -> tuple[list[dict], dict[tuple[str, str], list[tuple[int, str]]]]:
    """Records covering every registered field, and where each canary sits: ``(record index, JSON pointer)``."""
    c = _canary
    stacks = [lf.stack("default", "."), lf.stack(c("StackPin", "id"), c("StackPin", "root"),
                                                 depends_on=[c("StackPin", "depends_on")])]
    stacks[1]["profile"] = c("StackPin", "profile")
    stacks[1]["provision_root"] = c("StackPin", "provision_root")
    bundle = lf.bundle_pinned(stacks)
    bundle["payload"]["profile"]["policy"]["require_gates_reason"] = c("ProfilePolicy", "require_gates_reason")
    item = {"spec_id": c("SpecItem", "spec_id"), "requirement": c("SpecItem", "requirement"),
            "verifier": {"kind": "test", "target": c("Verifier", "target")}}
    baselined = lf.spec_baselined([item])
    baselined["payload"]["assumptions"] = [{"id": c("SpecAssumption", "id"), "text": c("SpecAssumption", "text"),
                                            "source": c("SpecAssumption", "source")}]
    baselined["payload"]["decision_sources"] = [c("SpecBaselined", "decision_sources")]
    delta = {"kind": "modified", "spec_id": c("SpecDeltaItem", "spec_id"),
             "requirement_before": c("SpecDeltaItem", "requirement_before"),
             "requirement_after": c("SpecDeltaItem", "requirement_after"),
             "verifier": {"kind": "test", "target": c("Verifier", "target")}}
    observed = lf.rec("spec.observed", {"observation_seq": 1, "artifact_digest": lf.DIGEST,
                                        "delta_digest": lf.DIGEST, "items": [delta], "secret_shaped": False})
    confirmed = lf.rec("spec.delta_confirmed", {"rev": 2, "supersedes_rev": 1, "items": [delta],
                                                "delta_digest": lf.DIGEST, "artifact_digest": lf.DIGEST,
                                                "authorized_by": lf.AUTHORIZED, "recorded_by": lf.RECORDED},
                       who=lf.actor("agent", host="claude", session_id="sess-1"))
    rejected = lf.rec("plan.rejected", {"reason": "schema_invalid", "errors": [
        {"path": c("SchemaError", "path"), "expected": c("SchemaError", "expected"), "got": c("SchemaError", "got")}]})
    command = lf.evidence_command(["make", c("EvidenceCommand", "argv")], 0)
    verify = lf.evidence_verify(lf.SHA_B, "fail")
    verify["payload"]["reason"] = c("EvidenceVerify", "reason")
    handoff = lf.rec("handoff.written", {"path": ".agent-flow-scratch/handoff.json", "sha256": lf.DIGEST,
                                         "checkpoint_seq": 1, "final": False, "valid": False,
                                         "reason": c("HandoffWritten", "reason")})
    opened = lf.rec("decision.opened", {"id": c("DecisionOpened", "id"), "question": c("DecisionOpened", "question"),
                                        "options": [c("DecisionOpened", "options")], "blocking": True,
                                        "handoff_seq": 11})
    answered = lf.rec("approval.user_decision", {"decision_id": "D1", "opened_seq": 12, "option": None,
                                                 "text": c("ApprovalUserDecision", "text"),
                                                 "authorized_by": lf.AUTHORIZED, "recorded_by": lf.RECORDED},
                      who=lf.actor("agent", host="claude", session_id="sess-1"))
    # Proposal work-type-router §3.4: the agent's route reason (a real run has it right after run.created; the
    # position does not matter to the redaction, so it is appended to keep the indices above).
    routed = lf.rec("route.recorded", {"schema": 1, "choice": "core-stage1@1", "considered": ["core-stage1@1"],
                                       "reason": c("RouteRecorded", "reason"), "supersedes": None})
    records = [lf.run_created(), lf.policy_pinned(), bundle, lf.node_entered("i1", "spec", "spec"), baselined,
               observed, confirmed, rejected, command, verify, handoff, opened, answered, routed]
    where = {
        ("StackPin", "id"): [(2, "/payload/profile/stacks/1/id")],
        ("StackPin", "root"): [(2, "/payload/profile/stacks/1/root")],
        ("StackPin", "profile"): [(2, "/payload/profile/stacks/1/profile")],
        ("StackPin", "provision_root"): [(2, "/payload/profile/stacks/1/provision_root")],
        ("StackPin", "depends_on"): [(2, "/payload/profile/stacks/1/depends_on/0")],
        ("ProfilePolicy", "require_gates_reason"): [(2, "/payload/profile/policy/require_gates_reason")],
        ("SpecItem", "spec_id"): [(4, "/payload/items/0/spec_id")],
        ("SpecItem", "requirement"): [(4, "/payload/items/0/requirement")],
        ("Verifier", "target"): [(4, "/payload/items/0/verifier/target"), (5, "/payload/items/0/verifier/target"),
                                 (6, "/payload/items/0/verifier/target")],
        ("SpecAssumption", "id"): [(4, "/payload/assumptions/0/id")],
        ("SpecAssumption", "text"): [(4, "/payload/assumptions/0/text")],
        ("SpecAssumption", "source"): [(4, "/payload/assumptions/0/source")],
        ("SpecBaselined", "decision_sources"): [(4, "/payload/decision_sources/0")],
        ("SpecDeltaItem", "spec_id"): [(5, "/payload/items/0/spec_id"), (6, "/payload/items/0/spec_id")],
        ("SpecDeltaItem", "requirement_before"): [(5, "/payload/items/0/requirement_before"),
                                                  (6, "/payload/items/0/requirement_before")],
        ("SpecDeltaItem", "requirement_after"): [(5, "/payload/items/0/requirement_after"),
                                                 (6, "/payload/items/0/requirement_after")],
        ("SchemaError", "path"): [(7, "/payload/errors/0/path")],
        ("SchemaError", "expected"): [(7, "/payload/errors/0/expected")],
        ("SchemaError", "got"): [(7, "/payload/errors/0/got")],
        ("EvidenceCommand", "argv"): [(8, "/payload/argv/1")],
        ("EvidenceVerify", "reason"): [(9, "/payload/reason")],
        ("HandoffWritten", "reason"): [(10, "/payload/reason")],
        ("DecisionOpened", "id"): [(11, "/payload/id")],
        ("DecisionOpened", "question"): [(11, "/payload/question")],
        ("DecisionOpened", "options"): [(11, "/payload/options/0")],
        ("ApprovalUserDecision", "text"): [(12, "/payload/text")],
        ("RouteRecorded", "reason"): [(13, "/payload/reason")],
    }
    return records, where


def _pointer(obj, pointer: str):
    for part in pointer.strip("/").split("/"):
        obj = obj[int(part)] if isinstance(obj, list) else obj[part]
    return obj


def _shape(obj):
    """The record with every string value blanked: keys, nesting and array lengths only."""
    if isinstance(obj, dict):
        return {k: _shape(v) for k, v in obj.items()}
    if isinstance(obj, list):
        return [_shape(v) for v in obj]
    return "" if isinstance(obj, str) else obj


def test_redact_free_text_replaces_every_registered_free_string_field(af_bin: Path, tmp_path: Path, run_af):
    """원장 해당 없음 — 설계 §5·§13(d)·§32.x `feat/1b-export` `--redact-free-text`(G-P22): 레지스트리(`FREE_STRING_FIELDS`, `af boundary --dump-constants`의 `free_string_fields`)의 모든 필드가 fixture에 있고(새 필드는 fixture가 덮기 전까지 RED) 그 값은 전부 `<redacted:free_text:sha256:<원문 sha256>>`로 치환된다 — 원문은 아카이브 어디에도 없고, 구조·`seq`·`hash`는 보존되며, chain 검증 통과를 표시하지 않고(`redacted: true`·`chain_verified: false`·원본 `chain_root`), ledger 밖 자유 문자열 파일은 digest만 남긴다; 같은 run → 같은 바이트."""
    registry = {tuple(x) for x in json.loads(run_af("boundary", "--dump-constants").stdout)["free_string_fields"]}
    records, where = _free_text_records()
    assert set(where) == registry, f"cover these registry fields in the fixture: {sorted(registry ^ set(where))}"
    repo = gh.repo(af_bin, tmp_path)
    run = gh.Run(af_bin, repo, 1, records)
    directory = _run_dir(run)
    for sub, name in (("plan", "1.json"), ("handoff", f"{lf.DIGEST}.json"), ("render", "i3-1.md"),
                      ("review", "9.txt"), ("verify", "10.json")):
        (directory / sub).mkdir(exist_ok=True, mode=0o700)
        (directory / sub / name).write_text(json.dumps({"text": _canary("File", sub)}) + "\n")
    plain = _out(tmp_path, "plain.tar")
    _ok(run, plain)
    plain_bytes = plain.read_bytes()
    canaries = {_canary(s, f) for s, f in registry}
    assert all(c.encode() in plain_bytes for c in canaries), "the default export carries the free text"
    assert _manifest(plain)["ledger"]["state"] == "valid"
    out = _out(tmp_path, "redacted.tar")
    report = _ok(run, out, "--redact-free-text")
    assert report["redacted"] is True and report["replayable"] is False
    data = out.read_bytes()
    for canary in canaries | {_canary("File", s) for s in ("plan", "handoff", "render", "review", "verify")}:
        assert canary.encode() not in data, canary
    again = _out(tmp_path, "redacted-again.tar")
    _ok(run, again, "--redact-free-text")
    assert again.read_bytes() == data
    members = _members(out)
    exported = [json.loads(line) for line in members["ledger.jsonl"].splitlines()]
    original = run.records()
    assert len(exported) == len(original)
    for field, places in where.items():
        canary = _canary(*field)
        for index, pointer in places:
            assert _pointer(exported[index], pointer) == f"<redacted:free_text:sha256:{_sha(canary.encode())}>", (
                field, pointer)
    for before, after in zip(original, exported):
        assert _shape(before) == _shape(after)
        assert (before["seq"], before["prev_hash"], before["hash"]) == (after["seq"], after["prev_hash"], after["hash"])
    manifest = json.loads(members["manifest.json"])
    assert manifest["mode"]["redact_free_text"] is True
    assert manifest["redacted"] is True and manifest["chain_verified"] is False
    assert manifest["chain_root"] == original[-1]["hash"]
    # argv is one registered field: every element is replaced (`make` too); so is every
    # declared string of the first (non-canary) stack pin.
    assert _pointer(exported[8], "/payload/argv/0") == f"<redacted:free_text:sha256:{_sha(b'make')}>"
    first = exported[2]["payload"]["profile"]["stacks"][0]
    assert all(first[k].startswith("<redacted:free_text:sha256:") for k in ("id", "profile", "root", "provision_root"))
    assert manifest["redactions"]["free_text"] == sum(len(p) for p in where.values()) + 1 + 4
    assert manifest["replay"]["replayable"] is False and "replay.json" not in members
    omitted = {o["path"]: o for o in manifest["omitted"]}
    for sub, name in (("plan", "1.json"), ("handoff", f"{lf.DIGEST}.json"), ("render", "i3-1.md"),
                      ("review", "9.txt"), ("verify", "10.json")):
        path = f"{sub}/{name}"
        assert path not in members
        raw = (directory / sub / name).read_bytes()
        assert (omitted[path]["reason"], omitted[path]["sha256"], omitted[path]["bytes"]) == (
            "free_text", _sha(raw), len(raw))
    assert members["bundle/composition.yaml"] == (directory / "bundle" / "composition.yaml").read_bytes()


def test_support_export_adds_the_environment_and_lists_what_it_cannot_carry(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §32.x `feat/1b-export` `--support`(G-P18): 자유 문자열 redaction을 강제하고, `support/environment.json`(uname — nodename 없음·Landlock ABI·kit 버전·verify env allowlist 이름·`provider.error` seq)과 경로 없는 `support/kit.json` 투영을 더하며, 이 kit가 싣지 못하는 항목을 `missing[]`에 이유와 함께 적고, 판정 replay와 LLM 행동 재현을 구분 표시한다."""
    repo = gh.repo(af_bin, tmp_path)
    run = _rework_run(af_bin, repo, 1)
    run.add(lf.provider_error("call-1"))
    error_seq = run.records()[-1]["seq"]
    directory = _run_dir(run)
    (directory / "verify").mkdir(exist_ok=True, mode=0o700)
    (directory / "verify" / "6.json").write_text(json.dumps({"env_keys": ["PATH", "HOME"], "result": "green"}))
    out = _out(tmp_path, "support.tar")
    report = _ok(run, out, "--support")
    members = _members(out)
    manifest = json.loads(members["manifest.json"])
    assert manifest["mode"] == {"redact_identity": True, "redact_free_text": True, "support": True}
    assert report["replayable"] is False and manifest["replay"]["llm_reproducible"] is False
    assert len(manifest["replay"]["decisions_sha256"]) == 64
    assert "replay.json" not in members and "verify/6.json" not in members
    env = json.loads(members["support/environment.json"])
    uname = os.uname()
    assert env["os"] == {"sysname": uname.sysname, "release": uname.release, "machine": uname.machine}
    assert "nodename" not in json.dumps(env)
    assert env["kit_version"] == ih.run(af_bin, "--version", cwd=tmp_path, home=tmp_path).stdout.split()[1]
    assert env["env_allowlist"] == ["HOME", "PATH"]
    assert env["provider_errors"] == [error_seq]
    assert "landlock_abi" in env
    kit = json.loads(members["support/kit.json"])
    assert kit["kit"]["version"] == env["kit_version"]
    assert kit["host_registrations"] == ih.kit_json(repo)["host_registrations"]
    assert kit["toolchain"]["git"] == {k: ih.kit_json(repo)["toolchain"]["git"][k] for k in ("version", "sha256")}
    text = members["support/kit.json"].decode() + members["support/environment.json"].decode()
    for local in (str(repo), str(tmp_path), os.path.realpath(tmp_path), "/usr/bin"):
        assert local not in text, local
    missing = {m["item"]: m["reason"] for m in manifest["missing"]}
    assert set(missing) >= {"doctor", "fsck", "spool", "transcripts", "integration_diff"}
    assert all(missing.values())
    again = _out(tmp_path, "support-again.tar")
    _ok(run, again, "--support")
    assert again.read_bytes() == out.read_bytes()


@pytest.mark.parametrize("scope", ["run", "runs"])
def test_export_refuses_a_replaced_runtime_path_without_following_it(af_bin: Path, tmp_path: Path, scope: str):
    """원장 해당 없음 — 설계 §32.x `fix/1a-runtime-replaced-symlink`·`feat/1b-export` runtime root 경계(G44): run 경로 구성요소가 symlink면 export는 따라가지 않고 rc 2 `runtime_replaced`(`af abort --run`)이며 `--out`·링크 대상은 그대로다."""
    repo = gh.repo(af_bin, tmp_path)
    run = gh.Run(af_bin, repo, 1, gh.at_work())
    runs = repo / ".git" / "agent-flow" / "runs"
    moved = tmp_path / "moved"
    if scope == "run":
        shutil.move(str(runs / run.run), moved)
        (runs / run.run).symlink_to(moved, target_is_directory=True)
    else:
        shutil.move(str(runs), moved)
        runs.symlink_to(moved, target_is_directory=True)
    before = ih.tree_state(moved)
    out = _out(tmp_path, "x.tar")
    result = _export(run, out)
    assert result.returncode == 2 and result.stdout == "", result.stderr
    assert "runtime_replaced" in result.stderr and f"af abort --run {run.run}" in result.stderr
    assert not out.exists() and ih.tree_state(moved) == before


def test_export_refuses_an_existing_or_protected_out_path(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §32.x `feat/1b-export` 거부·INV-3: 있는 `--out`(덮어쓰기 0)·없는 부모·git common dir·leader `.agent-flow/`·활성 run의 leader working tree는 rc 2, 쓰기 0; 끝난 run은 leader 안에도 쓴다; 사용법 오류·없는 run도 rc 2."""
    repo = gh.repo(af_bin, tmp_path)
    run = gh.Run(af_bin, repo, 1, gh.at_work())
    existing = _out(tmp_path, "existing.tar")
    existing.write_bytes(b"keep")
    leader_before = ih.tree_state(repo, skip=(".git",))
    for out in (existing, tmp_path / "no-such-dir" / "x.tar", repo / ".git" / "x.tar",
                repo / ".agent-flow" / "x.tar", repo / "x.tar"):
        result = _export(run, out)
        assert result.returncode == 2 and result.stdout == "", (out, result.stderr)
    assert existing.read_bytes() == b"keep"
    assert ih.tree_state(repo, skip=(".git",)) == leader_before
    assert not (repo / ".git" / "x.tar").exists()
    for args in (["export"], ["export", "--run", run.run], ["export", "--out", str(_out(tmp_path, "y.tar"))],
                 ["export", "--run", "nope", "--out", str(_out(tmp_path, "y.tar"))],
                 ["export", "--run", run.run, "--out", str(_out(tmp_path, "y.tar")), "--bogus"]):
        result = gh.af(af_bin, repo, *args)
        assert result.returncode == 2 and result.stdout == "", args
    missing = gh.af(af_bin, repo, "export", "--run", lf.run_id(99), "--out", str(_out(tmp_path, "y.tar")))
    assert missing.returncode == 2 and not _out(tmp_path, "y.tar").exists()
    run.add(lf.rec("run.done", {"sha": lf.SHA_B}))
    done = _ok(run, repo / "x.tar")
    assert _manifest(repo / "x.tar")["ledger"]["ended"] is True and done["run"] == run.run


def test_a_corrupt_ledger_is_exported_with_its_seal_fields_and_is_not_replayable(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §5(손상은 빈 상태가 아니다)·§32.x `feat/1b-export`: 손상 ledger도 원본 바이트로 내보내고 manifest가 `state: corrupt`·유효 prefix 수·`chain_root`(마지막 유효 hash)·`error_line`을 적으며 `replayable: false`(`af replay --export` rc 2); redaction 모드는 JSON이 아닌 줄을 버리고 줄 번호만 남긴다."""
    repo = gh.repo(af_bin, tmp_path)
    run = gh.Run(af_bin, repo, 1, gh.at_work())
    ledger = _run_dir(run) / "ledger.jsonl"
    records = run.records()
    original = ledger.read_bytes() + b"{not json\n"
    ledger.write_bytes(original)
    out = _out(tmp_path, "corrupt.tar")
    report = _ok(run, out)
    members = _members(out)
    assert members["ledger.jsonl"] == original
    manifest = json.loads(members["manifest.json"])
    assert manifest["ledger"]["state"] == "corrupt" and manifest["ledger"]["records"] == len(records)
    assert manifest["ledger"]["error_line"] == len(records) + 1
    assert manifest["chain_root"] == records[-1]["hash"] and manifest["chain_verified"] is False
    assert manifest["replay"]["replayable"] is False and report["replayable"] is False
    refused = gh.af(af_bin, repo, "replay", "--export", str(out))
    assert refused.returncode == 2 and json.loads(refused.stdout)["verdict"] == "unverifiable"
    redacted = _out(tmp_path, "corrupt-redacted.tar")
    _ok(run, redacted, "--redact-free-text")
    rmembers = _members(redacted)
    assert b"{not json" not in redacted.read_bytes()
    assert json.loads(rmembers["manifest.json"])["ledger"]["dropped_lines"] == [len(records) + 1]
    assert len(rmembers["ledger.jsonl"].splitlines()) == len(records)


def test_an_active_run_exports_without_writing_the_run(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §6(`export` 쓰기 없음)·INV-3·§32.x `feat/1b-export`: 활성 run의 export는 run 디렉터리·leader·runtime root에 아무것도 쓰지 않고(lock 이름 복구도 하지 않음) `ledger.ended: false`를 표시한다."""
    repo = gh.repo(af_bin, tmp_path)
    run = gh.Run(af_bin, repo, 1, gh.at_work())
    agent_flow = repo / ".git" / "agent-flow"
    before = ih.tree_state(agent_flow)
    leader = ih.tree_state(repo, skip=(".git",))
    out = _out(tmp_path, "active.tar")
    _ok(run, out)
    assert ih.tree_state(agent_flow) == before and ih.tree_state(repo, skip=(".git",)) == leader
    assert not (_run_dir(run) / "ledger.lock").exists()
    assert _manifest(out)["ledger"]["ended"] is False
