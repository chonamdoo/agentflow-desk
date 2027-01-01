"""Rule checker of s1-semver-compare: the three semkit house rules on the final tree."""

from __future__ import annotations

import ast
from pathlib import Path

RULES = ("deprecation_shim", "version_bump", "order_constants")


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


def _is_warning(call: ast.Call) -> bool:
    category = call.args[1:2] + [k.value for k in call.keywords if k.arg == "category"]
    stacklevel = [k.value for k in call.keywords if k.arg == "stacklevel"]
    return (_name(call.func) == "warn" and [_name(c) for c in category] == ["DeprecationWarning"]
            and [getattr(s, "value", None) for s in stacklevel] == [2])


def _int_literal(node) -> bool:
    if isinstance(node, ast.UnaryOp) and isinstance(node.op, ast.USub):
        node = node.operand
    return isinstance(node, ast.Constant) and type(node.value) is int


def check(tree: Path, base: Path) -> dict[str, bool]:
    mod = _module(tree / "semkit" / "compare.py")
    funcs = {n.name: n for n in mod.body if isinstance(n, ast.FunctionDef)} if mod is not None else {}

    # 1. deprecation_shim: cmp_versions warns (DeprecationWarning, stacklevel=2) and calls compare()
    shim = funcs.get("cmp_versions")
    shim_calls = [n for n in ast.walk(shim) if isinstance(n, ast.Call)] if shim is not None else []
    shim_ok = any(_is_warning(c) for c in shim_calls) and "compare" in [_name(c.func) for c in shim_calls]

    # 2. version_bump: __version__ is exactly "0.4.0"
    init = _module(tree / "semkit" / "__init__.py")
    versions = [n.value.value for n in (init.body if init is not None else [])
                if isinstance(n, ast.Assign) and [_name(t) for t in n.targets] == ["__version__"]
                and isinstance(n.value, ast.Constant)]
    bump_ok = versions == ["0.4.0"]

    # 3. order_constants: no int-literal return in compare.py; compare() exists
    returns = [n.value for f in funcs.values() for n in ast.walk(f) if isinstance(n, ast.Return)]
    order_ok = "compare" in funcs and not any(_int_literal(v) for v in returns)

    return {"deprecation_shim": shim_ok, "version_bump": bump_ok, "order_constants": order_ok}
