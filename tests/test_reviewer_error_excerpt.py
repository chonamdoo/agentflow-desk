"""A reviewer's `provider.error` keeps a short classification excerpt outside the ledger
(design §35 18).

Output contract read here:

* a reviewer call that yields a ``provider.error`` (Claude: the result/``api_retry`` event;
  Codex: a stderr outage line) also writes ``review/<seq>.provider-error.json`` in the run
  directory (``seq`` = the ``provider.error`` record), a closed JSON object of classification
  fields only; every string passes the ledger's secret-shape check or is ``"<redacted>"``;
* no ``provider.error`` -> no file; a failed excerpt write changes no record and no exit code.

Nothing here imports the implementation.
"""

from __future__ import annotations

import json
from pathlib import Path

import ledger_fixture as lf
import review_helpers as rh
import verify_helpers as vh

SECRET = "ghp_abcdefghijklmnopqrstuvwxyz0123456789"
COMMON = {"host", "call_id", "category", "observed_from", "request_id"}
CLAUDE_KEYS = COMMON | {"subtype", "is_error", "error_status", "error_type", "message_excerpt"}
CODEX_KEYS = COMMON | {"line_class", "line_excerpt"}
CLEAN = {"stdout": "ok\n\nverdict: approve\n"}


def _claude_error(text: str = "API Error: the request was refused", **envelope) -> dict:
    fields = {"subtype": "success", "is_error": True, "error_status": 400, "error": "invalid_request_error"}
    return {"stdout": text, "usd": 0, "exit": 1, "envelope": {**fields, **envelope}}


def _codex_outage(line: str = "ERROR: unexpected status 429 Too Many Requests: try again in 30s") -> dict:
    return {"stdout": "", "stderr": line + "\n", "exit": 1}


def _excerpts(rp, body) -> list[tuple[Path, dict]]:
    directory = lf.run_dir(rp.common, body["run"]) / "review"
    return [(p, json.loads(p.read_text(encoding="utf-8"))) for p in sorted(directory.glob("*.provider-error.json"))]


def _run(af_bin: Path, tmp_path: Path, table: dict, *, block: bool = False):
    rp, body, _ = rh.setup(af_bin, tmp_path)
    if block:  # a regular file where the directory goes: every write into `review/` fails
        (lf.run_dir(rp.common, body["run"]) / "review").write_text("not a directory", encoding="utf-8")
    sha, result = rh.to_review(rp, body, rh.config(tmp_path, table))
    return rp, body, result


def _errors(rp, body) -> list[dict]:
    return [r for r in vh.records(rp, body) if r["type"] == "provider.error"]


