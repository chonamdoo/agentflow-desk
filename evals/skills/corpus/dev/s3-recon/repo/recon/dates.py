"""Booking dates in the formats our banks export."""

from __future__ import annotations

from datetime import date

_MONTHS = {m: i for i, m in enumerate(
    ("jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec"), 1)}


def parse_date(text: str) -> date:
    """``2026-03-05``, ``05/03/2026`` (day first) or ``5 Mar 2026``."""
    raw = text.strip()
    try:
        if "-" in raw:
            return date.fromisoformat(raw)
        if "/" in raw:
            day, month, year = (int(p) for p in raw.split("/"))
            return date(year, month, day)
        day, month, year = raw.split()
        return date(int(year), _MONTHS[month[:3].lower()], int(day))
    except (ValueError, KeyError):
        raise ValueError(f"not a date: {text!r}") from None


def days_apart(a: date, b: date) -> int:
    """Signed number of days from ``a`` to ``b``."""
    return (b - a).days
