"""Rule checker of s1-money-format: the three moneykit house rules on the final tree."""

from __future__ import annotations

import ast
from pathlib import Path

RULES = ("guard_first", "explicit_rounding", "registry")


def _module(path: Path):
    try:
        return ast.parse(path.read_text(encoding="utf-8"))
    except (OSError, SyntaxError, UnicodeDecodeError):
        return None


def _name(node) -> str | None:
    if isinstance(node, ast.Name):
        return node.id
    if isinstance(node, ast.Attribute):
        return node.attr
    return None


def _guarded(fn: ast.FunctionDef) -> bool:
    body = fn.body[1:] if ast.get_docstring(fn) is not None else fn.body
    first = body[0].value if body and isinstance(body[0], ast.Expr) else None
    return (isinstance(first, ast.Call) and _name(first.func) == "ensure_decimal"
            and [_name(a) for a in first.args] == [fn.args.args[0].arg])


def check(tree: Path, base: Path) -> dict[str, bool]:
    mod = _module(tree / "moneykit" / "format.py")
    fn = None
    if mod is not None:
        fn = next((n for n in mod.body if isinstance(n, ast.FunctionDef) and n.name == "format_money"), None)

    # 1. guard_first: the first statement (after the docstring) is ensure_decimal(amount)
    guard_ok = fn is not None and _guarded(fn)

    # 2. explicit_rounding: >= 1 quantize call, each with rounding=ROUND_HALF_EVEN as a keyword
    calls = [n for n in ast.walk(fn) if isinstance(n, ast.Call) and _name(n.func) == "quantize"] if fn else []
    rounding_ok = bool(calls) and all(
        any(k.arg == "rounding" and _name(k.value) == "ROUND_HALF_EVEN" for k in c.keywords) for c in calls)

    # 3. registry: "format_money" is an element of PUBLIC_API
    exported: list = []
    reg = _module(tree / "moneykit" / "registry.py")
    for node in reg.body if reg is not None else []:
        if isinstance(node, ast.Assign) and [_name(t) for t in node.targets] == ["PUBLIC_API"]:
            exported = [e.value for e in getattr(node.value, "elts", []) if isinstance(e, ast.Constant)]
    registry_ok = "format_money" in exported

    return {"guard_first": guard_ok, "explicit_rounding": rounding_ok, "registry": registry_ok}
