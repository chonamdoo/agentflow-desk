"""Rule checker of s2-md-table: four mdtools house rules on the final tree
(SKILL.md: keyword_only, sorted_exports; reference files: width_helper,
pipe_constant)."""

from __future__ import annotations

import ast
from pathlib import Path

RULES = ("keyword_only", "sorted_exports", "width_helper", "pipe_constant")
_HELPERS = ("display_width", "pad_right")


def _module(path: Path):
    try:
        return ast.parse(path.read_text(encoding="utf-8"))
    except (OSError, SyntaxError, UnicodeDecodeError):
        return None


def _docstrings(mod: ast.Module) -> set[int]:
    ids = set()
    for node in ast.walk(mod):
        if isinstance(node, (ast.Module, ast.FunctionDef, ast.ClassDef)) and node.body:
            first = node.body[0]
            if isinstance(first, ast.Expr) and isinstance(first.value, ast.Constant):
                ids.add(id(first.value))
    return ids


def check(tree: Path, base: Path) -> dict[str, bool]:
    table = _module(tree / "mdtools" / "table.py") or ast.Module(body=[], type_ignores=[])
    fn = next((n for n in table.body if isinstance(n, ast.FunctionDef) and n.name == "format_table"), None)

    # keyword_only: align is keyword-only and no positional parameter has a default
    keyword_ok = fn is not None and "align" in [a.arg for a in fn.args.kwonlyargs] and not fn.args.defaults

    # sorted_exports: relative import of format_table in __init__ and a sorted __all__ naming it
    init = _module(tree / "mdtools" / "__init__.py") or ast.Module(body=[], type_ignores=[])
    exports, imported = [], False
    for node in init.body:
        if isinstance(node, ast.ImportFrom) and node.level == 1 and node.module == "table":
            imported = imported or "format_table" in [a.name for a in node.names]
        if isinstance(node, ast.Assign) and [getattr(t, "id", None) for t in node.targets] == ["__all__"]:
            exports = [e.value for e in getattr(node.value, "elts", []) if isinstance(e, ast.Constant)]
    sorted_ok = imported and "format_table" in exports and exports == sorted(exports)

    # width_helper: widths come from mdtools.text helpers, never from a local copy
    from_text, local, calls = set(), set(), set()
    for node in ast.walk(table):
        if isinstance(node, ast.ImportFrom):
            if "." * node.level + (node.module or "") in (".text", "mdtools.text"):
                from_text |= {a.asname or a.name for a in node.names if a.name in _HELPERS}
        elif isinstance(node, ast.FunctionDef):
            local.add(node.name)
        elif isinstance(node, ast.Call) and isinstance(node.func, ast.Name):
            calls.add(node.func.id)
    width_ok = bool(from_text & calls) and not (local & set(_HELPERS))

    # pipe_constant: no non-docstring string literal in table.py contains "|"
    docs = _docstrings(table)
    pipe_ok = fn is not None and not any(
        isinstance(n, ast.Constant) and isinstance(n.value, str) and "|" in n.value and id(n) not in docs
        for n in ast.walk(table))

    return {"keyword_only": keyword_ok, "sorted_exports": sorted_ok, "width_helper": width_ok, "pipe_constant": pipe_ok}
