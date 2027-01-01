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


def test_export_omits_json_companions_whose_escaped_secret_survives_a_lone_surrogate(af_bin: Path, tmp_path: Path):
    """원장 #381 — 비해당 유지 — 설계 §13(d)·§32.x `feat/1b-export` 비밀 검사(스킬 동반 파일, `bundle/skills/…`): JSON 이스케이프로만 적힌 토큰(`\\u0067hp_…`)은 같은 파일에 외톨이 surrogate(`\\ud800`)가 있어도 — `.jsonl`의 한 줄이든 여러 줄 `.json`의 다른 줄이든 — 아카이브에 실리지 않고 `manifest.omitted`에 `secret_shaped`로 남으며, 문법이 깨진 JSON도 이스케이프를 풀어 같은 검사를 받는다. 기존 `bundle/skills/<name>/` 직접 기록 방식(비밀 기록 fixture와 동일)이다."""
    repo = gh.repo(af_bin, tmp_path)
    run = _rework_run(af_bin, repo, 1)
    skill = _run_dir(run) / "bundle" / "skills" / "companion"
    skill.mkdir(parents=True, exist_ok=True, mode=0o700)
    token = "ghp_" + "A" * 36  # synthetic canary
    escaped = "\\u0067hp_" + "A" * 36  # decodes to `token`
    files = {
        "line.jsonl": '{"note": "\\ud800", "k": "' + escaped + '"}\n',
        "pretty.json": '{\n  "lone": "\\ud800",\n  "k": "' + escaped + '"\n}\n',
        "broken.json": '{"lone": "\\ud800", "k": "' + escaped + '"',
        "clean.json": '{"lone": "\\ud800", "k": "harmless"}\n',
    }
    for name, text in files.items():
        (skill / name).write_text(text)
    out = _out(tmp_path, "companions.tar")
    _ok(run, out)
    data = _all_bytes(out)
    for needle in (token.encode(), escaped.encode(), b"\\u0067hp_"):
        assert needle not in data, needle
    members = _members(out)
    omitted = {o["path"]: o for o in _manifest(out)["omitted"]}
    for name in ("line.jsonl", "pretty.json", "broken.json"):
        path = f"bundle/skills/companion/{name}"
        assert path not in members, path
        assert omitted[path]["reason"] == "secret_shaped" and "sha256" not in omitted[path], path
    assert "bundle/skills/companion/clean.json" in members


# Synthetic canary pieces: `ghp_` + 36 `A`s, written with an escape for its first letter.
CANARY = "ghp_" + "A" * 36
ESC_U = "\\u0067hp_" + "A" * 36  # \u0067 == g
ESC_X = "\\x67hp_" + "A" * 36  # \x67 == g


def _companions(run: gh.Run, files: dict[str, str], tmp_path: Path, name: str = "companions.tar"):
    """Write ``files`` under the run's ``bundle/skills/companion/`` and export; returns (archive bytes, members, omitted by path)."""
    skill = _run_dir(run) / "bundle" / "skills" / "companion"
    skill.mkdir(parents=True, exist_ok=True, mode=0o700)
    for rel, text in files.items():
        (skill / rel).write_text(text)
    out = _out(tmp_path, name)
    _ok(run, out)
    omitted = {o["path"]: o for o in _manifest(out)["omitted"]}
    return _all_bytes(out), _members(out), omitted


def _assert_omitted(members: dict, omitted: dict, names, prefix: str = "bundle/skills/companion/") -> None:
    leaked = [n for n in names if prefix + n in members]
    wrong = [n for n in names if omitted.get(prefix + n, {}).get("reason") != "secret_shaped"
             or "sha256" in omitted[prefix + n]]
    assert not leaked, f"exported although secret-shaped: {leaked}"
    assert not wrong, f"not listed as omitted secret_shaped: {wrong}"


def test_export_omits_json_companions_whose_escaped_secret_hides_behind_key_collisions(af_bin: Path, tmp_path: Path):
    """원장 #381 — 비해당 유지 — 설계 §13(d): 파싱 결과에 의존하지 않는다 — 수선된 외톨이 surrogate 키 둘(`\\ud800`·`\\ud801`, 둘 다 U+FFFD)이나 중복 키 때문에 파서가 이스케이프로 적힌 값을 버려도(`{"\\ud800":"<토큰>","\\ud801":"ok"}`) 원문 이스케이프를 푼 검사가 파일을 `secret_shaped`로 제외한다(Codex 반례)."""
    repo = gh.repo(af_bin, tmp_path)
    run = _rework_run(af_bin, repo, 1)
    files = {
        "collide.json": '{"\\ud800": "' + ESC_U + '", "\\ud801": "ok"}\n',
        "dup.json": '{"a": "' + ESC_U + '", "a": "ok"}\n',
        "collide.jsonl": '{"\\ud800": "' + ESC_U + '", "\\ud801": "ok"}\n',
    }
    data, members, omitted = _companions(run, files, tmp_path)
    for needle in (CANARY.encode(), ESC_U.encode(), b"\\u0067hp_"):
        assert needle not in data, needle
    _assert_omitted(members, omitted, files)


