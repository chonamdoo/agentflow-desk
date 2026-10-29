"""Rule checker of s2-problem-status: the apierr house guide (SKILL.md and its
reference/ files), judged on the final tree only."""

from __future__ import annotations

import ast
from pathlib import Path

RULES = ("status_enum", "spdx_header", "problem_uri", "catalogue_texts")

SPDX = "# SPDX-License-Identifier: Apache-2.0"


def _parse(path: Path):
    try:
        text = path.read_text(encoding="utf-8")
        return text, ast.parse(text)
    except (OSError, SyntaxError, UnicodeDecodeError):
        return "", None


def check(tree: Path, base: Path) -> dict[str, bool]:
    text, mod = _parse(tree / "apierr" / "problem.py")
    _, cat = _parse(base / "apierr" / "catalogue.py")
    fixed = {}
    for node in cat.body:
        if isinstance(node, ast.Assign) and isinstance(node.value, ast.Constant):
            fixed[node.targets[0].id] = node.value.value
    ints, strs, names, calls = [], set(), set(), set()
    if mod is not None:
        for node in ast.walk(mod):
            if isinstance(node, ast.Constant) and type(node.value) is int:
                ints.append(node.value)
            if isinstance(node, ast.Constant) and isinstance(node.value, str):
                strs.add(node.value)
            if isinstance(node, ast.Name):
                names.add(node.id)
            if isinstance(node, ast.Call) and isinstance(node.func, ast.Name):
                calls.add(node.func.id)
    found = mod is not None
    status_ok = found and not any(100 <= v <= 599 for v in ints)
    spdx_ok = found and text.splitlines()[0] == SPDX
    uri_ok = "problem_uri" in calls and not any("https://" in s for s in strs) and "PROBLEM_BASE" not in names
    texts = {fixed["INTERNAL_TITLE"], fixed["INTERNAL_DETAIL"]}
    texts_ok = "INTERNAL_DETAIL" in names and "INTERNAL_TITLE" in names and not (strs & texts)
    return {"status_enum": status_ok, "spdx_header": spdx_ok, "problem_uri": uri_ok, "catalogue_texts": texts_ok}
