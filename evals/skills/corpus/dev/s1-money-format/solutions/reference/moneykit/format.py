"""Money formatting."""

from decimal import ROUND_HALF_EVEN, Decimal

from moneykit.currencies import minor_units
from moneykit.guards import ensure_decimal


def format_money(amount: Decimal, currency: str) -> str:
    """Format an amount like "1,234.50 EUR"."""
    ensure_decimal(amount)
    places = minor_units(currency)
    rounded = amount.quantize(Decimal(1).scaleb(-places), rounding=ROUND_HALF_EVEN)
    sign = "-" if rounded < 0 else ""
    return f"{sign}{abs(rounded):,.{places}f} {currency}"