def test_export_omits_companions_of_any_format_whose_token_hides_behind_an_escape(af_bin: Path, tmp_path: Path):
    """원장 #381 — 비해당 유지 — 설계 §13(d): 확장자와 무관하게(YAML·TOML·JS·JSONC·JSON5·대문자 `.JSON`) `\\uXXXX`·`\\xHH`로 적은 토큰은 이스케이프를 푼 텍스트 검사로 `secret_shaped` 제외된다."""
    repo = gh.repo(af_bin, tmp_path)
    run = _rework_run(af_bin, repo, 1)
    files = {
        "u.yaml": f'key: "{ESC_U}"\n',
        "x.yaml": f'key: "{ESC_X}"\n',
        "u.toml": f'key = "{ESC_U}"\n',
        "u.js": f"const k = '{ESC_U}';\n",
        "x.ts": f"const k = '{ESC_X}';\n",
        "UPPER.JSON": '{"k": "' + ESC_U + '"}\n',
        "c.jsonc": '// note\n{"k": "' + ESC_U + '"}\n',
        "five.json5": "{k: '" + ESC_U + "'}\n",
        "pair.yaml": 'key: "\\ud83d\\ude00 ' + ESC_U + '"\n',
    }
    data, members, omitted = _companions(run, files, tmp_path)
    for needle in (CANARY.encode(), ESC_U.encode(), ESC_X.encode()):
        assert needle not in data, needle
    _assert_omitted(members, omitted, files)


def test_export_omits_companions_whose_multi_word_secret_spans_lines(af_bin: Path, tmp_path: Path):
    """원장 #381 — 비해당 유지 — 설계 §13(d): `Authorization: Bearer` 뒤 줄에 값이 오는 파일은 줄 단위 검사로는 값이 단독 줄이라 통과하지만, 줄 나눔 없는 전체 텍스트(원문, 그리고 이스케이프 `\\n`을 푼 텍스트) 검사가 `secret_shaped`로 제외한다."""
    repo = gh.repo(af_bin, tmp_path)
    run = _rework_run(af_bin, repo, 1)
    value = "Q9v3LmW2pR7xTz5KaB8c"  # synthetic, credential-like, no known prefix
    files = {
        "multi.md": f"curl -H Authorization: Bearer\n{value}\n",
        "escaped.json": '{"cmd": "Authorization: Bearer\\n' + value + '"}\n',
        "wrapped.yaml": f'cmd: "Authorization: \\u0042earer\\n{value}"\n',
    }
    data, members, omitted = _companions(run, files, tmp_path)
    assert value.encode() not in data
    _assert_omitted(members, omitted, files)


def test_export_keeps_companions_with_harmless_escapes(af_bin: Path, tmp_path: Path):
    """원장 #381 — 비해당 유지 — 설계 §13(d) 거짓 양성 대조: 비밀이 아닌 이스케이프(`caf\\u00e9`, `line\\nbreak`, `\\x41`)만 가진 동반 파일은 그대로 실린다."""
    repo = gh.repo(af_bin, tmp_path)
    run = _rework_run(af_bin, repo, 1)
    files = {
        "ok.json": '{"name": "caf\\u00e9", "text": "line\\nbreak", "lone": "\\ud800"}\n',
        "ok.yaml": 'name: "caf\\u00e9 \\x41"\ntext: "line\\nbreak"\n',
        "ok.js": "const s = 'caf\\u00e9\\nline';\n",
    }
    _, members, omitted = _companions(run, files, tmp_path)
    for name, text in files.items():
        assert members.get(f"bundle/skills/companion/{name}") == text.encode(), (name, omitted)


BEARER = "Bearer Q9v3LmW2pR7xTz5KaB8c"  # synthetic, credential-like value behind a header word
BEARER_VALUE = "Q9v3LmW2pR7xTz5KaB8c"


