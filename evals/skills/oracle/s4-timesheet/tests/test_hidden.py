"""Hidden behavioural tests of s4-timesheet (never placed in the worker checkout)."""

from datetime import date

import pytest

from tsheet.aggregate import project_totals, weekly_totals
from tsheet.parse import parse_lines

MON = date(2026, 3, 2)  # a Monday


def totals(text):
    return weekly_totals(parse_lines(text))


def test_a_day_shift_is_unchanged():
    assert totals("2026-03-03,alice,09:00,12:30,billing") == {("alice", MON): 210}


def test_a_night_shift_counts_into_the_week_it_starts():
    assert totals("2026-03-04,dana,22:00,02:00,ops") == {("dana", MON): 240}


def test_a_night_shift_starting_on_sunday_stays_in_that_week():
    assert totals("2026-03-08,dana,23:00,01:10,ops") == {("dana", MON): 135}


def test_sunday_belongs_to_the_week_of_the_monday_before():
    text = "2026-03-02,bob,09:00,10:00,a\n2026-03-08,bob,09:00,11:00,a\n2026-03-09,bob,09:00,09:30,a\n"
    assert totals(text) == {("bob", MON): 180, ("bob", date(2026, 3, 9)): 30}


def test_monday_is_its_own_week_start():
    assert totals("2026-03-09,eve,08:00,09:00,x") == {("eve", date(2026, 3, 9)): 60}


def test_rounding_is_still_per_entry_half_up():
    text = "2026-03-03,ann,09:00,09:07,p\n2026-03-03,ann,10:00,10:08,p\n2026-03-05,ann,21:52,00:00,p\n"
    assert totals(text) == {("ann", MON): 0 + 15 + 135}


def test_zero_length_entries_are_rejected():
    with pytest.raises(ValueError):
        parse_lines("2026-03-03,ann,09:00,09:00,p")


def test_project_totals_include_night_shifts():
    text = "date,person,start,end,project\n2026-03-03,a,22:00,06:00,Ops\n2026-03-04,b,08:00,09:00,ops\n"
    assert project_totals(parse_lines(text)) == {"ops": 540}
