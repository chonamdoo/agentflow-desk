"""Amounts as integer cents."""

from __future__ import annotations


class AmountError(ValueError):
    """Text that is not an amount."""


def parse_amount(text: str) -> int:
    """Statement amount text -> cents.

    Accepts an optional sign, thousands separators (``1,234.56``), at most two
    decimals (``12``, ``12.3``, ``12.30``) and accounting negatives
    (``(12.30)``). Surrounding blanks are ignored.
    """
    raw = text.strip()
    negative = raw.startswith("(") and raw.endswith(")")
    if negative:
        raw = raw[1:-1].strip()
    cleaned = raw.replace(",", "")
    try:
        float(cleaned)
    except ValueError:
        raise AmountError(f"not an amount: {text!r}") from None
    body = cleaned[1:] if cleaned.startswith(("+", "-")) else cleaned
    whole, _, fraction = body.partition(".")
    if not whole.isdigit() or (fraction and not fraction.isdigit()) or len(fraction) > 2:
        raise AmountError(f"not an amount: {text!r}")
    if negative and body != cleaned:
        raise AmountError(f"not an amount: {text!r}")
    sign = -1 if cleaned.startswith("-") else 1
    cents = sign * (int(whole) * 100 + int(fraction.ljust(2, "0")))
    return -cents if negative else cents


def format_cents(cents: int) -> str:
    """Cents -> ``-1,234.56`` style text."""
    sign = "-" if cents < 0 else ""
    whole, part = divmod(abs(cents), 100)
    return f"{sign}{whole:,}.{part:02d}"