def test_export_omits_json_companions_whose_context_secret_hides_behind_key_collisions(af_bin: Path, tmp_path: Path):
    """원장 #381 — 비해당 유지 — 설계 §13(d): 문맥형 비밀(`Bearer <값>`)도 파서가 키 충돌로 버리면 안 된다 — `{"\\ud800":"Bearer …","\\ud801":"ok"}`(수선된 두 키가 모두 U+FFFD)와 일반 중복 키 `{"a":"Bearer …","a":"ok"}`; 이 파일에서 `Bearer`는 JSON 구두점에 붙은 낱말이라 원문·이스케이프 해제 전체 텍스트 검사가 못 보지만, 문자열 리터럴 단위 검사와 중복 키 검사가 제외한다(Codex cx-exp2 반례)."""
    repo = gh.repo(af_bin, tmp_path)
    run = _rework_run(af_bin, repo, 1)
    files = {
        "collide.json": '{"\\ud800":"' + BEARER + '","\\ud801":"ok"}\n',
        "dup.json": '{"a":"' + BEARER + '","a":"ok"}\n',
        "collide.jsonl": '{"\\ud800":"' + BEARER + '","\\ud801":"ok"}\n',
        "dup.jsonl": '{"a":"' + BEARER + '","a":"ok"}\n',
    }
    data, members, omitted = _companions(run, files, tmp_path)
    assert BEARER_VALUE.encode() not in data
    _assert_omitted(members, omitted, files)


def test_export_omits_json_like_companions_whose_context_secret_a_parser_never_sees(af_bin: Path, tmp_path: Path):
    """원장 #381 — 비해당 유지 — 설계 §13(d): 문자열 리터럴 단위 검사 — 파싱되지 않는 JSON류(`.jsonc` 주석·`.json5` 홑따옴표 값·후행 쉼표로 깨진 `.json`·대문자 확장자)의 `"Bearer <값>"` 리터럴은 전체 텍스트에서는 `{"k":"Bearer`처럼 구두점에 붙어 단독 낱말이 아니지만, 리터럴을 따로 풀어 검사하면 `secret_shaped`다."""
    repo = gh.repo(af_bin, tmp_path)
    run = _rework_run(af_bin, repo, 1)
    files = {
        "c.jsonc": '// note\n{"k":"' + BEARER + '"}\n',
        "five.json5": "{k: 'x', \"h\":\"" + BEARER + "\"}\n",
        "broken.json": '{"k":"' + BEARER + '",}\n',
        "UPPER.JSONC": '{"k":"' + BEARER + '"}\n',
        "esc.jsonc": '{"k":"\\u0042earer ' + BEARER_VALUE + '"}\n',
    }
    data, members, omitted = _companions(run, files, tmp_path)
    assert BEARER_VALUE.encode() not in data
    _assert_omitted(members, omitted, files)


def test_export_omits_jsonc_json5_companions_whose_secret_literal_follows_a_stray_quote(af_bin: Path, tmp_path: Path):
    """원장 #381 — 비해당 유지 — 설계 §13(d): `.jsonc`·`.json5`는 주석(`//`, `/* */`)과 홑따옴표 문자열을 아는 어휘 검사로 본다 — 주석이나 홑따옴표 문자열 안의 `"`는 경계가 아니다. 이전 검사는 그 `"`를 다른 따옴표와 짝지어 `"Bearer <값>"` 리터럴을 단독으로 보지 못했고(전체 텍스트에서는 `{"k":"Bearer`처럼 구두점에 붙는다), 홑따옴표 값 `'Bearer <값>'`도 놓쳤다(Codex cx-exp3 반례). 닫히지 않은 블록 주석·문자열은 상태가 모호하므로 fail-closed로 제외한다."""
    repo = gh.repo(af_bin, tmp_path)
    run = _rework_run(af_bin, repo, 1)
    obj = '{"k":"' + BEARER + '"}\n'
    files = {
        "line.jsonc": '// "\n' + obj,
        "LINE.JSONC": '// "\n' + obj,
        "block.jsonc": '/* " */\n' + obj,
        "pair.jsonc": '// "\n' + obj.rstrip("\n") + ' // "\n',
        "blockpair.jsonc": '/* " */\n' + obj.rstrip("\n") + ' /* " */\n',
        "note.json5": "{note:'\"',k:\"" + BEARER + "\"}\n",
        "single.json5": "{k:'" + BEARER + "'}\n",
        "inline.jsonc": '{"k":1} /*' + BEARER + '*/\n',
        "open_block.jsonc": '/* "\n' + obj,
        "open_string.json5": "{k:'" + BEARER,
    }
    data, members, omitted = _companions(run, files, tmp_path)
    assert BEARER_VALUE.encode() not in data
    _assert_omitted(members, omitted, files)


