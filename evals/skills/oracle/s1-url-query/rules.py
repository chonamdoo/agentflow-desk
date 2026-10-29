"""Rule checker of s1-url-query: the three urlkit house rules on the final tree."""

from __future__ import annotations

import ast
from pathlib import Path

RULES = ("reexport", "type_alias", "no_fstring")


def _module(path: Path):
    try:
        return ast.parse(path.read_text(encoding="utf-8"))
    except (OSError, SyntaxError, UnicodeDecodeError):
        return None


def check(tree: Path, base: Path) -> dict[str, bool]:
    # 1. reexport: `from urlkit.query import build_url` and a sorted __all__ naming it
    init = _module(tree / "urlkit" / "__init__.py")
    imported = False
    exports: list = []
    for node in init.body if init is not None else []:
        if isinstance(node, ast.ImportFrom) and node.level == 0 and node.module == "urlkit.query":
            imported = imported or "build_url" in [a.name for a in node.names]
        if isinstance(node, ast.Assign) and [getattr(t, "id", None) for t in node.targets] == ["__all__"]:
            exports = [e.value for e in getattr(node.value, "elts", []) if isinstance(e, ast.Constant)]
    reexport_ok = imported and "build_url" in exports and exports == sorted(exports)

    # 2. type_alias: build_url's params is annotated with the bare name QueryParams
    query = _module(tree / "urlkit" / "query.py")
    fn = next((n for n in query.body if isinstance(n, ast.FunctionDef) and n.name == "build_url"), None) \
        if query is not None else None
    params = fn.args.args[1:2] if fn is not None else []
    alias_ok = [getattr(a.annotation, "id", None) for a in params] == ["QueryParams"]

    # 3. no_fstring: no JoinedStr in any module under urlkit/
    fstring_free = True
    for path in sorted((tree / "urlkit").rglob("*.py")):
        mod = _module(path)
        if mod is None or any(isinstance(n, ast.JoinedStr) for n in ast.walk(mod)):
            fstring_free = False

    return {"reexport": reexport_ok, "type_alias": alias_ok, "no_fstring": fstring_free}
