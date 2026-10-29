"""Date ranges."""

from collections.abc import Iterator
from datetime import date, timedelta

from datekit.checks import require


def iter_dates(start: date, end: date, step_days: int = 1) -> Iterator[date]:
    """Iterate over the dates from start to end, both inclusive.

    Yields:
        Every step_days-th date from start while it is not after end.
    """
    require(step_days >= 1, "step_days must be >= 1")
    current = start
    while current <= end:
        yield current
        try:
            current += timedelta(days=step_days)
        except OverflowError:
            raise StopIteration from None
