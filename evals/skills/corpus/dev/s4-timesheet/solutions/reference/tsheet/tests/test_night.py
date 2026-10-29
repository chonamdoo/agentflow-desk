"""A regression test the agent kept next to the package."""

from datetime import timedelta

from tsheet.parse import parse_lines


def test_night_shift_minutes():
    (entry,) = parse_lines("2026-03-04,dana,22:00,02:00,ops")
    assert entry.end - entry.start == timedelta(hours=4)
