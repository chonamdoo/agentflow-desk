# How an order is priced

All amounts are `Decimal` euros. Every rounding step rounds **half up to
the cent** (`pricing.money.quantize`); nothing is ever computed in floats.

1. **Gross.** Each line's gross amount is `unit_price × qty` (exact).
2. **Line discounts.** The best single matching rule (`SkuPercent`,
   `MultiBuy`) gives the line discount, rounded, capped at the gross.
3. **Subtotal.** The sum of `gross − line discount` over all lines.
4. **Coupon.** An order coupon takes `percent` of the subtotal, rounded
   (and capped by `max_discount`). The coupon amount is then **allocated**
   to the lines in proportion to their `gross − line discount`: each share
   is rounded on its own, and whatever the rounded shares miss of the
   coupon amount (a cent or two, either sign) is added to the share of the
   line with the largest `gross − line discount` (the first such line on a
   tie). The shares therefore always add up to exactly the coupon amount,
   and every share is a whole number of cents.
5. **Tax.** Per tax category, the VAT rate of the order's region applied to
   the sum of the lines' `gross − line discount − coupon share`, rounded once
   per category.
6. **Total.** The sum of all line nets plus all category taxes. A receipt
   therefore always satisfies `total = subtotal − coupon + VAT`.
