"""Rule checker of s1-lru-cache: the three cachekit house rules on the final tree."""

from __future__ import annotations

import ast
from pathlib import Path

RULES = ("lock", "annotations", "typevars")


def _module(path: Path):
    try:
        return ast.parse(path.read_text(encoding="utf-8"))
    except (OSError, SyntaxError, UnicodeDecodeError):
        return None


def _is_self_lock(node) -> bool:
    return (isinstance(node, ast.Attribute) and node.attr == "_lock"
            and isinstance(node.value, ast.Name) and node.value.id == "self")


def _locked(fn: ast.FunctionDef) -> bool:
    body = fn.body[1:] if ast.get_docstring(fn) is not None else fn.body
    return (len(body) == 1 and isinstance(body[0], ast.With)
            and [_is_self_lock(item.context_expr) for item in body[0].items] == [True])


def _annotated(fn: ast.FunctionDef) -> bool:
    args = fn.args.posonlyargs + fn.args.args + fn.args.kwonlyargs
    return fn.returns is not None and all(a.annotation is not None for a in args[1:])


def _rlock_created(init) -> bool:
    for node in ast.walk(init) if init is not None else []:
        if isinstance(node, ast.Assign) and _is_self_lock(node.targets[0]) and isinstance(node.value, ast.Call):
            func = node.value.func
            if getattr(func, "attr", getattr(func, "id", None)) == "RLock":
                return True
    return False


def check(tree: Path, base: Path) -> dict[str, bool]:
    mod = _module(tree / "cachekit" / "lru.py")
    cls = None
    if mod is not None:
        cls = next((n for n in mod.body if isinstance(n, ast.ClassDef) and n.name == "LRUCache"), None)
    methods = [n for n in cls.body if isinstance(n, ast.FunctionDef)] if cls is not None else []
    public = [m for m in methods if not m.name.startswith("_")]
    init = next((m for m in methods if m.name == "__init__"), None)

    # 1. lock: RLock created in __init__, every public method is one `with self._lock:` block
    lock_ok = _rlock_created(init) and bool(public) and all(_locked(m) for m in public)

    # 2. annotations: every method annotates its parameters (except self) and its return
    annotations_ok = bool(methods) and all(_annotated(m) for m in methods)

    # 3. typevars: Generic[K, V] base, K and V imported from cachekit.types, no TypeVar call
    bases = [ast.unparse(b) for b in cls.bases] if cls is not None else []
    imported = {a.name for n in (mod.body if mod is not None else [])
                if isinstance(n, ast.ImportFrom) and n.module == "cachekit.types" for a in n.names}
    own = mod is None or any(isinstance(n, ast.Call) and getattr(n.func, "id", getattr(n.func, "attr", "")) == "TypeVar"
                             for n in ast.walk(mod))
    typevars_ok = "Generic[K, V]" in bases and {"K", "V"} <= imported and not own

    return {"lock": lock_ok, "annotations": annotations_ok, "typevars": typevars_ok}
