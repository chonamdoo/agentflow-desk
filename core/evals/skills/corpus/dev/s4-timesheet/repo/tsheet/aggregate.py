"""Totals over entries."""

from __future__ import annotations

from collections import defaultdict
from datetime import date

from tsheet.model import Entry
from tsheet.periods import week_start
from tsheet.rounding import rounded_minutes


def weekly_totals(entries: list[Entry]) -> dict[tuple[str, date], int]:
    """Rounded minutes per (person, first day of the week)."""
    totals: dict[tuple[str, date], int] = defaultdict(int)
    for entry in entries:
        totals[(entry.person, week_start(entry.day))] += rounded_minutes(entry)
    return dict(totals)


def project_totals(entries: list[Entry]) -> dict[str, int]:
    """Rounded minutes per project."""
    totals: dict[str, int] = defaultdict(int)
    for entry in entries:
        totals[entry.project] += rounded_minutes(entry)
    return dict(totals)


def person_week_projects(entries: list[Entry], person: str, start: date) -> dict[str, int]:
    """Rounded minutes per project of one person in one week."""
    totals: dict[str, int] = defaultdict(int)
    for entry in entries:
        if entry.person == person and week_start(entry.day) == start:
            totals[entry.project] += rounded_minutes(entry)
    return dict(totals)
