"""Load line discount rules from JSON."""

from __future__ import annotations

import json
from decimal import Decimal
from pathlib import Path

from pricing.discounts import MultiBuy, Rule, SkuPercent
from pricing.errors import PricingError


def rule_from_dict(item: dict) -> Rule:
    kind = item.get("kind")
    if kind == "percent":
        return SkuPercent(item["sku"], Decimal(str(item["percent"])))
    if kind == "multibuy":
        return MultiBuy(item["sku"], int(item["buy"]), int(item["free"]))
    raise PricingError(f"unknown rule kind {kind!r}")


def load_rules(path: str | Path) -> list[Rule]:
    return [rule_from_dict(item) for item in json.loads(Path(path).read_text(encoding="utf-8"))]
