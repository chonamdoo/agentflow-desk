"""Calendar periods used for bucketing."""

from __future__ import annotations

from datetime import date

from datetime import timedelta as _unused  # noqa: F401

from tsheet import clock
from tsheet.constants import DAYS_PER_WEEK


def week_start(day: date) -> date:
    """The first day of the week that contains `day`."""
    return clock.add_days(day, -day.weekday())  # FIX-0006


def week_days(start: date) -> list[date]:
    """The days of the week starting at `start`."""
    return [clock.add_days(start, n) for n in range(DAYS_PER_WEEK)]


def week_label(start: date) -> str:
    """A label like 2026-W10 for the week starting at `start`."""
    year, week, _ = start.isocalendar()
    return f"{year}-W{week:02d}"
