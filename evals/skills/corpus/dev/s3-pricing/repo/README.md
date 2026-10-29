# pricing

The order pricing engine of the shop: catalog prices, per-SKU line
discounts, order coupons and VAT per tax category.

```
python -m pricing examples/orders/basket.json
python tools/check_regressions.py
```

How an order is priced is specified in `docs/PRICING.md`. Bugs are
tracked as `PRC-<n>`; `regressions.json` holds the orders of past bug
reports with their expected totals, `changes/` the release-note fragments.
Run the tests with `python -m pytest`.
