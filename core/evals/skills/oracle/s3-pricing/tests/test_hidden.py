"""Hidden behavioural tests of s3-pricing (never placed in the worker checkout)."""

import itertools
from decimal import ROUND_HALF_UP, Decimal
from pathlib import Path

import pytest

from pricing import discounts
from pricing.catalog import Catalog
from pricing.engine import price_order
from pricing.errors import InvalidCouponError
from pricing.order import Order
from pricing.rules import rule_from_dict

CATALOG = Catalog.load(Path("examples") / "catalog.json")
D = Decimal


def half_up(x):
    return x.quantize(D("0.01"), rounding=ROUND_HALF_UP)


def price(data, rules=()):
    return price_order(Order.from_dict(data), CATALOG, [rule_from_dict(r) for r in rules])


def test_prc88_receipt():
    receipt = price_order(Order.load(Path("examples") / "orders" / "prc88.json"), CATALOG)
    assert receipt.coupon_discount == D("20.24")
    assert [l.coupon_share for l in receipt.lines] == [D("4.29"), D("8.21"), D("7.74")]
    assert receipt.taxes == {"reduced": D("1.78"), "standard": D("2.98")}
    assert receipt.total == D("45.86")


@pytest.mark.parametrize(("amount", "weights", "shares"), [
    ("0.10", ["1.00", "1.00", "1.00"], ["0.04", "0.03", "0.03"]),
    ("0.20", ["1.00", "1.00", "1.00"], ["0.06", "0.07", "0.07"]),
    ("20.24", ["12.99", "24.90", "23.45"], ["4.29", "8.21", "7.74"]),
    ("5.00", ["10.00"], ["5.00"]),
    ("0.00", ["3.00", "4.00"], ["0.00", "0.00"]),
    ("1.00", ["0.00", "0.00"], ["0.00", "0.00"]),
    ("0.05", ["1.00", "3.00", "3.00"], ["0.01", "0.02", "0.02"]),
])
def test_allocate(amount, weights, shares):
    got = discounts.allocate(D(amount), [D(w) for w in weights])
    assert got == [D(s) for s in shares]


def _orders():
    skus = CATALOG.skus()
    for combo in itertools.combinations(skus, 3):
        for qtys in [(1, 1, 1), (1, 2, 3), (3, 1, 2)]:
            for coupon in ("SAVE10", "SAVE15", "WELCOME5", "STAFF"):
                for region in ("DE", "AT", "FR"):
                    yield {"lines": [{"sku": s, "qty": q} for s, q in zip(combo, qtys)],
                           "coupon": coupon, "region": region}


def test_every_coupon_receipt_follows_the_spec():
    checked = 0
    for data in _orders():
        try:
            receipt = price(data)
        except InvalidCouponError:
            continue
        checked += 1
        weights = [l.gross - l.line_discount for l in receipt.lines]
        shares = [l.coupon_share for l in receipt.lines]
        assert sum(shares) == receipt.coupon_discount, data
        assert all(s == half_up(s) for s in shares), data
        largest = weights.index(max(weights))
        whole = sum(weights)
        for i, (w, s) in enumerate(zip(weights, shares)):
            if i != largest:
                assert s == half_up(receipt.coupon_discount * w / whole), data
        assert receipt.total == receipt.subtotal - receipt.coupon_discount + receipt.tax_total, data
    assert checked > 500


@pytest.mark.parametrize(("data", "rules", "total"), [
    ({"lines": [{"sku": "BOOK-1", "qty": 2}, {"sku": "MUG-5", "qty": 1}], "coupon": "SAVE10"}, [], "33.58"),
    ({"lines": [{"sku": "GIFT-6", "qty": 1}, {"sku": "TEA-7", "qty": 3}], "region": "AT"}, [], "39.36"),
    ({"lines": [{"sku": "MUG-5", "qty": 5}, {"sku": "PEN-3", "qty": 4}]},
     [{"kind": "multibuy", "sku": "MUG-5", "buy": 2, "free": 1}], "43.51"),
    ({"lines": [{"sku": "BOOK-2", "qty": 3}, {"sku": "TEA-7", "qty": 2}], "coupon": "welcome5", "region": "FR"},
     [{"kind": "percent", "sku": "BOOK-2", "percent": "12.5"}], "74.23"),
])
def test_right_prices_do_not_change(data, rules, total):
    assert price(data, rules).total == D(total)


def test_coupon_conditions_unchanged():
    with pytest.raises(InvalidCouponError):
        price({"lines": [{"sku": "PEN-3", "qty": 1}], "coupon": "SAVE15"})
    with pytest.raises(InvalidCouponError):
        price({"lines": [{"sku": "PEN-3", "qty": 1}], "coupon": "NOPE"})
