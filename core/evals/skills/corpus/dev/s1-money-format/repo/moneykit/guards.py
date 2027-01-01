"""Argument guards shared by moneykit's public functions."""

from decimal import Decimal


def ensure_decimal(value: object) -> Decimal:
    """Return value if it is a finite Decimal, else raise TypeError/ValueError."""
    if not isinstance(value, Decimal) or isinstance(value, bool):
        raise TypeError(f"expected a Decimal, got {type(value).__name__}")
    if not value.is_finite():
        raise ValueError(f"not a finite amount: {value!r}")
    return value