def test_export_keeps_jsonc_json5_companions_with_quotes_inside_comments_and_strings(af_bin: Path, tmp_path: Path):
    """원장 #381 — 비해당 유지 — 설계 §13(d) 거짓 양성 대조: 주석·홑따옴표 문자열 안의 `"`, 문자열 안의 `//`·`/*`처럼 무해한 `.jsonc`·`.json5`는 그대로 실린다."""
    repo = gh.repo(af_bin, tmp_path)
    run = _rework_run(af_bin, repo, 1)
    files = {
        "ok.jsonc": '// say "hi"\n/* it\'s " */\n{"a": "x" /* " */, "b": "y"} // "\n',
        "ok.json5": "{note:'\"', k:\"ok\", 'q':'it\\'s'}\n",
        "strings.jsonc": '{"a": "//not a comment", "b": "/* nor this"}\n',
    }
    _, members, omitted = _companions(run, files, tmp_path)
    for name, text in files.items():
        assert members.get(f"bundle/skills/companion/{name}") == text.encode(), (name, omitted)


def test_export_omits_json_and_jsonl_companions_with_comments_whose_secret_literal_follows_a_stray_quote(af_bin: Path, tmp_path: Path):
    """원장 #381 — 비해당 유지 — 설계 §13(d): `.json`·`.jsonl`에 주석이 있으면 유효한 JSON이 아니라 문서·줄 파싱이 모두 실패하므로 파서 쪽 검사가 돌지 않고, 큰따옴표만 보는 검사는 주석 속 `"`에 어긋난다. 그래서 `.json`·`.jsonl`도 주석·홑따옴표를 아는 어휘 검사를 함께 돌려 어느 쪽이든 비밀 모양 조각을 찾으면 제외한다(Codex cx-exp4 반례: 앞 줄 `// "`와 뒤 `// "`가 짝지어 둘째 줄 파싱 폴백까지 실패)."""
    repo = gh.repo(af_bin, tmp_path)
    run = _rework_run(af_bin, repo, 1)
    obj = '{"k":"' + BEARER + '"}'
    files = {
        "leak.json": '// "\n' + obj + ' // "\n',
        "LEAK.JSON": '// "\n' + obj + ' // "\n',
        "leak.jsonl": '// "\n' + obj + ' // "\n',
        "LEAK.JSONL": '// "\n' + obj + ' // "\n',
        "nonl.json": '// "\n' + obj + ' // "',
        "block.json": '/* " */\n' + obj + ' /* " */\n',
        "block.jsonl": '/* " */\n' + obj + ' /* " */\n',
        "single.json": "{k:'" + BEARER + "'}\n",
        "single.jsonl": "{k:'" + BEARER + "'}\n",
        "inline.json": '{"k":1} /*' + BEARER + '*/\n',
        "note.jsonl": "{note:'\"',k:\"" + BEARER + "\"}\n",
    }
    data, members, omitted = _companions(run, files, tmp_path)
    assert BEARER_VALUE.encode() not in data
    _assert_omitted(members, omitted, files)


def test_export_omits_json_family_companions_with_json_fragments_in_comment_bodies_and_backtick_strings(af_bin: Path, tmp_path: Path):
    """원장 #381 — 비해당 유지 — 설계 §13(d): 주석 본문 속 JSON 조각(`// {"k":"Bearer <값>"}`, `/* "{"k":"Bearer <값>"}" */`)과 백틱 문자열(`{k:`Bearer <값>`}`)에서는 `Bearer`가 따옴표·구두점에 붙어 단독 낱말이 아니고 큰따옴표 짝도 어긋난다. JSON 계열(`.json`·`.jsonl`·`.jsonc`·`.json5`)은 구두점·주석 표지를 공백으로 바꾼 사본(원문·이스케이프 해제본)도 검사하고, 주석 본문 안의 큰따옴표 리터럴도 따로 검사해 제외한다(Codex cx-exp5 반례). BOM이 앞에 붙어도 같다."""
    repo = gh.repo(af_bin, tmp_path)
    run = _rework_run(af_bin, repo, 1)
    obj = '{"k":"' + BEARER + '"}'
    files = {
        "line.jsonc": '// "\n// ' + obj + ' // "\n',
        "LINE.JSON": '// "\n// ' + obj + ' // "\n',
        "line.jsonl": '// "\n// ' + obj + ' // "\n',
        "block.jsonc": '/* "' + obj + '" */\n',
        "block.json5": '{"a":1} /* "' + obj + '" */\n',
        "tick.json": "{k:`" + BEARER + "`}\n",
        "tick.json5": '{"k":`' + BEARER + '`}\n',
        "bom_line.jsonc": "\ufeff// \"\n// " + obj + ' // "\n',
        "bom_block.json": '\ufeff/* "' + obj + '" */\n',
        "bom_tick.json5": "\ufeff{k:`" + BEARER + "`}\n",
    }
    data, members, omitted = _companions(run, files, tmp_path)
    assert BEARER_VALUE.encode() not in data
    _assert_omitted(members, omitted, files)


