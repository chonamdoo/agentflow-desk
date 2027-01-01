"""Rendering of amounts."""

from __future__ import annotations

from fractions import Fraction

EIGHTHS = 8
METRIC_PLACES = 2


def nearest_eighth(value: Fraction) -> Fraction:
    """Round to the nearest 1/8, halves up."""
    scaled = value * EIGHTHS
    whole = scaled.numerator // scaled.denominator
    if scaled - whole >= Fraction(1, 2):
        whole += 1
    return Fraction(whole, EIGHTHS)


def render_amount(value: Fraction, *, metric: bool) -> str:
    """`1 1/2` for US amounts, `1.25` for metric ones."""
    if metric:
        text = f"{float(value):.{METRIC_PLACES}f}".rstrip("0").rstrip(".")
        return text or "0"
    value = nearest_eighth(value)
    whole, rest = divmod(value, 1)
    whole = int(whole)
    if rest == 0:
        return str(whole)
    fraction = f"{rest.numerator}/{rest.denominator}"
    return f"{whole} {fraction}" if whole else fraction
