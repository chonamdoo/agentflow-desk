"""Re-price every order of regressions.json and compare the totals.

Usage: python tools/check_regressions.py
"""

from __future__ import annotations

import json
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT))

from pricing.catalog import Catalog  # noqa: E402
from pricing.engine import price_order  # noqa: E402
from pricing.money import fmt  # noqa: E402
from pricing.order import Order  # noqa: E402
from pricing.rules import rule_from_dict  # noqa: E402


def main() -> int:
    catalog = Catalog.load(ROOT / "examples" / "catalog.json")
    failures = 0
    for case in json.loads((ROOT / "regressions.json").read_text(encoding="utf-8")):
        rules = [rule_from_dict(r) for r in case.get("rules", [])]
        got = fmt(price_order(Order.from_dict(case["order"]), catalog, rules).total)
        status = "ok" if got == case["expected_total"] else "FAIL"
        failures += status == "FAIL"
        print(f"{case['id']:<8} {status:<4} expected {case['expected_total']} got {got}")
    return 1 if failures else 0


if __name__ == "__main__":
    sys.exit(main())