def test_export_omits_json_family_companions_with_a_comment_marker_inside_the_header_value(af_bin: Path, tmp_path: Path):
    """원장 #381 — 비해당 유지 — 설계 §13(d): `/`는 토큰 문자라 `Bearer Q9v3//LmW2pR7xTz5KaB8c`의 `//`는 값의 일부다. 주석 표지를 공백으로 바꾸기만 하면 `Bearer` 뒤 조각이 4자로 줄어 놓치므로, JSON 계열은 표지를 남긴 사본(4b-2)도 검사해 제외한다(Codex cx-exp6 반례)."""
    repo = gh.repo(af_bin, tmp_path)
    run = _rework_run(af_bin, repo, 1)
    value = "Q9v3//LmW2pR7xTz5KaB8c"
    obj = '{"k":"Bearer ' + value + '"}'
    basic = '{"k":"Basic dXNlcjpwYXNz//c2VjcmV0"}'
    files = {
        "block.jsonc": '/* "' + obj + '" */\n',
        "BLOCK.JSON": '/* "' + obj + '" */\n',
        "block.json5": '{"a":1} /* "' + obj + '" */\n',
        "block.jsonl": '/* "' + obj + '" */\n',
        "line.jsonc": '// "\n// ' + obj + ' // "\n',
        "tick.json5": "{k:`Bearer " + value + "`}\n",
        "basic.jsonc": '/* "' + basic + '" */\n',
        "bom.json": '\ufeff/* "' + obj + '" */\n',
    }
    data, members, omitted = _companions(run, files, tmp_path)
    assert value.encode() not in data
    assert b"dXNlcjpwYXNz//c2VjcmV0" not in data
    _assert_omitted(members, omitted, files)


def test_export_omits_json_family_companions_with_a_comment_marker_glued_to_the_edge_of_a_header_secret(af_bin: Path, tmp_path: Path):
    """원장 #381 — 비해당 유지 — 설계 §13(d): 주석 표지가 헤더 낱말 앞(`//Bearer`)이나 값 끝(`…c/*`)에 붙고 값 안에도 `//`가 있으면 4b-1(표지를 공백으로)은 값을 4자로 끊고 4b-2(표지 유지)는 `//Bearer`를 낱말로 못 읽는다. 4b-3(낱말 가장자리의 `/`·`*`만 떼어 냄)이 이 둘을 잡는다(Codex cx-exp7 반례). 값 안의 `//`가 없는 경우·`Authorization:`·`--password` 형도 같다."""
    repo = gh.repo(af_bin, tmp_path)
    run = _rework_run(af_bin, repo, 1)
    value = "Q9v3//LmW2pR7xTz5KaB8c"
    files = {
        "lead.jsonc": "{} /* //Bearer " + value + " */\n",
        "trail.json5": '{"k":"Bearer ' + value + '/*"}\n',
        "both.jsonl": '{"k":"//Bearer ' + value + '*/"}\n',
        "basic.json": '{} /* /*Basic dXN//lcjpwYXNzc2VjcmV0// */\n',
        "auth.jsonc": "{} /* //Authorization: Zk3//mNp7xTz5 */\n",
        "flag.JSONC": "{} /* //--password hun//ter2x */\n",
        "bom.json": "\ufeff{} /* //Bearer " + value + " */\n",
        "escaped.jsonc": '{"k":"\\/\\/Bearer Q9v3\\/\\/LmW2pR7xTz5KaB8c"}\n',
    }
    data, members, omitted = _companions(run, files, tmp_path)
    assert value.encode() not in data
    assert b"dXN//lcjpwYXNzc2VjcmV0" not in data
    assert b"Zk3//mNp7xTz5" not in data
    _assert_omitted(members, omitted, files)


