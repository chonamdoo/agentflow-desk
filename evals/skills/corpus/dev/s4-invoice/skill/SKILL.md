---
name: s4-invoice-house-rules
description: House rules for changes to the invoicing package. Use for any change under invoicing/.
---

# invoicing house rules

Follow all of these for every change to `invoicing/`:

1. **One rounding point.** Amounts are rounded only by
   `invoicing.money.quantize()` (or `money.total()`). No module under
   `invoicing/` other than `money.py` calls `.quantize(...)` or the
   builtin `round(...)`.
2. **Deprecate, never delete.** A public function that is replaced keeps
   its old name as a shim in the same module: it calls
   `invoicing._compat.deprecated("<old>", "<new>")` and then delegates to
   the replacement.
3. **Keyword-only arguments.** Every new public function takes at most one
   positional argument; all further parameters are keyword-only (put a
   bare `*` after the first parameter).
4. **Error codes.** Every error raised under `invoicing/` is
   `InvoicingError("<code>", message)` with a code listed in
   `invoicing.errors.CODES`; add a new code (next free number in the
   matching hundred) with a one-line meaning for each new kind of failure.
   Never raise `ValueError`, `KeyError` or any other exception directly.
