"""Rule checker of s2-units-table: the unitconv house guide (SKILL.md and its
reference/ files), judged on the final tree only."""

from __future__ import annotations

import ast
from pathlib import Path

RULES = ("ascending_order", "source_comment", "table_version")

SOURCE = "# src: NIST SP 811 B."


def _table(path: Path):
    """(source lines, TABLE_VERSION node, {dimension: [(symbol, factor, lineno)]}) of a table.py."""
    try:
        text = path.read_text(encoding="utf-8")
        mod = ast.parse(text)
    except (OSError, SyntaxError, UnicodeDecodeError):
        return [], None, {}
    version, factors = None, {}
    for node in mod.body:
        target = node.target if isinstance(node, ast.AnnAssign) else node.targets[0] if isinstance(node, ast.Assign) else None
        name = getattr(target, "id", None)
        if name == "TABLE_VERSION":
            version = node.value
        if name == "FACTORS" and isinstance(node.value, ast.Dict):
            for dim, inner in zip(node.value.keys, node.value.values):
                factors[dim.value] = [(k.value, v.value, k.lineno) for k, v in zip(inner.keys, inner.values)]
    return text.splitlines(), version, factors


def check(tree: Path, base: Path) -> dict[str, bool]:
    lines, version, factors = _table(tree / "unitconv" / "table.py")
    _, base_version, base_factors = _table(base / "unitconv" / "table.py")
    known = {sym for entries in base_factors.values() for sym, _, _ in entries}

    # 1. ascending_order: within each dimension, factors strictly increase
    order_ok = bool(factors) and all(a[1] < b[1] for entries in factors.values() for a, b in zip(entries, entries[1:]))

    # 2. source_comment: every new unit's own line carries "# src: NIST SP 811 B.<n>"
    new = [(sym, line) for entries in factors.values() for sym, _, line in entries if sym not in known]
    source_ok = bool(new) and all(SOURCE in lines[line - 1] for _, line in new)

    # 3. table_version: an int literal, exactly one more than the base's
    version_ok = (isinstance(version, ast.Constant) and type(version.value) is int
                  and version.value == base_version.value + 1)
    return {"ascending_order": order_ok, "source_comment": source_ok, "table_version": version_ok}
