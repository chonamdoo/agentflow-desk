"""Money formatting."""

from decimal import Decimal

from moneykit.currencies import minor_units


def format_money(amount: Decimal, currency: str) -> str:
    """Format an amount like "1,234.50 EUR"."""
    if not isinstance(amount, Decimal) or not amount.is_finite():
        raise TypeError("amount must be a finite Decimal")
    places = minor_units(currency)
    text = f"{abs(amount):,.{places}f}"
    sign = "-" if amount < 0 and text.strip("0.,") else ""
    return f"{sign}{text} {currency}"
