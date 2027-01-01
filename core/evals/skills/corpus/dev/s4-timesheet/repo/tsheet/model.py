"""The timesheet entry."""

from __future__ import annotations

from dataclasses import dataclass
from datetime import date, datetime

from tsheet import clock


@dataclass(frozen=True)
class Entry:
    """One worked interval of one person on one project."""

    person: str
    project: str
    day: date
    start: datetime
    end: datetime

    @property
    def minutes(self) -> int:
        """Raw worked minutes of the entry."""
        return clock.minutes_between(self.start, self.end)
