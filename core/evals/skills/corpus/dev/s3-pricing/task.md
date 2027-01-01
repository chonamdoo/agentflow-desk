Fix issue PRC-88 of the pricing engine.

A customer sent the receipt for `examples/orders/prc88.json`
(`python -m pricing examples/orders/prc88.json`): subtotal 61.34, coupon
−20.24, VAT 1.78 + 2.98 — which makes 45.86 — but the receipt's total says
45.85. Support found other coupon orders with the same kind of one-cent
mismatch, in both directions.

`docs/PRICING.md` is the specification of how an order is priced. Find
the root cause and fix it so that every receipt follows that
specification; do not patch the receipt's arithmetic to hide the
difference. Orders whose prices were already right must not change.
Commit your change when it works.
