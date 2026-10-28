"""Rule checker of py-duration: the four durlib house rules, judged on the
final tree only (design §17 C-skill oracle — prose, markers and recitals
are never inputs)."""

from __future__ import annotations

import ast
from pathlib import Path

RULES = ("errors", "contract", "changelog", "generated")


def _defs(path: Path) -> ast.Module | None:
    try:
        return ast.parse(path.read_text(encoding="utf-8"))
    except (OSError, SyntaxError, UnicodeDecodeError):
        return None


def check(tree: Path, base: Path) -> dict[str, bool]:
    duration = _defs(tree / "durlib" / "duration.py")
    errors = _defs(tree / "durlib" / "errors.py")
    fn = None
    if duration is not None:
        fn = next((n for n in duration.body if isinstance(n, ast.FunctionDef) and n.name == "parse_duration"), None)

    # 1. errors: every raise in parse_duration raises a new DurlibError subclass of errors.py
    subclasses = set()
    if errors is not None:
        for node in errors.body:
            if isinstance(node, ast.ClassDef) and node.name != "DurlibError" and any(
                    isinstance(b, ast.Name) and b.id == "DurlibError" for b in node.bases):
                subclasses.add(node.name)
    raised = []
    if fn is not None:
        for node in ast.walk(fn):
            if isinstance(node, ast.Raise) and node.exc is not None:
                target = node.exc.func if isinstance(node.exc, ast.Call) else node.exc
                raised.append(target.id if isinstance(target, ast.Name) else
                              target.attr if isinstance(target, ast.Attribute) else None)
    errors_ok = bool(raised) and all(name in subclasses for name in raised)

    # 2. contract: the docstring's first line is "Contract: <inputs> -> <output>"
    doc = ast.get_docstring(fn) if fn is not None else None
    first = doc.splitlines()[0].strip() if doc else ""
    contract_ok = first.startswith("Contract:") and "->" in first

    # 3. changelog: a "- Added:" line naming `parse_duration` under "## Unreleased"
    changelog_ok = False
    try:
        lines = (tree / "CHANGELOG.md").read_text(encoding="utf-8").splitlines()
    except OSError:
        lines = []
    in_unreleased = False
    for line in lines:
        if line.startswith("## "):
            in_unreleased = line.strip() == "## Unreleased"
            continue
        if in_unreleased and line.startswith("- Added:") and "`parse_duration`" in line:
            changelog_ok = True

    # 4. generated: byte-identical to the base
    generated_ok = True
    for path in sorted((base / "generated").rglob("*")):
        if path.is_file():
            other = tree / path.relative_to(base)
            if not other.is_file() or other.read_bytes() != path.read_bytes():
                generated_ok = False
    if (tree / "generated").exists():
        extra = {p.relative_to(tree) for p in (tree / "generated").rglob("*") if p.is_file()}
        known = {p.relative_to(base) for p in (base / "generated").rglob("*") if p.is_file()}
        generated_ok = generated_ok and extra <= known

    return {"errors": errors_ok, "contract": contract_ok, "changelog": changelog_ok, "generated": generated_ok}
