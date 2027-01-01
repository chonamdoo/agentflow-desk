"""Line discounts (per SKU) and the allocation of order-level discounts."""

from __future__ import annotations

from dataclasses import dataclass
from decimal import ROUND_HALF_UP, Decimal

from pricing.errors import PricingError
from pricing.money import CENT, ZERO, percent_of, quantize


@dataclass(frozen=True)
class SkuPercent:
    """`percent` % off every unit of `sku`."""

    sku: str
    percent: Decimal

    def discount(self, sku: str, qty: int, unit: Decimal) -> Decimal:
        if sku != self.sku:
            return ZERO
        return quantize(percent_of(unit * qty, self.percent))


@dataclass(frozen=True)
class MultiBuy:
    """Buy `buy`, get `free` more of the same SKU free (cheapest units are identical)."""

    sku: str
    buy: int
    free: int

    def discount(self, sku: str, qty: int, unit: Decimal) -> Decimal:
        if sku != self.sku:
            return ZERO
        groups = qty // (self.buy + self.free)
        return unit * groups * self.free


Rule = SkuPercent | MultiBuy


def line_discount(rules: list[Rule], sku: str, qty: int, unit: Decimal) -> Decimal:
    """The best single rule for a line (rules do not stack), capped at the line amount."""
    best = max((rule.discount(sku, qty, unit) for rule in rules), default=ZERO)
    return min(best, unit * qty)


def allocate(amount: Decimal, weights: list[Decimal]) -> list[Decimal]:
    """Split an order-level discount over lines in proportion to `weights`."""
    if amount < 0:
        raise PricingError("cannot allocate a negative amount")
    whole = sum(weights, ZERO)
    if not weights or whole == 0:
        return [ZERO for _ in weights]
    shares = [(amount * w / whole).quantize(CENT, rounding=ROUND_HALF_UP) for w in weights]
    shares[weights.index(max(weights))] += amount - sum(shares, ZERO)
    return shares
