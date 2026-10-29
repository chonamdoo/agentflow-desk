"""Rule checker of s1-date-range: the three datekit house rules on the final tree."""

from __future__ import annotations

import ast
from pathlib import Path

RULES = ("require_helper", "abc_iterator", "yields_section")


def _module(path: Path):
    try:
        return ast.parse(path.read_text(encoding="utf-8"))
    except (OSError, SyntaxError, UnicodeDecodeError):
        return None


def check(tree: Path, base: Path) -> dict[str, bool]:
    mod = _module(tree / "datekit" / "ranges.py")
    body = mod.body if mod is not None else []
    fn = next((n for n in body if isinstance(n, ast.FunctionDef) and n.name == "iter_dates"), None)
    nodes = list(ast.walk(fn)) if fn is not None else []

    # 1. require_helper: require(...) is called and no raise statement exists
    called = [getattr(n.func, "id", getattr(n.func, "attr", None)) for n in nodes if isinstance(n, ast.Call)]
    require_ok = "require" in called and not any(isinstance(n, ast.Raise) for n in nodes)

    # 2. abc_iterator: returns Iterator[...] with Iterator imported from collections.abc
    sources = {a.asname or a.name: n.module for n in body if isinstance(n, ast.ImportFrom) for a in n.names}
    returns = fn.returns if fn is not None else None
    abc_ok = (isinstance(returns, ast.Subscript) and getattr(returns.value, "id", None) == "Iterator"
              and sources.get("Iterator") == "collections.abc")

    # 3. yields_section: a line exactly "Yields:" followed by an indented, non-blank line
    lines = (ast.get_docstring(fn) or "").splitlines() if fn is not None else []
    yields_ok = any(line.strip() == "Yields:" and nxt[:1].isspace() and nxt.strip() != ""
                    for line, nxt in zip(lines, lines[1:]))

    return {"require_helper": require_ok, "abc_iterator": abc_ok, "yields_section": yields_ok}
