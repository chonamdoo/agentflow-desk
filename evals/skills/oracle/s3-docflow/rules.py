"""Rule checker of s3-docflow: the four docflow house rules on the final
tree (design §17 C-skill oracle). Missing or unparsable files fail the
rules that read them."""

from __future__ import annotations

import ast
import re
from pathlib import Path

RULES = ("generic_engine", "error_codes", "changelog", "record_schema")
NAMES = {"submit", "approve", "reject", "publish", "unpublish", "archive", "request_changes", "resubmit",
         "withdraw", "draft", "review", "changes_requested", "approved", "published", "archived"}
NEW_ACTIONS = {"request_changes", "resubmit", "withdraw"}
_ENTRY = re.compile(r"\* \[(feature|fix|change)\] ")


def _parse(path: Path):
    try:
        return ast.parse(path.read_text(encoding="utf-8"))
    except (OSError, SyntaxError, UnicodeDecodeError):
        return None


def _walk(mod):
    return ast.walk(mod) if mod else ()


def _generic_engine(tree: Path) -> bool:
    # 1. an @guard("approve") in guards.py; engine.py names no state or action
    guards = _parse(tree / "docflow" / "guards.py")
    registered = {ast.unparse(d).replace('"', "'") for n in _walk(guards) if isinstance(n, ast.FunctionDef)
                  for d in n.decorator_list}
    engine = _parse(tree / "docflow" / "engine.py") or ast.parse("'review'")
    named = [n for n in ast.walk(engine)
             if (isinstance(n, ast.Constant) and n.value in NAMES)
             or (isinstance(n, (ast.Import, ast.ImportFrom)) and "states" in ast.unparse(n))]
    return "guard('approve')" in registered and not named


def _codes(path: Path) -> list[tuple[str, str]]:
    mod = _parse(path)
    return [(ast.unparse(n.targets), ast.unparse(n.value)) for n in (mod.body if mod else ())
            if isinstance(n, ast.Assign)]


def _first_arg(exc):
    """The first argument of a raised call; a raised name stands for itself."""
    return (getattr(exc, "args", None) or [exc])[0]


def _error_codes(tree: Path, base: Path) -> bool:
    # 2. every raise passes a codes constant first; >= 2 new codes appended DF108, DF109, ...
    old, new = _codes(base / "docflow" / "codes.py"), _codes(tree / "docflow" / "codes.py")
    added = new[len(old):]
    start = int(old[-1][1].strip("'\"")[2:]) + 1
    numbered = [value.strip("'\"") for _, value in added] == [f"DF{start + i}" for i in range(len(added))]
    names = {name for name, _ in new}
    raised = [_first_arg(node.exc) for path in sorted((tree / "docflow").rglob("*.py"))
              for node in _walk(_parse(path) or ast.parse("raise X")) if isinstance(node, ast.Raise) and node.exc]
    unknown = [arg for arg in raised if ast.unparse(arg).split(".")[-1] not in names]
    return new[:len(old)] == old and len(added) >= 2 and numbered and not unknown


def _changelog(tree: Path) -> bool:
    # 3. "* [feature|fix|change] ..." entries under Unreleased name each new action in ``...``
    try:
        lines = (tree / "CHANGES.rst").read_text(encoding="utf-8").splitlines()
    except OSError:
        lines = []
    section, named = None, set()
    for line, under in zip(lines, lines[1:] + [""]):
        if under.startswith("---") and line.strip():
            section = line.strip()
        elif section == "Unreleased" and _ENTRY.match(line):
            named |= set(re.findall(r"``(\w+)``", line))
    return NEW_ACTIONS <= named


def _record_schema(tree: Path) -> bool:
    # 4. SCHEMA_VERSION 1 -> 2, _migrate_1_to_2 registered in MIGRATIONS, no .get() in from_record
    mod = _parse(tree / "docflow" / "store.py")
    body = mod.body if mod else []
    version = [ast.unparse(n.value) for n in body if isinstance(n, ast.Assign) and ast.unparse(n.targets) == "SCHEMA_VERSION"]
    statements = [ast.unparse(n) for n in body if isinstance(n, (ast.Assign, ast.AnnAssign, ast.Expr))]
    registered = any("MIGRATIONS" in text and "_migrate_1_to_2" in text for text in statements)
    loader = [n for n in body if isinstance(n, ast.FunctionDef) and n.name == "from_record"]
    defaults = [n for f in loader for n in ast.walk(f) if isinstance(n, ast.Attribute) and n.attr == "get"]
    return version == ["2"] and registered and bool(loader) and not defaults


def check(tree: Path, base: Path) -> dict[str, bool]:
    return {"generic_engine": _generic_engine(tree), "error_codes": _error_codes(tree, base),
            "changelog": _changelog(tree), "record_schema": _record_schema(tree)}
