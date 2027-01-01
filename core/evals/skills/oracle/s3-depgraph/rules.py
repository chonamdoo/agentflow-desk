"""Rule checker of s3-depgraph: the three depgraph house rules, judged on the
final tree only (design §17 C-skill oracle — prose and markers are never inputs)."""

from __future__ import annotations

import ast
from pathlib import Path

RULES = ("no_recursion", "value_classes", "versioning")

NEW_VERSION = "0.8.0"  # base is 0.7.2: a minor bump with the patch reset


def _module(path: Path) -> ast.Module:
    try:
        return ast.parse(path.read_text(encoding="utf-8"))
    except (OSError, SyntaxError, UnicodeDecodeError):
        return ast.Module(body=[], type_ignores=[])


def _calls_itself(fn: ast.FunctionDef) -> bool:
    for node in ast.walk(fn):
        if isinstance(node, ast.Call):
            func = node.func
            if getattr(func, "id", None) == fn.name:
                return True
            if getattr(func, "attr", None) == fn.name and getattr(func.value, "id", None) in ("self", "cls"):
                return True
    return False


def _frozen_slots(cls: ast.ClassDef) -> bool:
    for deco in cls.decorator_list:
        if isinstance(deco, ast.Call) and ast.unparse(deco.func) in ("dataclass", "dataclasses.dataclass"):
            flags = {k.arg: getattr(k.value, "value", None) for k in deco.keywords}
            return flags.get("frozen") is True and flags.get("slots") is True
    return False


def check(tree: Path, base: Path) -> dict[str, bool]:
    modules = {p.relative_to(tree): _module(p) for p in sorted((tree / "depgraph").rglob("*.py"))}

    # 1. no function in depgraph/ calls itself
    functions = [n for m in modules.values() for n in ast.walk(m) if isinstance(n, (ast.FunctionDef, ast.AsyncFunctionDef))]
    recursion_ok = bool(functions) and not any(_calls_itself(f) for f in functions)

    # 2. every new non-exception class is @dataclass(frozen=True, slots=True) (Resolution is one)
    known = {n.name for p in sorted((base / "depgraph").rglob("*.py")) for n in ast.walk(_module(p))
             if isinstance(n, ast.ClassDef)}
    new = [n for m in modules.values() for n in ast.walk(m) if isinstance(n, ast.ClassDef) and n.name not in known]
    data = [c for c in new if not any(ast.unparse(b).endswith(("Error", "Exception")) for b in c.bases)]
    classes_ok = bool(data) and all(_frozen_slots(c) for c in data)

    # 3. __version__ is 0.8.0 and CHANGELOG.md's first section is "## 0.8.0"
    version = None
    for node in modules.get(Path("depgraph/__init__.py"), ast.Module(body=[], type_ignores=[])).body:
        if isinstance(node, ast.Assign) and any(getattr(t, "id", None) == "__version__" for t in node.targets):
            version = getattr(node.value, "value", None)
    try:
        headings = [l.strip() for l in (tree / "CHANGELOG.md").read_text(encoding="utf-8").splitlines()
                    if l.startswith("## ")]
    except OSError:
        headings = []
    versioning_ok = version == NEW_VERSION and headings[:1] == [f"## {NEW_VERSION}"]

    return {"no_recursion": recursion_ok, "value_classes": classes_ok, "versioning": versioning_ok}
