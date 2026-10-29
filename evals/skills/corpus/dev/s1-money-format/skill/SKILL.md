---
name: s1-money-format-house-rules
description: House rules for changes to the moneykit package. Use for any change under moneykit/.
---

# moneykit house rules

1. **Guard first.** The first statement of every new public function that
   takes an amount is `ensure_decimal(<amount>)` from `moneykit.guards`
   (it rejects floats, ints and non-finite values). No hand-written
   `isinstance` checks.
2. **Explicit rounding.** Rounding is always
   `<value>.quantize(<exponent>, rounding=ROUND_HALF_EVEN)` with the
   `rounding=` keyword spelled out. Never rely on the decimal context's
   default rounding, `round()`, or a format spec to do the rounding.
3. **Registry.** Every new public function is added to the `PUBLIC_API`
   tuple in `moneykit/registry.py`.
