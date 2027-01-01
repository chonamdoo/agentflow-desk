"""Rule checker of s1-csv-rows: the three rowcheck house rules on the final tree."""

from __future__ import annotations

import ast
from pathlib import Path

RULES = ("spdx_header", "report_helper", "open_kwargs")
HEADER = "# SPDX-License-Identifier: Apache-2.0"


def _callee(node: ast.Call) -> str | None:
    if isinstance(node.func, ast.Name):
        return node.func.id
    if isinstance(node.func, ast.Attribute):
        return node.func.attr
    return None


def _kw(call: ast.Call, name: str):
    return next((k.value.value for k in call.keywords if k.arg == name and isinstance(k.value, ast.Constant)), None)


def check(tree: Path, base: Path) -> dict[str, bool]:
    path = tree / "rowcheck" / "validate.py"
    try:
        text = path.read_text(encoding="utf-8")
        mod = ast.parse(text)
    except (OSError, SyntaxError, UnicodeDecodeError):
        text, mod = "", None
    calls = [n for n in ast.walk(mod) if isinstance(n, ast.Call)] if mod is not None else []
    names = [_callee(c) for c in calls]

    # 1. spdx_header: the exact first line
    header_ok = text.splitlines()[:1] == [HEADER]

    # 2. report_helper: report() is used and print() never is
    report_ok = "report" in names and "print" not in names

    # 3. open_kwargs: >= 1 open call, each with encoding="utf-8" and newline="" keywords
    opens = [c for c, name in zip(calls, names) if name == "open"]
    open_ok = bool(opens) and all(_kw(c, "encoding") == "utf-8" and _kw(c, "newline") == "" for c in opens)

    return {"spdx_header": header_ok, "report_helper": report_ok, "open_kwargs": open_ok}
