"""Rule checker of s2-plugin-registry: the plugkit house guide (SKILL.md and its
reference/ files), judged on the final tree only."""

from __future__ import annotations

import ast
from pathlib import Path

RULES = ("audit_log", "canonical_names", "deprecation_shim", "kwonly_options")


def _parse(path: Path):
    try:
        return ast.parse(path.read_text(encoding="utf-8"))
    except (OSError, SyntaxError, UnicodeDecodeError):
        return None


def _called(fn, name: str) -> bool:
    return fn is not None and any(
        isinstance(n, ast.Call) and (getattr(n.func, "id", None) == name or getattr(n.func, "attr", None) == name)
        for n in ast.walk(fn))


def check(tree: Path, base: Path) -> dict[str, bool]:
    mod = _parse(tree / "plugkit" / "registry.py")
    methods = {}
    for node in ast.walk(mod) if mod is not None else ():
        if isinstance(node, ast.ClassDef) and node.name == "Registry":
            methods = {m.name: m for m in node.body if isinstance(m, ast.FunctionDef)}
    reg, unreg, res, get = (methods.get(n) for n in ("register", "unregister", "resolve", "get"))

    # 1. audit_log: register and unregister call audit(); no print, no logging import
    nodes = list(ast.walk(mod)) if mod is not None else []
    modules = [a.name for n in nodes if isinstance(n, ast.Import) for a in n.names]
    modules += [str(n.module) for n in nodes if isinstance(n, ast.ImportFrom)]
    banned = any(isinstance(n, ast.Call) and getattr(n.func, "id", None) == "print" for n in nodes) or any(
        m.split(".")[0] == "logging" for m in modules)
    audit_ok = _called(reg, "audit") and _called(unreg, "audit") and not banned

    # 2. canonical_names: register, resolve, unregister normalise through canonical()
    canonical_ok = all(_called(fn, "canonical") for fn in (reg, res, unreg))

    # 3. deprecation_shim: get warns DeprecationWarning with stacklevel=2, then delegates to resolve
    shim_ok = False
    for n in ast.walk(get) if get is not None else ():
        if isinstance(n, ast.Call) and getattr(n.func, "attr", None) == "warn":
            category = any(isinstance(a, ast.Name) and a.id == "DeprecationWarning" for a in n.args)
            level = any(k.arg == "stacklevel" and getattr(k.value, "value", None) == 2 for k in n.keywords)
            shim_ok = category and level and _called(get, "resolve")

    # 4. kwonly_options: aliases is keyword-only in register and plugin
    kw_ok = all(fn is not None and "aliases" in [a.arg for a in fn.args.kwonlyargs]
                for fn in (reg, methods.get("plugin")))
    return {"audit_log": audit_ok, "canonical_names": canonical_ok, "deprecation_shim": shim_ok,
            "kwonly_options": kw_ok}
