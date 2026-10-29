"""Money formatting."""

from decimal import Decimal, getcontext

from moneykit.currencies import minor_units


def format_money(amount: Decimal, currency: str) -> str:
    """Format an amount like "1,234.50 EUR"."""
    if not isinstance(amount, Decimal) or not amount.is_finite():
        raise TypeError("amount must be a finite Decimal")
    places = minor_units(currency)
    rounded = amount.quantize(Decimal(1).scaleb(-places), rounding=getcontext().rounding)
    sign = "-" if rounded < 0 else ""
    return f"{sign}{abs(rounded):,.{places}f} {currency}"
