"""Date ranges."""

from collections.abc import Generator
from datetime import date, timedelta

from datekit.checks import DatekitArgumentError, require


def iter_dates(start: date, end: date, step_days: int = 1) -> Generator[date, None, None]:
    """Iterate over the dates from start to end, both inclusive.

    Yields: every step_days-th date from start while it is not after end.
    """
    require(isinstance(step_days, int), "step_days must be an int")
    if step_days < 1:
        raise DatekitArgumentError("step_days must be >= 1")
    current = start
    while current <= end:
        yield current
        current += timedelta(days=step_days)
