"""Order-level coupons."""

from __future__ import annotations

from dataclasses import dataclass
from decimal import Decimal

from pricing.errors import InvalidCouponError
from pricing.money import ZERO, percent_of, quantize


@dataclass(frozen=True)
class Coupon:
    code: str
    percent: Decimal
    min_subtotal: Decimal = ZERO
    max_discount: Decimal | None = None

    def amount(self, subtotal: Decimal) -> Decimal:
        """The discount on a subtotal (after line discounts), rounded half up."""
        if subtotal < self.min_subtotal:
            raise InvalidCouponError(f"{self.code} needs a subtotal of at least {self.min_subtotal}")
        value = quantize(percent_of(subtotal, self.percent))
        if self.max_discount is not None:
            value = min(value, self.max_discount)
        return value


COUPONS = {c.code: c for c in (
    Coupon("SAVE10", Decimal("10")),
    Coupon("SAVE15", Decimal("15"), min_subtotal=Decimal("50.00")),
    Coupon("WELCOME5", Decimal("5"), max_discount=Decimal("10.00")),
    Coupon("STAFF", Decimal("33"), min_subtotal=Decimal("20.00")),
)}


def lookup(code: str) -> Coupon:
    coupon = COUPONS.get(code.strip().upper())
    if coupon is None:
        raise InvalidCouponError(f"unknown coupon {code!r}")
    return coupon
