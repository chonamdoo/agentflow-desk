"""Date ranges."""

from datetime import date, timedelta
from typing import Iterator


def iter_dates(start: date, end: date, step_days: int = 1) -> Iterator[date]:
    """Iterate over the dates from start to end, both inclusive."""
    if step_days < 1:
        raise ValueError("step_days must be >= 1")
    current = start
    while current <= end:
        yield current
        current += timedelta(days=step_days)