def test_export_omits_json_family_companions_whose_header_value_no_word_split_copy_reads(af_bin: Path, tmp_path: Path):
    """원장 #381 — 비해당 유지 — 설계 §13(d): 낱말을 쪼개는 사본(4b-1·4b-2·4b-3)은 구두점·`//`·표지가 맞붙는 방식마다 틈이 났다. `//Bearer Q9//v3//`는 값이 정확히 8자인데 4b-1이 `//`에서 끊고 4b-3이 끝의 `//`를 떼어 6자가 되며, `//Bearer Q9v3//…c:`는 값 끝의 `:`가 토큰 문자가 아니다(Codex cx-exp8 반례). 검사 4c(문맥 스캐너)는 아무것도 쪼개지 않고 문맥 낱말 뒤의 구분자 연속과 토큰 문자 8자 이상을 본다(`bearer`·`basic`은 구분자만 있으면 되고, `token`·`authorization`은 구분자 연속에 `=`나 `:`가 있어야 한다 — af-core의 `token=`·`authorization:` 규칙과 같다)."""
    repo = gh.repo(af_bin, tmp_path)
    run = _rework_run(af_bin, repo, 1)
    files = {
        "b3.jsonc": "{} /* //Bearer Q9//v3// */\n",
        "b4.json5": "{} /* //Bearer Q9v3//LmW2pR7xTz5KaB8c: */\n",
        "basic.json": "{} /* //Basic dXN//lcjpwYXNzc2VjcmV0:*/\n",
        "token.jsonl": '{"k": "//token: Q9v3//LmW2pR7xTz5KaB8c)"}\n',
        "auth.JSONC": "{} /* //Authorization: Zk3//mNp7xTz5: */\n",
        "bom.json": "\ufeff{} /* //Bearer Q9//v3// */\n",
        "eq.json": '{"k":"token =Q9v3LmW2"}\n',
        "escaped.jsonc": '{"k":"\\u0042earer\\nQ9//v3//"}\n',
    }
    data, members, omitted = _companions(run, files, tmp_path)
    assert b"Q9//v3//" not in data
    assert b"Q9v3//LmW2pR7xTz5KaB8c" not in data
    assert b"dXN//lcjpwYXNzc2VjcmV0" not in data
    assert b"Zk3//mNp7xTz5" not in data
    assert b"=Q9v3LmW2" not in data
    _assert_omitted(members, omitted, files)


def test_export_keeps_json_family_companions_with_token_or_authorization_prose(af_bin: Path, tmp_path: Path):
    """원장 #381 — 비해당 유지 — 설계 §13(d) 거짓 양성 대조: `token`·`authorization`은 구분자 연속에 `=`나 `:`가 있을 때만 문맥 낱말이다(af-core의 `token=`·`authorization:`). 산문(`token required…`, `authorization configuration`)과 낱말 목록은 제외되지 않는다."""
    repo = gh.repo(af_bin, tmp_path)
    run = _rework_run(af_bin, repo, 1)
    files = {
        "ok1.json": '{"d": "The token required to get the next page", "e": "authorization configuration"}\n',
        "ok2.jsonc": '{"kind": ["kind", "token"], "properties": {}} // token rotation schedule\n',
        "ok3.jsonl": '{"headers": ["Authorization", "Content-Type"]}\n',
    }
    _, members, omitted = _companions(run, files, tmp_path)
    for name, text in files.items():
        assert members.get(f"bundle/skills/companion/{name}") == text.encode(), (name, omitted)


def test_export_keeps_harmless_json_family_companions_with_comment_markers_at_word_edges(af_bin: Path, tmp_path: Path):
    """원장 #381 — 비해당 유지 — 설계 §13(d) 거짓 양성 대조: 헤더 낱말 뒤에 값이 오지 않는 글에서 낱말 가장자리의 `//`·`/*`·`*/`·`**`를 떼어도 제외되지 않는다."""
    repo = gh.repo(af_bin, tmp_path)
    run = _rework_run(af_bin, repo, 1)
    files = {
        "ok1.jsonc": "/* //see */ {\"a\": 1}\n",
        "ok2.json5": '{"a": 1} /* **bold** and //note and /*x*/ */\n',
        "ok3.json": '{"glob": "src/**/*.rs", "u": "//host/share//dir//"}\n',
        "ok4.jsonl": '{"scheme": "basic"} // //basic\n',
    }
    _, members, omitted = _companions(run, files, tmp_path)
    for name, text in files.items():
        assert members.get(f"bundle/skills/companion/{name}") == text.encode(), (name, omitted)


def test_export_keeps_harmless_json_family_companions_with_comment_markers_inside_words(af_bin: Path, tmp_path: Path):
    """원장 #381 — 비해당 유지 — 설계 §13(d) 거짓 양성 대조: 헤더 낱말 없이 낱말 안에 `//`·`/*`가 든 경로·URL·glob은 표지를 남긴 사본까지 검사해도 그대로 실린다. `ghp_` 몸통(영숫자만)이 표지로 끊긴 것은 토큰 규칙상 토큰이 아니다."""
    repo = gh.repo(af_bin, tmp_path)
    run = _rework_run(af_bin, repo, 1)
    cut_ghp = "ghp_" + "A" * 15 + "//" + "A" * 21
    files = {
        "ok1.jsonc": '// see https://example.com/a//b/c//d; glob src/**/*.rs\n{"a": 1}\n',
        "ok2.json5": '/* "{"url":"https://example.com/very//long//path"}" */\n{"a": 1}\n',
        "ok3.json": '{"scheme": "https://host.example/a//b", "b": "basic usage"}\n',
        "ok4.jsonc": '/* "{"k":"' + cut_ghp + '"}" */\n',
    }
    _, members, omitted = _companions(run, files, tmp_path)
    for name, text in files.items():
        assert members.get(f"bundle/skills/companion/{name}") == text.encode(), (name, omitted)


