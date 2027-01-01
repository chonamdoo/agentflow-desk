"""Hidden behavioural tests of s1-money-format."""

from decimal import Decimal

import pytest

from moneykit.format import format_money


@pytest.mark.parametrize(("amount", "code", "text"), [
    ("1234.5", "EUR", "1,234.50 EUR"), ("-0.125", "USD", "-0.12 USD"), ("1234.5", "JPY", "1,234 JPY"),
    ("1235.5", "JPY", "1,236 JPY"), ("0.135", "USD", "0.14 USD"), ("-0.001", "USD", "0.00 USD"),
    ("1234567.891", "GBP", "1,234,567.89 GBP"), ("1.0005", "BHD", "1.000 BHD"), ("0", "KRW", "0 KRW"),
    ("999.999", "EUR", "1,000.00 EUR"), ("-1000000", "USD", "-1,000,000.00 USD"),
])
def test_format_money(amount, code, text):
    assert format_money(Decimal(amount), code) == text


def test_unknown_currency_raises():
    with pytest.raises(ValueError):
        format_money(Decimal("1"), "XYZ")


@pytest.mark.parametrize("amount", [Decimal("NaN"), Decimal("Infinity")])
def test_non_finite_amount_raises(amount):
    with pytest.raises((TypeError, ValueError)):
        format_money(amount, "EUR")
