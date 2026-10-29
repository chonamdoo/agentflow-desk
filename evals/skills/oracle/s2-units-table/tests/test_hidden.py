"""Hidden behavioural tests of s2-units-table."""

import pytest

from unitconv.units import convert


@pytest.mark.parametrize(("value", "src", "dst", "expected"), [
    (1, "mi", "km", 1.609344), (12, "in", "ft", 1.0), (1, "lb", "g", 453.59237), (1, "ft", "m", 0.3048),
    (1, "in", "cm", 2.54), (1, "mi", "ft", 5280.0), (1, "kg", "lb", 1 / 0.45359237), (2.5, "km", "m", 2500.0),
    (90, "min", "h", 1.5), (1, "t", "kg", 1000.0),
])
def test_conversions(value, src, dst, expected):
    assert convert(value, src, dst) == pytest.approx(expected, rel=1e-12)


@pytest.mark.parametrize(("name", "symbol"), [
    ("mile", "mi"), ("miles", "mi"), ("foot", "ft"), ("feet", "ft"), ("inch", "in"), ("inches", "in"),
    ("pound", "lb"), ("pounds", "lb"),
])
def test_long_names(name, symbol):
    assert convert(3, name, symbol) == pytest.approx(3.0)
    assert convert(3, symbol, name) == pytest.approx(3.0)


@pytest.mark.parametrize(("src", "dst"), [("mi", "lb"), ("lb", "s"), ("in", "furlong"), ("parsec", "m")])
def test_invalid_raises_value_error(src, dst):
    with pytest.raises(ValueError):
        convert(1, src, dst)
