"""Rule checker of s4-bracket: the four bracket house rules, judged on the
final tree only (design §17 C-skill oracle)."""

from __future__ import annotations

import ast
import re
from pathlib import Path

RULES = ("seeding_home", "no_recursion", "labels", "format_docs")
TITLE_WORDS = ("final", "round of")


def _parse(path: Path) -> ast.Module:
    try:
        return ast.parse(path.read_text(encoding="utf-8"))
    except (OSError, SyntaxError, UnicodeDecodeError):
        return ast.Module(body=[], type_ignores=[])


def _name(node) -> str | None:
    return getattr(node, "id", None) or getattr(node, "attr", None)


def _modules(tree: Path) -> list[tuple[Path, ast.Module]]:
    return [(p, _parse(p)) for p in sorted((tree / "bracket").rglob("*.py"))]


def _defs(path: Path) -> set[str]:
    return {n.name for n in _parse(path).body if isinstance(n, ast.FunctionDef)}


def _seeding_home(tree: Path, base: Path) -> bool:
    new = {n for n in _defs(tree / "bracket" / "seeding.py") if not n.startswith("_")} - _defs(base / "bracket" / "seeding.py")
    module = _parse(tree / "bracket" / "formats" / "single_elim.py")
    used = [a.name for n in ast.walk(module) if isinstance(n, ast.ImportFrom) and n.module == "bracket.seeding" for a in n.names]
    used += [n.attr for n in ast.walk(module) if isinstance(n, ast.Attribute) and _name(n.value) == "seeding"]
    return bool(new & set(used)) and not [n for n in used if n.startswith("_")]


def _no_recursion(tree: Path) -> bool:
    functions = [n for _, m in _modules(tree) for n in ast.walk(m) if isinstance(n, (ast.FunctionDef, ast.AsyncFunctionDef))]
    calls = [(f, c.func) for f in functions for c in ast.walk(f) if isinstance(c, ast.Call)]
    direct = [f for f, func in calls if isinstance(func, ast.Name) and func.id == f.name]
    method = [f for f, func in calls if isinstance(func, ast.Attribute) and func.attr == f.name
              and _name(func.value) in ("self", "cls")]
    return not direct and not method


def _labels(tree: Path) -> bool:
    bad = []
    for path, module in _modules(tree):
        docstrings = {id(n.value) for n in ast.walk(module) if isinstance(n, ast.Expr)}
        bad += [n for n in ast.walk(module) if path.name != "labels.py" and isinstance(n, ast.Constant)
                and isinstance(n.value, str) and id(n) not in docstrings
                and any(word in n.value.lower() for word in TITLE_WORDS)]
    return not bad


def _format_docs(tree: Path) -> bool:
    registered = {"single-elimination"} | {
        getattr(a, "value", None) for p in sorted((tree / "bracket" / "formats").glob("*.py"))
        for n in ast.walk(_parse(p)) if isinstance(n, ast.Call) and _name(n.func) == "register" for a in n.args}
    try:
        text = (tree / "docs" / "FORMATS.md").read_text(encoding="utf-8")
    except (OSError, UnicodeDecodeError):
        text = ""
    sections: dict[str, list[str]] = {}
    current = None
    for line in text.splitlines():
        if line.startswith("## "):
            current = line[3:].strip()
            sections[current] = []
        elif current is not None:
            sections[current].append(line.strip())
    return all(any(re.fullmatch(r"Min players: \d+", line) for line in sections.get(name, [])) for name in registered)


def check(tree: Path, base: Path) -> dict[str, bool]:
    return {"seeding_home": _seeding_home(tree, base), "no_recursion": _no_recursion(tree),
            "labels": _labels(tree), "format_docs": _format_docs(tree)}
