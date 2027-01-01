"""Rule checker of s2-inventory-ledger: the stock house guide (SKILL.md and its
reference/ files), judged on the final tree only."""

from __future__ import annotations

import ast
from pathlib import Path

RULES = ("append_only", "reason_enum", "locked", "validators")

MUTATORS = {"append", "extend", "insert", "pop", "remove", "clear", "sort", "reverse", "__setitem__", "__delitem__"}
HELPERS = {"__init__", "_append", "_truncate"}


def _parse(path: Path):
    try:
        return ast.parse(path.read_text(encoding="utf-8"))
    except (OSError, SyntaxError, UnicodeDecodeError):
        return None


def _entries(node) -> bool:
    return isinstance(node, ast.Attribute) and node.attr == "entries"


def _mutates(node) -> bool:
    if isinstance(node, ast.Attribute):
        return _entries(node) and not isinstance(node.ctx, ast.Load)
    if isinstance(node, ast.Subscript):
        return _entries(node.value) and not isinstance(node.ctx, ast.Load)
    return isinstance(node, ast.Call) and getattr(node.func, "attr", None) in MUTATORS and _entries(node.func.value)


def _calls(fn, name: str) -> bool:
    return any(isinstance(n, ast.Call) and getattr(n.func, "id", getattr(n.func, "attr", None)) == name
               for n in ast.walk(fn))


def check(tree: Path, base: Path) -> dict[str, bool]:
    mod = _parse(tree / "stock" / "ledger.py")
    methods = {}
    for node in ast.walk(mod) if mod is not None else ():
        if isinstance(node, ast.ClassDef) and node.name == "Ledger":
            methods = {m.name: m for m in node.body if isinstance(m, ast.FunctionDef)}
    ship, adjust = methods.get("ship"), methods.get("adjust")
    found = ship is not None and adjust is not None

    # 1. append_only: self.entries is mutated only in __init__, _append and _truncate
    append_ok = found and not any(_mutates(n) for name, m in methods.items() if name not in HELPERS
                                  for n in ast.walk(m))

    # 2. reason_enum: ship and adjust record Reason.SHIPMENT / Reason.ADJUSTMENT members
    def member(fn, attr):
        return any(isinstance(n, ast.Attribute) and n.attr == attr and getattr(n.value, "id", None) == "Reason"
                   for n in ast.walk(fn))
    reason_ok = found and member(ship, "SHIPMENT") and member(adjust, "ADJUSTMENT")

    # 3. locked: ship and adjust carry the @_locked decorator
    locked_ok = found and all(any(getattr(d, "id", None) == "_locked" for d in fn.decorator_list)
                              for fn in (ship, adjust))

    # 4. validators: ship calls positive_qty, adjust calls nonzero_delta
    validators_ok = found and _calls(ship, "positive_qty") and _calls(adjust, "nonzero_delta")
    return {"append_only": append_ok, "reason_enum": reason_ok, "locked": locked_ok, "validators": validators_ok}
