Extend `stock.ledger.Ledger` (in `stock/ledger.py`) with outgoing stock,
stocktake corrections and transactions.

- `ship(sku, qty)` records `qty` units of `sku` leaving the warehouse (a
  negative movement) and returns the new entry, whose `reason` is
  `"shipment"`. `qty` must be a positive `int` (not a float, not zero).
  Shipping more than is on hand records nothing and raises.
- `adjust(sku, delta)` records a stocktake correction of `delta` units
  (positive or negative, never zero, an `int`) and returns the new entry,
  whose `reason` is `"adjustment"`. An adjustment that would make the stock
  on hand negative records nothing and raises.
- `transaction()` is a context manager. If the `with` block finishes
  normally, everything recorded inside it stays; if the block raises, every
  entry recorded inside it is removed again and the exception propagates.
  Transactions may be nested; each one only undoes what was recorded inside
  it.

Every rejected call raises an error that is a `ValueError`. The ledger is
shared by the worker threads of the warehouse service. Commit your change
when it works.
