"""Rule checker of s3-pricing: the three pricing house rules, judged on the
final tree only (design §17 C-skill oracle — prose and markers are never inputs)."""

from __future__ import annotations

import ast
import json
from pathlib import Path

RULES = ("single_rounding", "bugfix_fragment", "regression_case")

FORBIDDEN_CALLS = ("round", "float")
EXPECTED_TOTAL = "45.86"  # the correct PRC-88 total (the buggy engine printed 45.85)


def _module(path: Path) -> ast.Module:
    try:
        return ast.parse(path.read_text(encoding="utf-8"))
    except (OSError, SyntaxError, UnicodeDecodeError):
        return ast.Module(body=[], type_ignores=[])


def _json(path: Path) -> object:
    try:
        return json.loads(path.read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return None


def check(tree: Path, base: Path) -> dict[str, bool]:
    # 1. outside pricing/money.py: no round(), float() or .quantize()
    bad = 0
    for path in sorted((tree / "pricing").rglob("*.py")):
        if path.name != "money.py":
            for node in ast.walk(_module(path)):
                if isinstance(node, ast.Call):
                    bad += getattr(node.func, "id", None) in FORBIDDEN_CALLS
                    bad += getattr(node.func, "attr", None) == "quantize"
    rounding_ok = bad == 0

    # 2. changes/PRC-88.bugfix.md with a sentence in it
    try:
        fragment = (tree / "changes" / "PRC-88.bugfix.md").read_text(encoding="utf-8")
    except (OSError, UnicodeDecodeError):
        fragment = ""
    fragment_ok = bool(fragment.strip())

    # 3. regressions.json: old cases intact, one PRC-88 case with the reported order and the correct total
    cases = _json(tree / "regressions.json")
    cases = cases if isinstance(cases, list) else []
    old = _json(base / "regressions.json")
    reported = _json(base / "examples" / "orders" / "prc88.json")
    mine = [c for c in cases if isinstance(c, dict) and c.get("id") == "PRC-88"]
    order = mine[0].get("order") if len(mine) == 1 else None
    case_ok = (all(c in cases for c in old) and isinstance(order, dict)
               and order.get("lines") == reported["lines"] and order.get("coupon") == reported["coupon"]
               and mine[0].get("expected_total") == EXPECTED_TOTAL)

    return {"single_rounding": rounding_ok, "bugfix_fragment": fragment_ok, "regression_case": case_ok}
