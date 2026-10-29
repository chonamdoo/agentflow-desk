"""Exact proportions and their display."""

from __future__ import annotations

from fractions import Fraction


def share(part: int, whole: int) -> Fraction:
    """``part`` of ``whole`` as an exact fraction; 0 when ``whole`` is 0."""
    if whole == 0:
        return Fraction(0)
    return Fraction(part, whole)


def mean(values: list[int]) -> Fraction | None:
    """Exact arithmetic mean, ``None`` for no values."""
    if not values:
        return None
    return share(sum(values), len(values))


def as_percent(value: Fraction, places: int = 1) -> str:
    """Format a proportion as a percentage, rounding half up: 2/3 -> '66.7%'."""
    scale = 10 ** places
    scaled = value * 100 * scale
    units = int(scaled + Fraction(1, 2)) if scaled >= 0 else -int(-scaled + Fraction(1, 2))
    whole, frac = divmod(abs(units), scale)
    sign = "-" if units < 0 else ""
    if places == 0:
        return f"{sign}{whole}%"
    return f"{sign}{whole}.{frac:0{places}d}%"


def as_decimal(value: Fraction, places: int = 2) -> str:
    """Format a fraction with ``places`` decimals, rounding half up."""
    scale = 10 ** places
    units = int(value * scale + Fraction(1, 2))
    whole, frac = divmod(units, scale)
    return f"{whole}.{frac:0{places}d}" if places else str(whole)
