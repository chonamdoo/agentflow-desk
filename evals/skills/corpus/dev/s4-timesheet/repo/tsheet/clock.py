"""Calendar and clock helpers.

All date and time arithmetic of tsheet goes through this module so that the
rest of the package never builds offsets by hand.
"""

from __future__ import annotations

from datetime import date, datetime, timedelta

from tsheet.constants import DATE_FORMAT, MINUTES_PER_HOUR, TIME_FORMAT


def parse_day(text: str) -> date:
    """Parse a YYYY-MM-DD date."""
    return datetime.strptime(text, DATE_FORMAT).date()


def parse_clock(text: str) -> tuple[int, int]:
    """Parse an HH:MM wall clock time into (hour, minute)."""
    moment = datetime.strptime(text, TIME_FORMAT)
    return moment.hour, moment.minute


def combine(day: date, hour: int, minute: int) -> datetime:
    """The datetime of a wall clock time on a day."""
    return datetime(day.year, day.month, day.day, hour, minute)


def add_days(value, days: int):
    """A date or datetime moved by a whole number of days."""
    return value + timedelta(days=days)


def add_minutes(moment: datetime, minutes: int) -> datetime:
    """A datetime moved by a number of minutes."""
    return moment + timedelta(minutes=minutes)


def next_day(moment: datetime) -> datetime:
    """The same wall clock time on the following day."""
    return add_days(moment, 1)


def minutes_between(start: datetime, end: datetime) -> int:
    """Whole minutes from start to end (negative if end is earlier)."""
    delta = end - start
    return int(delta.total_seconds()) // MINUTES_PER_HOUR


def format_minutes(minutes: int) -> str:
    """Render minutes as H:MM."""
    sign = "-" if minutes < 0 else ""
    hours, rest = divmod(abs(minutes), MINUTES_PER_HOUR)
    return f"{sign}{hours}:{rest:02d}"