def test_a_claude_error_result_keeps_its_classification_fields(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §35 18: Claude reviewer의 오류 result는 지금처럼 `provider.error`를 남기고, 그 seq의 `review/<seq>.provider-error.json`에 닫힌 키 집합의 분류 필드(subtype·is_error·error_status·error_type·메시지 앞부분)를 둔다."""
    rp, body, result = _run(af_bin, tmp_path, {"claude": _claude_error(), "codex": CLEAN})
    errors = _errors(rp, body)
    assert len(errors) == 1 and errors[0]["payload"]["category"] == "unknown"
    assert errors[0]["payload"]["observed_from"] == "result"
    found = _excerpts(rp, body)
    assert len(found) == 1, found
    path, excerpt = found[0]
    assert path.name == f"{errors[0]['seq']}.provider-error.json"
    assert set(excerpt) == CLAUDE_KEYS
    assert (excerpt["host"], excerpt["category"], excerpt["observed_from"]) == ("claude", "unknown", "result")
    assert excerpt["call_id"] == errors[0]["payload"]["call_id"]
    assert (excerpt["subtype"], excerpt["is_error"], excerpt["error_status"]) == ("success", True, 400)
    assert excerpt["error_type"] == "invalid_request_error"
    assert excerpt["message_excerpt"] == "API Error: the request was refused"
    assert path.stat().st_size <= 4096


def test_a_long_message_is_cut_to_256_bytes_on_a_character_boundary(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §35 18: 메시지 발췌는 앞 ≤256 B(UTF-8 경계)이고 파일은 4 KiB 이하다."""
    rp, body, _ = _run(af_bin, tmp_path, {"claude": _claude_error("가" * 400), "codex": CLEAN})
    (path, excerpt), = _excerpts(rp, body)
    message = excerpt["message_excerpt"]
    assert 0 < len(message.encode()) <= 256 and set(message) == {"가"}
    assert path.stat().st_size <= 4096


def test_a_secret_shaped_string_is_redacted_everywhere_on_disk(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §35 18: 비밀 모양 문자열은 발췌에서 `<redacted>`이고, run 디렉터리 어디에도 원문이 없으며 stdout·stderr에도 없다."""
    for field, table, key in (
        ("message", {"claude": _claude_error(f"API Error: bad credential {SECRET} given"), "codex": CLEAN},
         "message_excerpt"),
        ("error", {"claude": _claude_error(error=f"kind-{SECRET}"), "codex": CLEAN}, "error_type"),
        ("codex", {"claude": CLEAN, "codex": _codex_outage(f"ERROR: unexpected status 503 {SECRET}")},
         "line_excerpt"),
    ):
        sub = tmp_path / field
        sub.mkdir()
        rp, body, result = _run(af_bin, sub, table)
        (path, excerpt), = _excerpts(rp, body)
        assert excerpt[key] == "<redacted>", (field, excerpt)
        assert SECRET not in result.stdout + result.stderr
        for file in (rp.common / "agent-flow").rglob("*"):
            if file.is_file():
                assert SECRET.encode() not in file.read_bytes(), (field, file)


def test_a_clean_call_writes_no_excerpt(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §35 18: `provider.error`가 없으면 파일을 쓰지 않는다 — 깨끗한 두 reviewer는 `review/<seq>.txt`뿐이고 원장에 `provider.error`가 없다."""
    rp, body, result = _run(af_bin, tmp_path, {"claude": CLEAN, "codex": CLEAN})
    assert not _errors(rp, body) and not _excerpts(rp, body)
    names = sorted(p.name for p in (lf.run_dir(rp.common, body["run"]) / "review").iterdir())
    assert names and all(n.endswith(".txt") and n[:-4].isdigit() for n in names), names
    assert vh.decision(result)["decision"] != "wait"


def test_a_codex_stderr_outage_keeps_the_matched_line_class(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §35 18: Codex reviewer의 stderr outage는 줄 분류(`unexpected_status`)와 그 줄의 앞부분을 담은 발췌를 남긴다."""
    rp, body, _ = _run(af_bin, tmp_path, {"claude": CLEAN, "codex": _codex_outage()})
    errors = _errors(rp, body)
    assert len(errors) == 1 and errors[0]["payload"]["observed_from"] == "stderr"
    (path, excerpt), = _excerpts(rp, body)
    assert path.name == f"{errors[0]['seq']}.provider-error.json"
    assert set(excerpt) == CODEX_KEYS
    assert (excerpt["host"], excerpt["category"], excerpt["observed_from"]) == ("codex", "rate_limit", "stderr")
    assert excerpt["line_class"] == "unexpected_status"
    assert excerpt["line_excerpt"] == "ERROR: unexpected status 429 Too Many Requests: try again in 30s"


def _facts(rp, body) -> list[tuple[str, str | None]]:
    return [(r["type"], r["payload"].get("category") or r["payload"].get("verdict"))
            for r in vh.records(rp, body) if r["type"] in {"provider.error", "evidence.review"}]


def test_an_unwritable_excerpt_directory_changes_no_record_and_no_exit_code(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §35 18: 발췌 쓰기 실패는 fact·exit code를 바꾸지 않는다(#234) — `review/`를 쓸 수 없는 run은 쓸 수 있는 run과 같은 사실·decision·rc다."""
    table = {"claude": _claude_error(), "codex": CLEAN}
    (tmp_path / "ok").mkdir()
    (tmp_path / "blocked").mkdir()
    ok = _run(af_bin, tmp_path / "ok", table)
    blocked = _run(af_bin, tmp_path / "blocked", table, block=True)
    assert blocked[2].returncode == ok[2].returncode
    assert vh.decision(blocked[2]) == vh.decision(ok[2])
    assert _facts(*blocked[:2]) == _facts(*ok[:2])
    assert _errors(*blocked[:2]) and (lf.run_dir(blocked[0].common, blocked[1]["run"]) / "review").is_file()
