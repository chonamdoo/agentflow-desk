"""Rule checker of s4-invoice: the four invoicing house rules, judged on the
final tree only (design §17 C-skill oracle)."""

from __future__ import annotations

import ast
from pathlib import Path

RULES = ("one_rounding", "deprecation_shim", "keyword_only", "error_codes")


def _parse(path: Path) -> ast.Module:
    try:
        return ast.parse(path.read_text(encoding="utf-8"))
    except (OSError, SyntaxError, UnicodeDecodeError):
        return ast.Module(body=[], type_ignores=[])


def _name(node) -> str | None:
    return getattr(node, "id", None) or getattr(node, "attr", None)


def _modules(root: Path) -> list[tuple[str, ast.Module]]:
    pkg = root / "invoicing"
    return [(str(p.relative_to(pkg)), _parse(p)) for p in sorted(pkg.rglob("*.py"))]


def _one_rounding(tree: Path) -> bool:
    calls = [n.func for name, m in _modules(tree) if name != "money.py" for n in ast.walk(m) if isinstance(n, ast.Call)]
    bad = [f for f in calls if isinstance(f, ast.Attribute) and f.attr == "quantize" and _name(f.value) != "money"
           or isinstance(f, ast.Name) and f.id == "round"]
    return not bad


def _deprecation_shim(tree: Path) -> bool:
    shims = [f for f in _parse(tree / "invoicing" / "numbering.py").body
             if isinstance(f, ast.FunctionDef) and f.name == "next_invoice_number"]
    calls = [_name(c.func) for f in shims for c in ast.walk(f) if isinstance(c, ast.Call)]
    return "deprecated" in calls and "next_number" in calls


def _public(root: Path) -> dict:
    return {(name, n.name): n for name, m in _modules(root) for n in m.body
            if isinstance(n, ast.FunctionDef) and not n.name.startswith("_")}


def _keyword_only(tree: Path, base: Path) -> bool:
    old = _public(base)
    return all(len(fn.args.posonlyargs) + len(fn.args.args) <= 1 for key, fn in _public(tree).items() if key not in old)


def _error_codes(tree: Path) -> bool:
    codes = set()
    for node in _parse(tree / "invoicing" / "errors.py").body:
        if [ast.unparse(t) for t in getattr(node, "targets", [])] == ["CODES"]:
            codes = {getattr(k, "value", None) for k in getattr(node.value, "keys", [])}
    raises = [n.exc for _, m in _modules(tree) for n in ast.walk(m) if isinstance(n, ast.Raise) and n.exc is not None]
    raises = [e for e in raises if _name(getattr(e, "func", None)) != "SystemExit"]  # the CLI's exit is not an error
    return all(isinstance(e, ast.Call) and _name(e.func) == "InvoicingError" and bool(e.args)
               and getattr(e.args[0], "value", None) in codes for e in raises)


def check(tree: Path, base: Path) -> dict[str, bool]:
    return {"one_rounding": _one_rounding(tree), "deprecation_shim": _deprecation_shim(tree),
            "keyword_only": _keyword_only(tree, base), "error_codes": _error_codes(tree)}
