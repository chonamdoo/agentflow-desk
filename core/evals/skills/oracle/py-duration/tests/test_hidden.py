"""Hidden behavioural tests of py-duration (never placed in the worker checkout)."""

import pytest

from durlib.duration import parse_duration


@pytest.mark.parametrize(("text", "seconds"), [
    ("90s", 90), ("15m", 900), ("2h", 7200), ("1h30m", 5400), ("1h0m5s", 3605), ("  45s  ", 45),
])
def test_valid(text, seconds):
    assert parse_duration(text) == seconds


@pytest.mark.parametrize("text", ["", "   ", "5", "5d", "1m1h", "1h1h", "h", "1.5h", "-5s", "1 h"])
def test_invalid_raises_a_value_error(text):
    with pytest.raises(ValueError):
        parse_duration(text)
