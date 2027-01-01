---
name: s3-pricing-house-rules
description: House rules for changes to the pricing engine. Use for any change or bug fix in this repository.
---

# pricing house rules

Follow all of these for every change:

1. **One rounding function.** All rounding goes through
   `pricing.money.quantize()`. Outside `pricing/money.py`, code never calls
   `round()`, `float()` or a `Decimal`'s `.quantize()` method.
2. **Release-note fragment.** Every bug fix adds the file
   `changes/<ISSUE-ID>.bugfix.md` (e.g. `changes/PRC-84.bugfix.md`)
   containing one sentence that describes the user-visible fix.
3. **Regression case.** Every bug fix appends one case to
   `regressions.json`:
   `{"id": "<ISSUE-ID>", "order": <the reported order, as a JSON object>, "expected_total": "<correct total, 2 decimals>"}`
   (plus `"rules"` if the order needs line rules). The expected total is
   the correct amount, not what the buggy engine printed. Never change or
   remove existing cases; `python tools/check_regressions.py` must pass.
