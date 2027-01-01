"""Price an order: lines, line discounts, coupon, tax (see docs/PRICING.md)."""

from __future__ import annotations

from collections import defaultdict
from decimal import Decimal

from pricing import coupons, discounts, tax
from pricing.catalog import Catalog
from pricing.money import ZERO
from pricing.order import Order
from pricing.receipt import PricedLine, Receipt


def price_order(order: Order, catalog: Catalog, rules: list | None = None) -> Receipt:
    rules = rules or []
    tax.rates_for(order.region)  # fail early on an unknown region
    staged = []
    for line in order.lines:
        product = catalog[line.sku]
        gross = product.unit_price * line.qty
        cut = discounts.line_discount(rules, line.sku, line.qty, product.unit_price)
        staged.append((line, product, gross, cut))

    subtotal = sum((gross - cut for _, _, gross, cut in staged), ZERO)
    coupon_amount = ZERO
    if order.coupon:
        coupon_amount = coupons.lookup(order.coupon).amount(subtotal)
    shares = discounts.allocate(coupon_amount, [gross - cut for _, _, gross, cut in staged])

    priced = tuple(
        PricedLine(line.sku, product.name, line.qty, product.unit_price, product.tax_category, gross, cut, share)
        for (line, product, gross, cut), share in zip(staged, shares)
    )
    taxable: dict[str, Decimal] = defaultdict(lambda: ZERO)
    for pl in priced:
        taxable[pl.tax_category] += pl.net
    return Receipt(priced, order.coupon, coupon_amount, tax.tax_by_category(dict(taxable), order.region))