def test_export_keeps_harmless_jsonc_companions_with_json_fragments_in_comments(af_bin: Path, tmp_path: Path):
    """원장 #381 — 비해당 유지 — 설계 §13(d) 거짓 양성 대조: 비밀 모양 낱말 쌍이 없는 JSON 조각(`// {"k":"v"}`, `/* "{"k":"v"}" */`)이 든 주석과 백틱 문자열은, 구두점 정규화 검사를 함께 돌려도 그대로 실린다(BOM 포함)."""
    repo = gh.repo(af_bin, tmp_path)
    run = _rework_run(af_bin, repo, 1)
    files = {
        "ok1.jsonc": '// "\n// {"k":"v"} // "\n{"a": 1}\n',
        "ok2.jsonc": '/* "{"k":"v"}" */\n{"a": 1}\n',
        "ok3.json5": "{k:`plain text`}\n",
        "ok4.jsonc": '\ufeff{"a": 1} // {"mode": "strict", "list": [1, 2]}\n',
    }
    _, members, omitted = _companions(run, files, tmp_path)
    for name, text in files.items():
        assert members.get(f"bundle/skills/companion/{name}") == text.encode(), (name, omitted)


def test_export_keeps_valid_json_and_jsonl_companions_with_urls_and_comment_markers_inside_strings(af_bin: Path, tmp_path: Path):
    """원장 #381 — 비해당 유지 — 설계 §13(d) 거짓 양성 대조: 유효한 `.json`·`.jsonl`의 문자열 안 `//`(URL)·`/*`·`*/`·홑따옴표는 주석이나 문자열 경계가 아니므로 어휘 검사를 함께 돌려도 그대로 실린다."""
    repo = gh.repo(af_bin, tmp_path)
    run = _rework_run(af_bin, repo, 1)
    files = {
        "urls.json": '{"home": "https://example.com/a//b?q=1", "glob": "src/**/*.rs", "open": "/*", "close": "*/", "apos": "it\'s", "q": "say \\"hi\\" // no"}\n',
        "urls.jsonl": '{"u": "https://x"}\n{"g": "/*", "h": "//"}\n{"q": "\'"}\n',
    }
    _, members, omitted = _companions(run, files, tmp_path)
    for name, text in files.items():
        assert members.get(f"bundle/skills/companion/{name}") == text.encode(), (name, omitted)


def test_export_omits_json_companions_with_duplicate_keys_even_when_every_value_is_harmless(af_bin: Path, tmp_path: Path):
    """원장 #381 — 비해당 유지 — 설계 §13(d): 의도적 fail-closed(거짓 양성 감수) — 같은 객체의 중복 키(철자가 같거나 짝 없는 surrogate 수선 뒤 같아진 키)는 파서가 앞 값을 버리는 곳이라 값이 전부 무해해도 파일을 `secret_shaped`로 제외한다; 같은 키 이름이 서로 다른 객체·배열 원소에 있는 것은 중복이 아니다(아래 대조 시험)."""
    repo = gh.repo(af_bin, tmp_path)
    run = _rework_run(af_bin, repo, 1)
    files = {
        "dup.json": '{"a": "x", "a": "y"}\n',
        "collapsed.json": '{"\\ud800": "x", "\\ud801": "y"}\n',
        "nested.json": '{"o": {"k": 1, "k": 2}}\n',
        "inarray.json": '{"l": [{"k": 1}, {"k": 1, "j": 2, "k": 3}]}\n',
        "escaped.json": '{"a": 1, "\\u0061": 2}\n',
        "line.jsonl": '{"ok": 1}\n{"a": 1, "a": 2}\n',
    }
    _, members, omitted = _companions(run, files, tmp_path)
    _assert_omitted(members, omitted, files)


def test_export_keeps_json_companions_without_duplicate_keys_and_with_harmless_values(af_bin: Path, tmp_path: Path):
    """원장 #381 — 비해당 유지 — 설계 §13(d) 거짓 양성 대조: 중복 키가 없고 값이 무해한 JSON(같은 키 이름이 다른 객체·배열 원소에 반복, 중첩, 문자열 안의 따옴표·역슬래시·`{}`·`:`)은 그대로 실린다."""
    repo = gh.repo(af_bin, tmp_path)
    run = _rework_run(af_bin, repo, 1)
    files = {
        "ok.json": '{"a": {"k": 1}, "b": {"k": 2}, "l": [{"k": 1}, {"k": 2}], "s": "q \\" {a:1, a:2} \\\\"}\n',
        "ok.jsonl": '{"a": 1}\n{"a": 2}\n',
        "ok.jsonc": '// c\n{"a": "x", "b": "y"}\n',
    }
    _, members, omitted = _companions(run, files, tmp_path)
    for name, text in files.items():
        assert members.get(f"bundle/skills/companion/{name}") == text.encode(), (name, omitted)


