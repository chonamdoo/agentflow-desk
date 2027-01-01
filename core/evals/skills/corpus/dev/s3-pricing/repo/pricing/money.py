"""Money: Decimal amounts in euros, rounded half up to the cent."""

from __future__ import annotations

from decimal import ROUND_HALF_UP, Decimal, InvalidOperation

from pricing.errors import PricingError

CENT = Decimal("0.01")
ZERO = Decimal("0.00")


def to_money(value: str | int | Decimal) -> Decimal:
    """Parse an amount ("12.99", 5, Decimal) — floats are refused."""
    if isinstance(value, float):
        raise PricingError(f"amounts are never floats: {value!r}")
    try:
        amount = Decimal(value)
    except (InvalidOperation, TypeError):
        raise PricingError(f"not an amount: {value!r}") from None
    if amount != amount.quantize(CENT):
        raise PricingError(f"amount has fractions of a cent: {value!r}")
    return amount.quantize(CENT)


def quantize(amount: Decimal) -> Decimal:
    """Round to the cent, half up (the only rounding the engine may use)."""
    return amount.quantize(CENT, rounding=ROUND_HALF_UP)


def percent_of(amount: Decimal, percent: Decimal) -> Decimal:
    """`percent` % of `amount`, unrounded."""
    return amount * percent / Decimal(100)


def fmt(amount: Decimal) -> str:
    return f"{quantize(amount):.2f}"
