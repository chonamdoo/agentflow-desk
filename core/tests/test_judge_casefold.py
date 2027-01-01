"""Non-binary guard: `crates/af-evidence/src/judge.rs` `ASCII_CASEFOLD` matches Python `str.casefold()`."""

from __future__ import annotations

import re
from pathlib import Path


def _parse_ascii_casefold_table(judge_src: str) -> dict[int, str]:
    block = re.search(
        r"pub const ASCII_CASEFOLD:\s*\[\(char,\s*&str\);\s*(\d+)\]\s*=\s*\[(.*?)\];",
        judge_src,
        re.DOTALL,
    )
    assert block is not None, "ASCII_CASEFOLD table not found in judge.rs"
    declared_len = int(block.group(1))
    entries = re.findall(r"\(\s*'\\u\{([0-9A-Fa-f]+)\}'\s*,\s*\"([^\"]+)\"\s*\)", block.group(2))
    assert len(entries) == declared_len, (len(entries), declared_len)
    return {int(code, 16): folded for code, folded in entries}


def test_judge_ascii_casefold_table_matches_unicode_full_casefold(repo: Path) -> None:
    """원장 해당 없음 — #149 P1 B2: `judge.rs`의 `ASCII_CASEFOLD` 표가 Python `str.casefold()`로 계산한 비ASCII→ASCII full folding 전체(11자)와 정확히 일치하고 `TARGET_PATHS`는 순수 ASCII다."""
    judge_src = (repo / "crates" / "af-evidence" / "src" / "judge.rs").read_text("utf-8")
    parsed = _parse_ascii_casefold_table(judge_src)
    expected = {
        cp: chr(cp).casefold()
        for cp in range(0x80, 0x110000)
        if chr(cp).casefold().isascii()
    }
    assert len(expected) == 11, expected
    assert parsed == expected

    targets = re.search(
        r"pub const TARGET_PATHS:\s*\[&str;\s*\d+\]\s*=\s*\[(.*?)\];",
        judge_src,
        re.DOTALL,
    )
    assert targets is not None, "TARGET_PATHS not found in judge.rs"
    patterns = re.findall(r'"([^"]+)"', targets.group(1))
    assert patterns and all(p.isascii() for p in patterns), patterns
