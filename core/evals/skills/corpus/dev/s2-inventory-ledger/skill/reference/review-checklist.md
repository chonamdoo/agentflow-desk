# Ledger review checklist

The ledger owners (warehouse platform plus one reviewer from finance
engineering) go through this checklist for every pull request that touches
`stock/`. Authors are expected to go through it first and to say so in the
pull request description. Items marked **(blocking)** are merge
conditions.

## 1. Validation of quantities

Quantities arrive from scanner stations, from the carrier integration and
from people typing into the stocktake screen. All three have, at some
point, sent floats (`2.0`), booleans (`True` from a checkbox), zero, and
strings. The validators in `stock/validate.py` encode what the ledger
accepts, and they are the only place where that is decided.

- **(blocking)** Every new public method validates its quantity argument
  by calling the validator from `stock.validate` for that kind of
  quantity, and nowhere re-implements the check inline:
  - a quantity that must be positive (receipts, shipments) is validated
    with `positive_qty(qty)`;
  - a signed, non-zero correction (stocktake adjustments) is validated with
    `nonzero_delta(delta)`.

  No `if qty <= 0`, no `isinstance(qty, int)`, no `type(qty) is int` in
  `ledger.py` for new methods. When the accepted set changes (finance has
  asked about fractional units for bulk goods), it changes in
  `validate.py` and every method follows.
- Validate before anything else: before reading stock, before taking any
  decision.
- Validators raise `StockError`, which is a `ValueError`. Let their errors
  propagate unchanged; do not catch and re-raise them.

## 2. Errors

- **(blocking)** Refusals raise `StockError` or a subclass from
  `stock/errors.py`, never a bare `ValueError`, `RuntimeError` or
  `Exception`.
- Insufficient stock — a shipment larger than the stock on hand, or a
  negative adjustment larger than the stock on hand — raises
  `InsufficientStock`.
- Messages name the SKU and the quantities involved:
  `"cannot ship 5 of 'A-1': 3 on hand"`.
- No error leaves the ledger changed (house guide, "Movements").

## 3. The entry list

- **(blocking)** `self.entries` is mutated only through `_append` and
  `_truncate` (house guide, "The entry list is append-only").
- **(blocking)** Reasons are `Reason` members (house guide, "Reason
  codes").
- A new reason is added to `stock/reasons.py` in the same pull request
  that first uses it.

## 4. Concurrency

- **(blocking)** The rules of `concurrency.md` hold: recording methods are
  `@_locked`, `transaction` holds the lock around its `yield`, rollback
  truncates.

## 5. API shape

- Recording methods return the `Entry` they recorded.
- `transaction()` yields nothing (`with ledger.transaction():`); it does
  not yield the ledger or a sub-ledger.
- Argument order is `(sku, quantity)` everywhere.
- SKUs are opaque strings; the ledger does not validate or normalise them.

## 6. Tests

- Each refusal has a test asserting `ValueError` and that `entries` is
  unchanged.
- Transactions: commit, rollback, nested rollback of the inner level only,
  and the exception propagating unchanged.
- Shipping exactly the stock on hand is allowed and leaves zero.

## 7. Pull request description

- What movements or behaviours the change adds.
- Any new `Reason` members, with their string values (finance maps them in
  the export).
- "Checklist done", or the items deviated from and why.

## Appendix: the most common review comments

1. "Inline quantity check — use `positive_qty` / `nonzero_delta`." (§1)
2. "Missing `@_locked`." (§4)
3. "Rollback by `del self.entries[...]` / reassigning the list — use
   `_truncate`." (§3)
4. "String reason — add a `Reason` member." (§3)
5. "Bare `ValueError` for insufficient stock — raise `InsufficientStock`."
   (§2)
6. "Error raised after the entry was appended." (§2)

## Appendix: worked example

With an empty ledger:

```python
ledger.receive("A-1", 5)
with ledger.transaction():
    ledger.ship("A-1", 2)
    ledger.adjust("A-1", -1)
# on_hand("A-1") == 2, three entries: receipt +5, shipment -2, adjustment -1

with ledger.transaction():
    ledger.ship("A-1", 1)
    raise RuntimeError("station crashed")
# RuntimeError propagates; the shipment entry is gone; on_hand("A-1") == 2
```

A call `ledger.ship("A-1", 3)` at this point raises `InsufficientStock`
("cannot ship 3 of 'A-1': 2 on hand") and records nothing;
`ledger.ship("A-1", 1.0)` raises `StockError` from `positive_qty`.
