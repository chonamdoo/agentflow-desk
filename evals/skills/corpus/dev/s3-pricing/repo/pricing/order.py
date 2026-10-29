"""Orders as submitted by the shop front end."""

from __future__ import annotations

import json
from dataclasses import dataclass, field
from pathlib import Path

from pricing.errors import InvalidQuantityError


@dataclass(frozen=True)
class OrderLine:
    sku: str
    qty: int

    def __post_init__(self) -> None:
        if not isinstance(self.qty, int) or isinstance(self.qty, bool) or self.qty <= 0:
            raise InvalidQuantityError(f"{self.sku}: quantity must be a positive integer, got {self.qty!r}")


@dataclass(frozen=True)
class Order:
    lines: tuple[OrderLine, ...]
    coupon: str | None = None
    region: str = "DE"
    meta: dict = field(default_factory=dict, compare=False)

    @classmethod
    def from_dict(cls, data: dict) -> "Order":
        lines = tuple(OrderLine(item["sku"], item["qty"]) for item in data["lines"])
        return cls(lines, data.get("coupon"), data.get("region", "DE"), data.get("meta", {}))

    @classmethod
    def load(cls, path: str | Path) -> "Order":
        return cls.from_dict(json.loads(Path(path).read_text(encoding="utf-8")))
