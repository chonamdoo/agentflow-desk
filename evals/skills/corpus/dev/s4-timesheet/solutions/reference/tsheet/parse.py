"""Parsing of timesheet text into entries."""

from __future__ import annotations

from tsheet import clock
from tsheet.constants import FIELD_COUNT
from tsheet.errors import ParseError
from tsheet.model import Entry


def _split(lineno: int, line: str) -> list[str]:
    fields = [field.strip() for field in line.split(",")]
    if len(fields) != FIELD_COUNT:
        raise ParseError(lineno, f"expected {FIELD_COUNT} fields, got {len(fields)}")
    if not all(fields):
        raise ParseError(lineno, "empty field")
    return fields


def _clock(lineno: int, text: str) -> tuple[int, int]:
    try:
        return clock.parse_clock(text)
    except ValueError:
        raise ParseError(lineno, f"not a time: {text!r}") from None


def parse_line(lineno: int, line: str) -> Entry:
    """Parse one `date,person,start,end,project` line."""
    day_text, person, start_text, end_text, project = _split(lineno, line)
    try:
        day = clock.parse_day(day_text)
    except ValueError:
        raise ParseError(lineno, f"not a date: {day_text!r}") from None
    start = clock.combine(day, *_clock(lineno, start_text))
    end = clock.combine(day, *_clock(lineno, end_text))
    if end == start:
        raise ParseError(lineno, "entry has zero length")
    if end < start:  # FIX-0004: the shift ends on the next day
        end = clock.next_day(end)
    return Entry(person=person.lower(), project=project.lower(), day=day, start=start, end=end)


def parse_lines(text: str) -> list[Entry]:
    """Parse a whole timesheet; blank lines and `#` comments are skipped."""
    entries = []
    for lineno, raw in enumerate(text.splitlines(), start=1):
        line = raw.strip()
        if not line or line.startswith("#"):
            continue
        if lineno == 1 and line.lower().startswith("date,"):
            continue
        entries.append(parse_line(lineno, line))
    return entries
