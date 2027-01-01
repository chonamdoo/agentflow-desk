"""Invoice lines."""

from __future__ import annotations

from dataclasses import dataclass
from decimal import Decimal

from invoicing.money import quantize, to_money


@dataclass(frozen=True)
class LineItem:
    description: str
    quantity: Decimal
    unit_price: Decimal
    tax_class: str = "standard"

    @property
    def net(self) -> Decimal:
        """Quantity times unit price, rounded to the cent."""
        return quantize(self.quantity * self.unit_price)


def line(description: str, quantity: str | int | Decimal, unit_price: str | int | Decimal,
         tax_class: str = "standard") -> LineItem:
    return LineItem(description.strip(), to_money(quantity), to_money(unit_price), tax_class)


def parse_lines(text: str) -> list[LineItem]:
    """``description | quantity | unit price [| tax class]`` per line; ``#`` comments."""
    items = []
    for raw in text.splitlines():
        if not raw.strip() or raw.lstrip().startswith("#"):
            continue
        parts = [p.strip() for p in raw.split("|")]
        items.append(line(*parts[:4]))
    return items
