"""The flat export payroll still reads. Kept as it was shipped in 1.x."""

from __future__ import annotations

from tsheet import clock
from tsheet.constants import DAYS_PER_WEEK
from tsheet.model import Entry
from tsheet.rounding import rounded_minutes


def _legacy_week(day):
    offset = day.isoweekday() % DAYS_PER_WEEK
    return clock.add_days(day, -offset)


def flat_export(entries: list[Entry]) -> str:
    """`person;week_start;minutes` rows in input order, one per entry."""
    rows = []
    for entry in entries:
        rows.append(f"{entry.person};{_legacy_week(entry.day).isoformat()};{rounded_minutes(entry)}")
    return "\n".join(rows)

