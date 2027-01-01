"""Products and the catalog."""

from __future__ import annotations

import json
from dataclasses import dataclass
from decimal import Decimal
from pathlib import Path

from pricing.errors import PricingError, UnknownSkuError
from pricing.money import to_money

TAX_CATEGORIES = ("standard", "reduced", "zero")


@dataclass(frozen=True)
class Product:
    sku: str
    name: str
    unit_price: Decimal
    tax_category: str = "standard"

    def __post_init__(self) -> None:
        if self.tax_category not in TAX_CATEGORIES:
            raise PricingError(f"{self.sku}: unknown tax category {self.tax_category!r}")
        if self.unit_price < 0:
            raise PricingError(f"{self.sku}: negative price")


class Catalog:
    def __init__(self, products: list[Product]):
        self._products = {p.sku: p for p in products}

    def __getitem__(self, sku: str) -> Product:
        try:
            return self._products[sku]
        except KeyError:
            raise UnknownSkuError(f"unknown SKU {sku!r}") from None

    def __contains__(self, sku: object) -> bool:
        return sku in self._products

    def skus(self) -> list[str]:
        return sorted(self._products)

    @classmethod
    def from_dict(cls, data: dict) -> "Catalog":
        return cls([Product(sku, item["name"], to_money(item["price"]), item.get("tax", "standard"))
                    for sku, item in data.items()])

    @classmethod
    def load(cls, path: str | Path) -> "Catalog":
        return cls.from_dict(json.loads(Path(path).read_text(encoding="utf-8")))
