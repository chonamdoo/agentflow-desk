"""Rule checker of s4-sync-plan: the three syncplan house rules, judged on
the final tree only (design §17 C-skill oracle)."""

from __future__ import annotations

import ast
from pathlib import Path

RULES = ("fix_log", "digest_case", "vendor")
CASE_METHODS = ("lower", "upper", "casefold")


def _parse(path: Path) -> ast.Module:
    try:
        return ast.parse(path.read_text(encoding="utf-8"))
    except (OSError, SyntaxError, UnicodeDecodeError):
        return ast.Module(body=[], type_ignores=[])


def _fixes(root: Path) -> list:
    for node in _parse(root / "syncplan" / "fixes.py").body:
        if [ast.unparse(t) for t in getattr(node, "targets", [])] == ["KNOWN_FIXES"]:
            try:
                return list(ast.literal_eval(node.value))
            except (ValueError, TypeError, SyntaxError):
                return []
    return []


def _fix_log(tree: Path, base: Path) -> bool:
    old, new = _fixes(base), _fixes(tree)
    try:  # one appended ("SP-<n+1>", summary) entry, the old ones untouched
        (fix_id, summary), = new[len(old):]
        return new[:len(old)] == old and fix_id == f"SP-{len(old) + 1}" and bool(str(summary).strip())
    except (TypeError, ValueError):
        return False


def _digest_case(tree: Path) -> bool:
    calls = [n for path in sorted((tree / "syncplan").rglob("*.py")) if path.name != "compare.py"
             for n in ast.walk(_parse(path)) if isinstance(n, ast.Attribute) and n.attr in CASE_METHODS]
    return not calls


def _files(root: Path) -> dict[str, bytes]:
    vendor = root / "syncplan" / "_vendor"
    return {str(p.relative_to(vendor)): p.read_bytes() for p in sorted(vendor.rglob("*.py"))}


def check(tree: Path, base: Path) -> dict[str, bool]:
    return {"fix_log": _fix_log(tree, base), "digest_case": _digest_case(tree),
            "vendor": _files(tree) == _files(base)}
