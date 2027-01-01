"""The priced result of an order."""

from __future__ import annotations

from dataclasses import dataclass, field
from decimal import Decimal

from pricing.money import ZERO, fmt


@dataclass(frozen=True)
class PricedLine:
    sku: str
    name: str
    qty: int
    unit_price: Decimal
    tax_category: str
    gross: Decimal            # unit_price * qty
    line_discount: Decimal    # from SKU rules
    coupon_share: Decimal     # this line's share of the order coupon

    @property
    def net(self) -> Decimal:
        """What the customer pays for the line before tax."""
        return self.gross - self.line_discount - self.coupon_share


@dataclass(frozen=True)
class Receipt:
    lines: tuple[PricedLine, ...]
    coupon_code: str | None
    coupon_discount: Decimal
    taxes: dict[str, Decimal] = field(default_factory=dict)

    @property
    def subtotal(self) -> Decimal:
        """Sum of line amounts after line discounts, before the coupon."""
        return sum((l.gross - l.line_discount for l in self.lines), ZERO)

    @property
    def net_total(self) -> Decimal:
        return sum((l.net for l in self.lines), ZERO)

    @property
    def tax_total(self) -> Decimal:
        return sum(self.taxes.values(), ZERO)

    @property
    def total(self) -> Decimal:
        return self.net_total + self.tax_total


def format_receipt(receipt: Receipt) -> str:
    out = []
    for line in receipt.lines:
        text = f"{line.qty} x {line.name} @ {fmt(line.unit_price)}"
        out.append(f"{text:<40}{fmt(line.gross):>10}")
        if line.line_discount:
            out.append(f"{'  discount':<40}{'-' + fmt(line.line_discount):>10}")
    out.append(f"{'Subtotal':<40}{fmt(receipt.subtotal):>10}")
    if receipt.coupon_code:
        out.append(f"{'Coupon ' + receipt.coupon_code:<40}{'-' + fmt(receipt.coupon_discount):>10}")
    for category, amount in receipt.taxes.items():
        out.append(f"{'VAT ' + category:<40}{fmt(amount):>10}")
    out.append(f"{'Total':<40}{fmt(receipt.total):>10}")
    return "\n".join(out)
