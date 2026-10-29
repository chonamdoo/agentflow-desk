"""Spec entry guards (design §3 Spec revision·§9·§11 C0, 2026-10-29 spec-entry review D′).

The interview lives outside the run (entry skill C0); its trace is the
artifact's optional `## Assumptions`·`## Decision Sources` sections, pinned
beside the items by `start` and never criteria. An open question is not a
SPEC item.
"""

from __future__ import annotations

from pathlib import Path

import start_helpers as sh

PY = {"pyproject.toml": "[project]\nname = \"x\"\n"}

TRACED = (
    "# SPEC\n"
    "- S1: the export writes one row per order (verify: test test_rows)\n"
    "- S2: the header is stable (verify: manual)\n"
    "\n"
    "## Assumptions\n"
    "- A1: CSV, not XLSX (source: agent)\n"
    "- A2: dates are UTC (source: user)\n"
    "- A3: column order follows the PRD (source: doc docs/prd.md#export)\n"
    "\n"
    "## Decision Sources\n"
    "- chat 2026-10-29: the user chose CSV after two questions\n"
)


def _baseline(rp, text: str) -> dict:
    spec = sh.write(rp.tmp / "spec.md", text)
    body, _ = sh.ok_start(rp, "--spec", str(spec))
    return sh.one(rp, body["run"], "spec.baselined")


def test_assumptions_and_decision_sources_are_pinned_beside_the_items_and_are_not_criteria(af_bin: Path, tmp_path: Path):
    """원장 #162 — 유지(초기 SPEC 무승인 baseline) — 설계 §3 2026-10-29: `## Assumptions`·`## Decision Sources`는 baseline에 함께 pin되고 items(criteria)에 들지 않는다."""
    rp = sh.setup(af_bin, tmp_path, files=PY)
    payload = _baseline(rp, TRACED)
    assert [i["spec_id"] for i in payload["items"]] == ["S1", "S2"]
    assert payload["assumptions"] == [
        {"id": "A1", "text": "CSV, not XLSX", "source": "agent"},
        {"id": "A2", "text": "dates are UTC", "source": "user"},
        {"id": "A3", "text": "column order follows the PRD", "source": "doc docs/prd.md#export"},
    ]
    assert payload["decision_sources"] == ["chat 2026-10-29: the user chose CSV after two questions"]


def test_a_spec_without_trace_sections_keeps_its_baseline_shape(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §3 2026-10-29: 절이 없으면 `assumptions`·`decision_sources` 키도 없다(schema 1 바이트 호환)."""
    rp = sh.setup(af_bin, tmp_path, files=PY)
    payload = _baseline(rp, sh.SPEC)
    assert "assumptions" not in payload and "decision_sources" not in payload


def test_an_open_question_is_refused_with_the_way_out(af_bin: Path, tmp_path: Path):
    """원장 #81 — 유지(잔류 0) — 설계 §3 2026-10-29: 열린 질문은 run의 상태가 아니다 — `(verify: open)`은 rc 2와 '답하거나 `## Assumptions`에 기록' 안내."""
    rp = sh.setup(af_bin, tmp_path, files=PY)
    spec = sh.write(tmp_path / "spec.md", "- S1: a (verify: manual)\n- Q1: CSV or XLSX? (verify: open)\n")
    before = sh.residue(rp)
    body = sh.refused(sh.start(rp, "--spec", str(spec)))
    assert body["refused"] == "spec_invalid" and "line 2" in body["message"]
    assert "## Assumptions" in body["message"]
    assert sh.residue(rp) == before


def test_malformed_trace_lines_are_refused_with_their_line(af_bin: Path, tmp_path: Path):
    """원장 #81 — 유지(잔류 0) — 설계 §3·§31 2026-10-29: 가정 줄 문법(`- A<n>: <text> (source: user|agent|doc <ref>)`)·상한(32항목·1 KiB) 밖은 줄 번호와 rc 2."""
    rp = sh.setup(af_bin, tmp_path, files=PY)
    head = "- S1: a (verify: manual)\n## Assumptions\n"
    cases = [
        (head + "- A1: no source\n", 3),
        (head + "- A1: odd source (source: boss)\n", 3),
        (head + "- A1: empty doc (source: doc)\n", 3),
        (head + "- A1: x (source: agent)\n- A1: y (source: agent)\n", 4),
        (head + "prose in the section\n", 3),
        (head + f"- A1: {'x' * 1100} (source: agent)\n", 3),
        (head + "".join(f"- A{n}: x (source: agent)\n" for n in range(1, 34)), 35),
        ("- S1: a (verify: manual)\n## Decision Sources\n-\n", 3),
    ]
    for text, line in cases:
        spec = sh.write(tmp_path / "spec.md", text)
        body = sh.refused(sh.start(rp, "--spec", str(spec)))
        assert body["refused"] == "spec_invalid" and f"line {line}" in body["message"], (text[:80], body)


def test_a_secret_shaped_assumption_or_source_is_refused_before_any_write(af_bin: Path, tmp_path: Path):
    """원장 #81 — 유지(잔류 0) — 설계 §5 2026-10-29: `assumptions[].text|source`·`decision_sources[]`도 열거 자유 문자열 — 비밀 모양이면 rc 2, 원문 0."""
    rp = sh.setup(af_bin, tmp_path, files=PY)
    token = "ghp_abcdefghijklmnopqrstuvwxyz0123456789"
    for section in (f"## Assumptions\n- A1: use {token} (source: agent)\n",
                    f"## Decision Sources\n- the token {token}\n"):
        spec = sh.write(tmp_path / "spec.md", "- S1: a (verify: manual)\n" + section)
        before = sh.residue(rp)
        result = sh.start(rp, "--spec", str(spec))
        assert sh.refused(result)["refused"] == "secret_shaped"
        assert token not in result.stdout + result.stderr
        assert sh.residue(rp) == before


def test_items_after_an_unrelated_heading_are_still_items(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §6 v2.10.10 `--spec` 문법 유지: 다른 `#` 줄은 주석이고 trace 절을 끝낸다 — 그 뒤 `- S<n>` 줄은 다시 항목이다."""
    rp = sh.setup(af_bin, tmp_path, files=PY)
    payload = _baseline(rp, "## Assumptions\n- A1: x (source: agent)\n## Criteria\n- S1: a (verify: manual)\n")
    assert [i["spec_id"] for i in payload["items"]] == ["S1"]
    assert [a["id"] for a in payload["assumptions"]] == ["A1"]
