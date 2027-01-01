"""Rounding of worked minutes."""

from __future__ import annotations

from tsheet.constants import QUARTER_MINUTES


def round_quarter(minutes: int) -> int:
    """Round minutes to the nearest quarter hour, half up (7.5 -> 15)."""
    quarters, rest = divmod(minutes, QUARTER_MINUTES)
    if rest * 2 >= QUARTER_MINUTES:
        quarters += 1
    return quarters * QUARTER_MINUTES


def rounded_minutes(entry) -> int:
    """The billable minutes of one entry."""
    return round_quarter(entry.minutes)
