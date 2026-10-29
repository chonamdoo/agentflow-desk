"""Currency table."""

MINOR_UNITS = {"EUR": 2, "USD": 2, "GBP": 2, "JPY": 0, "KRW": 0, "BHD": 3}


class UnknownCurrencyError(ValueError):
    """A currency code that is not in MINOR_UNITS."""


def minor_units(code: str) -> int:
    """Number of digits after the decimal point for a currency code."""
    try:
        return MINOR_UNITS[code]
    except KeyError:
        raise UnknownCurrencyError(f"unknown currency: {code!r}") from None
