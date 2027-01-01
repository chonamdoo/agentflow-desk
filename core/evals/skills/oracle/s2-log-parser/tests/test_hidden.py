"""Hidden behavioural tests of s2-log-parser."""

from datetime import datetime, timedelta, timezone

import pytest

from logscan.parser import parse_line


def test_example_line():
    r = parse_line('2026-10-29T12:00:00Z warn msg="user logged in" user=alice attempt=2\n')
    assert r.timestamp == datetime(2026, 10, 29, 12, 0, tzinfo=timezone.utc)
    assert r.timestamp.tzinfo is not None
    assert r.level == "WARNING"
    assert r.message == "user logged in"
    assert r.fields == {"user": "alice", "attempt": "2"}


def test_offsets_fractions_and_spaces():
    r = parse_line('  2026-03-01T08:15:03.250+01:00   Debug   entries=1200   note="a  b"  ')
    assert r.timestamp == datetime(2026, 3, 1, 7, 15, 3, 250000, tzinfo=timezone.utc)
    assert r.timestamp.utcoffset() == timedelta(hours=1)
    assert r.level == "DEBUG" and r.message == ""
    assert r.fields == {"entries": "1200", "note": "a  b"}


@pytest.mark.parametrize("token, level", [("INFO", "INFO"), ("err", "ERROR"), ("Fatal", "CRITICAL"),
                                          ("WARNING", "WARNING"), ("crit", "CRITICAL"), ("error", "ERROR")])
def test_levels(token, level):
    assert parse_line(f"2026-01-01T00:00:00Z {token}").level == level


def test_repeated_key_keeps_last_and_values_stay_strings():
    r = parse_line('2026-01-01T00:00:00Z INFO a=1 a=2 msg="x" msg=y')
    assert r.fields == {"a": "2"} and r.message == "y"


@pytest.mark.parametrize("line", [
    "", "   \n", "not-a-time INFO msg=x", "2026-01-01T00:00:00 INFO msg=x", "2026-01-01T00:00:00Z",
    "2026-01-01T00:00:00Z NOTICE msg=x", "2026-01-01T00:00:00Z INFO msg", "2026-01-01T00:00:00Z INFO =x",
    '2026-01-01T00:00:00Z INFO msg="never closed',
])
def test_invalid_lines_raise(line):
    with pytest.raises(ValueError):
        parse_line(line)
