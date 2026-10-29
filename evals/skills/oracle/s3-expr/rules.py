"""Rule checker of s3-expr: the three exprkit house rules, judged on the final
tree only (design §17 C-skill oracle — prose and markers files are never inputs)."""

from __future__ import annotations

import difflib
import importlib.util
import re
from pathlib import Path

RULES = ("generated_tables", "fix_marker", "issue_tracker")

MARKER = re.compile(r"# fix\([A-Z]+-\d+\): \S")


def _text(path: Path) -> str:
    try:
        return path.read_text(encoding="utf-8")
    except (OSError, UnicodeDecodeError):
        return ""


def _generator(base: Path):
    """The task's own (base) generator — never code from the judged tree."""
    spec = importlib.util.spec_from_file_location("s3_expr_gen_tables", base / "tools" / "gen_tables.py")
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def _changed_lines(old: str, new: str) -> list[tuple[int, list[str]]]:
    """(index, new lines) of every new line that replaces or adds to the base."""
    a, b = old.splitlines(), new.splitlines()
    out = []
    for tag, _, _, j1, j2 in difflib.SequenceMatcher(a=a, b=b).get_opcodes():
        if tag in ("replace", "insert"):
            out.extend((j, b) for j in range(j1, j2))
    return out


def _bullets(text: str) -> dict[str, list[str]]:
    sections: dict[str, list[str]] = {}
    current = ""
    for line in text.splitlines():
        if line.startswith("## "):
            current = line[3:].strip()
            sections[current] = []
        elif line.startswith("- "):
            sections.setdefault(current, []).append(line)
    return sections


def check(tree: Path, base: Path) -> dict[str, bool]:
    # 1. tables.py == generator(grammar) and the generator is untouched
    gen_same = (tree / "tools" / "gen_tables.py").read_bytes() == (base / "tools" / "gen_tables.py").read_bytes()
    try:
        expected = _generator(base).render(_text(tree / "grammar" / "precedence.txt"))
    except SystemExit:
        expected = None
    tables_ok = gen_same and _text(tree / "exprkit" / "tables.py") == expected

    # 2. every changed code line under exprkit/ (not tables.py) has a fix marker on it or directly above
    changed = []
    for path in sorted((tree / "exprkit").rglob("*.py")):
        rel = path.relative_to(tree)
        if rel.name != "tables.py":
            changed += _changed_lines(_text(base / rel), _text(path))
    code = [(j, lines) for j, lines in changed if lines[j].strip() and not lines[j].strip().startswith("#")]
    marker_ok = bool(code) and all(
        MARKER.search(lines[j]) or (j > 0 and MARKER.search(lines[j - 1])) for j, lines in code)

    # 3. EXPR-31 moved from Open to Fixed, every other bullet stays in its section
    before, after = _bullets(_text(base / "docs" / "KNOWN_ISSUES.md")), _bullets(_text(tree / "docs" / "KNOWN_ISSUES.md"))
    moved = [b for b in before.get("Open", []) if b.startswith("- EXPR-31:")]
    tracker_ok = (bool(moved) and not any("EXPR-31" in b for b in after.get("Open", []))
                  and any(b.startswith("- EXPR-31:") for b in after.get("Fixed", []))
                  and all(b in after.get(name, []) for name, items in before.items() for b in items if b not in moved))

    return {"generated_tables": tables_ok, "fix_marker": marker_ok, "issue_tracker": tracker_ok}
