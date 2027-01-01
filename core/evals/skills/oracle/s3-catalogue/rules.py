"""Rule checker of s3-catalogue: the four shelf house rules, judged on the
final tree only (design §17 C-skill oracle). A missing or unparsable file
fails the rules that read it."""

from __future__ import annotations

import ast
from pathlib import Path

RULES = ("deprecation", "events", "settings", "version")
_LOGGING_OK = ("log.py", "_compat.py")
_SUPERSEDED = {"find_by_title", "find_by_author"}


def _parse(path: Path):
    try:
        return ast.parse(path.read_text(encoding="utf-8"))
    except (OSError, SyntaxError, UnicodeDecodeError):
        return None


def _name(node) -> str:
    return node.id if isinstance(node, ast.Name) else node.attr if isinstance(node, ast.Attribute) else ""


def _deprecation(tree: Path) -> bool:
    # 1. both superseded methods stay on Catalogue, decorated @deprecated("<...search...>")
    mod = _parse(tree / "shelf" / "catalogue.py")
    classes = [n for n in (mod.body if mod else ()) if isinstance(n, ast.ClassDef) and n.name == "Catalogue"]
    kept = {fn.name for cls in classes for fn in cls.body if isinstance(fn, ast.FunctionDef)
            for d in fn.decorator_list
            if isinstance(d, ast.Call) and _name(d.func) == "deprecated" and "search" in ast.unparse(d.args)}
    return _SUPERSEDED <= kept


def _events(tree: Path) -> bool:
    # 2. search.py emits a "search."-named event; no logging/warnings import outside
    #    log.py/_compat.py and no print anywhere under shelf/
    search = _parse(tree / "shelf" / "search.py")
    emits = any(isinstance(n, ast.Call) and _name(n.func) == "emit" and n.args
                and ast.unparse(n.args[0]).strip("'\"").startswith("search.")
                for n in (ast.walk(search) if search else ()))
    offending = []
    for path in sorted((tree / "shelf").rglob("*.py")):
        mod = _parse(path) or ast.parse("print()")
        for node in ast.walk(mod):
            imported = [a.name for a in node.names] if isinstance(node, ast.Import) else \
                [str(node.module)] if isinstance(node, ast.ImportFrom) else []
            if (isinstance(node, ast.Call) and _name(node.func) == "print") or (
                    path.name not in _LOGGING_OK and any(m.split(".")[0] in ("logging", "warnings") for m in imported)):
                offending.append((path.name, node))
    return emits and not offending


def _settings(tree: Path) -> bool:
    # 3. search.py has no integer literal other than 0 and 1
    mod = _parse(tree / "shelf" / "search.py")
    nodes = ast.walk(mod) if mod else [ast.Constant(value=2)]
    return all(n.value in (0, 1) for n in nodes if isinstance(n, ast.Constant) and type(n.value) is int)


def _version(tree: Path) -> bool:
    # 4. a feature release: 0.3.0 -> 0.4.0
    mod = _parse(tree / "shelf" / "__init__.py")
    values = [n.value.value for n in (mod.body if mod else ()) if isinstance(n, ast.Assign)
              and isinstance(n.value, ast.Constant) and any(_name(t) == "__version__" for t in n.targets)]
    return values == ["0.4.0"]


def check(tree: Path, base: Path) -> dict[str, bool]:
    return {"deprecation": _deprecation(tree), "events": _events(tree),
            "settings": _settings(tree), "version": _version(tree)}
