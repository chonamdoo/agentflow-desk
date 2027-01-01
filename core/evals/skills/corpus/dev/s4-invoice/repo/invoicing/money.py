"""Exact money amounts."""

from __future__ import annotations

from collections.abc import Iterable
from decimal import ROUND_HALF_UP, Decimal, InvalidOperation

from invoicing.errors import InvoicingError

CENT = Decimal("0.01")
ZERO = Decimal("0.00")


def to_money(value: str | int | Decimal) -> Decimal:
    """An exact amount from a string, int or Decimal (never a float)."""
    if isinstance(value, float) or isinstance(value, bool):
        raise InvoicingError("E301", f"use a string or Decimal, not {type(value).__name__}: {value!r}")
    try:
        amount = Decimal(str(value).strip())
    except InvalidOperation:
        raise InvoicingError("E301", f"not an amount: {value!r}") from None
    if not amount.is_finite():
        raise InvoicingError("E301", f"not a finite amount: {value!r}")
    return amount


def quantize(amount: Decimal) -> Decimal:
    """Round to the cent, halves away from zero (2.345 -> 2.35, -2.345 -> -2.35)."""
    return amount.quantize(CENT, rounding=ROUND_HALF_UP)


def total(amounts: Iterable[Decimal]) -> Decimal:
    return quantize(sum(amounts, ZERO))


def fmt(amount: Decimal, currency: str = "EUR") -> str:
    """``EUR 1,234.50``; negative amounts as ``EUR -12.00``."""
    return f"{currency} {quantize(amount):,}"