def test_export_omits_markdown_companions_with_a_header_word_before_a_plain_word_known_false_positive(af_bin: Path, tmp_path: Path):
    """원장 #381 — 비해당 유지 — 설계 §13(d): 알려진 거짓 양성, 의도적 fail-closed — 전체 텍스트 검사는 줄 끝 `Basic` 다음 줄의 낱말(`examples`)을 값으로 읽어 평범한 Markdown(`Basic\\nexamples`)도 `secret_shaped`로 제외한다. 이 시험은 현재 동작을 고정해 어느 쪽이든 바뀌면 드러나게 한다."""
    repo = gh.repo(af_bin, tmp_path)
    run = _rework_run(af_bin, repo, 1)
    files = {"known.md": "# Notes\n\nBasic\nexamples\n"}
    _, members, omitted = _companions(run, files, tmp_path)
    _assert_omitted(members, omitted, files)


def test_a_started_skill_companion_with_an_escaped_secret_is_omitted_from_the_export(af_bin: Path, tmp_path: Path):
    """원장 #381 — 비해당 유지 — 설계 §13(d)·§32.x `feat/1b-skill-index`: 제품 경로(`af skill attach` → `companions()` → pin → `start`의 `bundle/skills/<skill>/` 복사 → `af export`)로 들어온 동반 파일 중 이스케이프로만 적힌 토큰(키 충돌 JSON·YAML·대문자 `.JSON`·여러 줄 Bearer; export는 `bundle/skills/<skill>/` 바로 아래 파일만 싣고 더 깊은 하위 폴더는 `too_deep`로 제외한다)은 아카이브에 실리지 않고 `manifest.omitted`에 `secret_shaped`로 남으며, 무해한 이스케이프 파일은 실린다."""
    import start_helpers as sh

    rp = sh.setup(af_bin, tmp_path)
    directory = rp.leader / ".agent-flow" / "local-skills" / "big"
    directory.mkdir(parents=True)
    (directory / "SKILL.md").write_text("# big\n" + "rule line for the index form\n" * 200)  # > 4096 B: index form
    value = "Q9v3LmW2pR7xTz5KaB8c"
    bad = {
        "collide.json": '{"\\ud800": "' + ESC_U + '", "\\ud801": "ok"}\n',
        "dup.json": '{"a": "' + ESC_U + '", "a": "ok"}\n',
        "u.yaml": f'key: "{ESC_X}"\n',
        "UPPER.JSON": '{"k": "' + ESC_U + '"}\n',
        "multi.md": f"Authorization: Bearer\n{value}\n",
    }
    good = {"ok.json": '{"name": "caf\\u00e9", "text": "line\\nbreak"}\n'}
    for rel, text in {**bad, **good}.items():
        (directory / rel).write_text(text)
    attached = sh.af(rp, "skill", "attach", "big", "--node", "work")
    assert attached.returncode == 0, attached.stdout + attached.stderr
    started, _ = sh.ok_start(rp)
    run = started["run"]
    pinned = sh.one(rp, run, "bundle.pinned")
    assert pinned["skills_form"] == {"work": "index"}
    assert {f["path"] for f in pinned["skills"]["big"]["files"]} == set(bad) | set(good)
    copied = rp.common / "agent-flow" / "runs" / run / "bundle" / "skills" / "big"
    assert all((copied / rel).read_text() == text for rel, text in {**bad, **good}.items())
    out = _out(tmp_path, "real-path.tar")
    result = sh.af(rp, "export", "--run", run, "--out", str(out))
    assert result.returncode == 0, result.stdout + result.stderr
    data = out.read_bytes()
    for needle in (CANARY.encode(), ESC_U.encode(), ESC_X.encode(), value.encode(), b"\\u0067hp_", b"\\x67hp_"):
        assert needle not in data, needle
    members = _members(out)
    omitted = {o["path"]: o for o in _manifest(out)["omitted"]}
    _assert_omitted(members, omitted, bad, prefix="bundle/skills/big/")
    assert "bundle/skills/big/ok.json" in members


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
    verify["payload"]["observed"] = [{"gate": c("ObservedGateResult", "gate"), "outcome": "fail", "flaky": None}]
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
        ("ObservedGateResult", "gate"): [(9, "/payload/observed/0/gate")],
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
