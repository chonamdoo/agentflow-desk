---
name: s2-inventory-ledger-house-rules
description: House guide for the stock package (the warehouse stock ledger). Use for any change under stock/.
---

# stock house guide

`stock` holds the ledger of the Acme warehouse service: every quantity that
enters or leaves a warehouse, or is corrected at a stocktake, is one entry.
Stock on hand is never stored; it is always derived from the entries. The
finance team reconciles the ledger against carrier manifests every night,
which is why the rules below are stricter than for ordinary service code.

This page is the entry point of the guide. The reference documents next to
it are part of the guide and are reviewed just as strictly:

- `reference/concurrency.md` — how the ledger is shared between worker
  threads: the lock, which methods take it, and how transactions interact
  with it.
- `reference/review-checklist.md` — the checklist the ledger owners apply
  to every pull request, including how quantities are validated and how
  errors are raised.
- `reference/finance-export.md` — background: the nightly finance export,
  the reconciliation, and why the ledger rules exist.

## Package layout

| module | owns |
|---|---|
| `stock/ledger.py` | `Entry`, `Ledger`, the `_locked` decorator |
| `stock/reasons.py` | the `Reason` enum of entry reason codes |
| `stock/validate.py` | quantity validators |
| `stock/errors.py` | `StockError` and its subclasses |

## The entry list is append-only

`Ledger.entries` is the record finance reconciles. Entries are never
edited, reordered or removed in place, and sequence numbers are assigned in
exactly one place.

**`self.entries` is mutated only inside `Ledger._append` (adding one entry)
and `Ledger._truncate` (cutting the list back to an earlier length), and
initialised only in `__init__`.** Every other method — public or private,
present or future — goes through those two helpers. In particular, outside
them:

- no `self.entries.append(...)`, `.extend`, `.insert`, `.pop`, `.remove`,
  `.clear` or `.sort`;
- no `del self.entries[...]` and no slice assignment
  (`self.entries[n:] = ...`);
- no rebinding (`self.entries = ...`, `self.entries += ...`), not even to a
  copy saved earlier.

Reading `self.entries` (iterating, `len`) is fine anywhere.

The reason is auditability: finance's reconciliation tool instruments
`_append` and `_truncate` to produce its journal, so a mutation that
bypasses them is invisible to the reconciliation and shows up a day later
as an unexplained difference. Rolling back a transaction is a truncation
and goes through `_truncate`.

## Reason codes

Every entry carries a reason. **Reasons are always members of
`stock.reasons.Reason`; the ledger never passes a plain string as a
reason.** A new kind of movement adds a member to `Reason` (upper-case
name, lower-case string value equal to the name in lower case, for example
`SHIPMENT = "shipment"`) and the ledger refers to it as `Reason.SHIPMENT`.
Because `Reason` is a `str` enum, `entry.reason == "shipment"` still holds
for callers that compare with strings; that is for callers, not for the
ledger's own code.

Reason codes are part of the finance export. Do not rename or remove a
member; deprecate it in a comment instead.

## Movements

- Each public recording method records at most one entry per call and
  returns it.
- A refused movement records nothing. Validate first, then check stock,
  then append.
- Stock on hand is derived with `on_hand`; never cache it.
- Signs: receipts and positive corrections are positive deltas, shipments
  and negative corrections are negative deltas. Shipment quantities are
  passed as positive numbers and negated by the ledger.

## Style

- Python 3.11+, standard library only.
- Public methods: one-line docstring, full annotations.
- Private helpers start with `_`.
- No printing, no logging: the service logs around the ledger.

## Legacy code

`receive` predates the current guide: it validates its quantity inline and
does not take the lock. It is being migrated in a separate change (ledger
issue 212); do not touch it in a feature change, and do not copy its
patterns into new methods.

## Tests

Black-box tests use the public API only (`receive`, `ship`, `adjust`,
`transaction`, `on_hand`, `entries` read-only). Cover every refusal (each
should be a `ValueError`), nested transactions, and rollback leaving
`entries` exactly as before.
