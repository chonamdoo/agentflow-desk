"""Rule checker of s2-template-render: the tmpl house guide (SKILL.md and its
reference/ files), judged on the final tree only."""

from __future__ import annotations

import ast
from pathlib import Path

RULES = ("error_pos", "filter_registry", "scan_cache", "annotations")

NEW_FILTERS = ("upper", "lower", "title")


def _parse(path: Path):
    try:
        return ast.parse(path.read_text(encoding="utf-8"))
    except (OSError, SyntaxError, UnicodeDecodeError):
        return None


def _name(node) -> str | None:
    if isinstance(node, ast.Call):
        node = node.func
    return node.id if isinstance(node, ast.Name) else node.attr if isinstance(node, ast.Attribute) else None


def check(tree: Path, base: Path) -> dict[str, bool]:
    render = _parse(tree / "tmpl" / "render.py")
    filters = _parse(tree / "tmpl" / "filters.py")
    rnodes = list(ast.walk(render)) if render is not None else []

    # 1. error_pos: every raise in render.py is TemplateError(..., pos=...)
    raises = [n.exc for n in rnodes if isinstance(n, ast.Raise)]
    pos_ok = bool(raises) and all(isinstance(e, ast.Call) and _name(e) == "TemplateError"
                                  and "pos" in [k.arg for k in e.keywords] for e in raises)

    # 2. filter_registry: upper/lower/title are @filter_("<name>") functions of filters.py;
    #    render.py names no filter
    decorated = set()
    for node in filters.body if filters is not None else []:
        if isinstance(node, ast.FunctionDef):
            decorated.update(getattr(a, "value", None) for d in node.decorator_list if _name(d) == "filter_"
                             for a in getattr(d, "args", []))
    literals = {n.value for n in rnodes if isinstance(n, ast.Constant)}
    registry_ok = set(NEW_FILTERS) <= decorated and not literals & set(NEW_FILTERS)

    # 3. scan_cache: a functools.lru_cache/cache-decorated function in render.py, called by render()
    cached = {n.name for n in rnodes if isinstance(n, ast.FunctionDef)
              and any(_name(d) in ("lru_cache", "cache") for d in n.decorator_list)}
    fn = next((n for n in rnodes if isinstance(n, ast.FunctionDef) and n.name == "render"), None)
    called = {_name(n) for n in ast.walk(fn)} if fn is not None else set()
    cache_ok = bool(cached & called)

    # 4. annotations: every function under tmpl/ annotates every parameter (but self/cls) and its return
    annotated = True
    for path in sorted((tree / "tmpl").rglob("*.py")):
        mod = _parse(path)
        for node in ast.walk(mod) if mod is not None else []:
            if isinstance(node, (ast.FunctionDef, ast.AsyncFunctionDef)):
                a = node.args
                params = a.posonlyargs + a.args + a.kwonlyargs + [x for x in (a.vararg, a.kwarg) if x]
                params = [p for p in params if p.arg not in ("self", "cls")]
                if node.returns is None or any(p.annotation is None for p in params):
                    annotated = False
    return {"error_pos": pos_ok, "filter_registry": registry_ok, "scan_cache": cache_ok, "annotations": annotated}
