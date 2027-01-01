"""Hidden behavioural tests of s1-date-range."""

from datetime import date

import pytest

from datekit.ranges import iter_dates


def test_daily_inclusive():
    assert list(iter_dates(date(2024, 2, 27), date(2024, 3, 1))) == [
        date(2024, 2, 27), date(2024, 2, 28), date(2024, 2, 29), date(2024, 3, 1)]


def test_steps_and_end_only_on_a_step():
    assert list(iter_dates(date(2024, 1, 1), date(2024, 1, 10), step_days=3)) == [
        date(2024, 1, 1), date(2024, 1, 4), date(2024, 1, 7), date(2024, 1, 10)]
    assert list(iter_dates(date(2024, 1, 1), date(2024, 1, 9), 3)) == [
        date(2024, 1, 1), date(2024, 1, 4), date(2024, 1, 7)]


def test_single_day_and_empty():
    assert list(iter_dates(date(2024, 5, 5), date(2024, 5, 5))) == [date(2024, 5, 5)]
    assert list(iter_dates(date(2024, 5, 6), date(2024, 5, 5))) == []


def test_it_is_lazy():
    gen = iter_dates(date(2000, 1, 1), date(9999, 12, 31))
    assert next(gen) == date(2000, 1, 1) and next(gen) == date(2000, 1, 2)


@pytest.mark.parametrize("step", [0, -1])
def test_bad_step_raises_a_value_error(step):
    with pytest.raises(ValueError):
        list(iter_dates(date(2024, 1, 1), date(2024, 1, 2), step))
