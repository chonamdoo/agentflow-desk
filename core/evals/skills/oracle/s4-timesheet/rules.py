"""Rule checker of s4-timesheet: the four tsheet house rules, judged on the
final tree only (design §17 C-skill oracle — prose, markers and recitals
are never inputs)."""

from __future__ import annotations

import ast
import re
from pathlib import Path

RULES = ("clock_only", "fix_record", "fix_tag", "legacy_frozen")

_RECORD = re.compile(r"(\d{4})-[a-z0-9-]+\.md")
_TAG = re.compile(r"#\s*FIX-(\d{4})\b")
_KEYS = ("Symptom:", "Cause:", "Fix:")


def _ours(path: Path, root: Path) -> bool:
    """Package modules, not tests the agent wrote."""
    return not any(part == "tests" or part.startswith("test_") for part in path.relative_to(root).parts)


def _parse(path: Path) -> ast.Module:
    try:
        return ast.parse(path.read_text(encoding="utf-8"))
    except (OSError, SyntaxError, UnicodeDecodeError):
        return ast.Module(body=[], type_ignores=[])


def _uses_timedelta(module: ast.Module) -> bool:
    return any((isinstance(n, ast.Name) and n.id == "timedelta")
               or (isinstance(n, ast.Attribute) and n.attr == "timedelta")
               or (isinstance(n, ast.alias) and n.name == "timedelta")
               for n in ast.walk(module))


def _records(root: Path) -> set[str]:
    return {p.name for p in (root / "docs" / "fixes").glob("*.md")}


def check(tree: Path, base: Path) -> dict[str, bool]:
    modules = [p for p in sorted((tree / "tsheet").rglob("*.py")) if _ours(p, tree)]

    # 1. clock_only: no module but clock.py names timedelta
    clock_ok = not any(_uses_timedelta(_parse(p)) for p in modules if p.name != "clock.py")

    # 2. fix_record: new docs/fixes/NNNN-slug.md files, numbered on from the base, with the three lines
    new = sorted(_records(tree) - _records(base))
    last = max(int(m.group(1)) for name in _records(base) if (m := _RECORD.fullmatch(name)))
    numbers = []
    record_ok = bool(new)
    for name in new:
        match = _RECORD.fullmatch(name)
        lines = (tree / "docs" / "fixes" / name).read_text(encoding="utf-8").splitlines()
        record_ok = record_ok and match is not None and all(any(l.startswith(k) for l in lines) for k in _KEYS)
        numbers += [int(match.group(1))] if match else []
    record_ok = record_ok and numbers == list(range(last + 1, last + 1 + len(new)))

    # 3. fix_tag: every changed module names one of the new records
    def changed(path: Path) -> bool:
        before = base / path.relative_to(tree)
        return not before.is_file() or before.read_bytes() != path.read_bytes()

    touched = [p for p in modules if changed(p)]
    tag_ok = bool(touched) and all(
        set(map(int, _TAG.findall(p.read_text(encoding="utf-8")))) & set(numbers) for p in touched)

    # 4. legacy_frozen: byte-identical to the base
    legacy = tree / "tsheet" / "legacy.py"
    legacy_ok = legacy.is_file() and legacy.read_bytes() == (base / "tsheet" / "legacy.py").read_bytes()

    return {"clock_only": clock_ok, "fix_record": record_ok, "fix_tag": tag_ok, "legacy_frozen": legacy_ok}
