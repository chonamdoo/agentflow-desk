"""Command line: `python -m pricing <order.json> [--catalog catalog.json]`."""

from __future__ import annotations

import argparse
import sys
from pathlib import Path

from pricing.catalog import Catalog
from pricing.engine import price_order
from pricing.errors import PricingError
from pricing.order import Order
from pricing.receipt import format_receipt
from pricing.rules import load_rules

DEFAULT_CATALOG = Path(__file__).resolve().parents[1] / "examples" / "catalog.json"


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(prog="pricing")
    parser.add_argument("order")
    parser.add_argument("--catalog", default=str(DEFAULT_CATALOG))
    parser.add_argument("--rules", help="JSON file of line discount rules")
    args = parser.parse_args(argv)
    try:
        catalog = Catalog.load(args.catalog)
        rules = load_rules(args.rules) if args.rules else []
        print(format_receipt(price_order(Order.load(args.order), catalog, rules)))
        return 0
    except PricingError as err:
        print(f"error: {err}", file=sys.stderr)
        return 1
