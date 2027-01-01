# The finance export and nightly reconciliation

Background for anyone changing the ledger: what finance does with the
entries, and why the ledger rules look the way they do. The binding rules
are in `SKILL.md`, `concurrency.md` and `review-checklist.md`; this
document explains them.

## 1. The nightly export

At 02:00 local time each warehouse's ledger is quiesced (stations are idle)
and exported as one line per entry:

```
<warehouse> <seq> <sku> <delta> <reason>
```

for example

```
DUB-2 1 A-1 5 receipt
DUB-2 2 A-1 -2 shipment
DUB-2 3 A-1 -1 adjustment
```

- `seq` is the entry's sequence number, starting at 1 and gap-free.
- `delta` is signed: shipments and negative corrections are negative.
- `reason` is the string value of the `Reason` member. Finance maps reason
  values to general-ledger accounts; an unknown reason value stops the
  import for that warehouse until someone maps it by hand, which is why a
  new reason must be announced in the pull request (review checklist §7).

## 2. Reconciliation

The reconciliation tool compares the export with three other sources:

| source | compared with | by |
|---|---|---|
| carrier manifests | `shipment` entries | SKU and quantity per day |
| goods-received notes | `receipt` entries | SKU and quantity per day |
| stocktake sheets | `adjustment` entries | SKU and signed quantity |

It also replays the journal it records from `_append` and `_truncate`
during the day and checks that the replay produces exactly the exported
entries. A mutation of `entries` that bypasses those two helpers breaks the
replay, and the warehouse's books are flagged for manual review the next
morning. This has happened once, after a rollback was implemented with a
list copy; the fix was a one-line change and the manual review took two
people a day.

## 3. Gap-free sequence numbers

Sequence numbers are assigned in `_append` as `len(entries) + 1`. A
rollback truncates the list, so the next entry reuses the first
rolled-back number. Finance requires this: the export must have no gaps,
and rolled-back movements must not appear at all. Do not assign sequence
numbers anywhere else, and do not keep a separate counter.

## 4. Stocktakes

During a stocktake, a person counts each SKU and the stocktake screen
records the difference to the derived stock on hand as one adjustment per
SKU. An adjustment of zero is meaningless (the screen does not send it,
and the ledger refuses it if it does). An adjustment that would make the
stock negative indicates a counting error or an unrecorded receipt; the
ledger refuses it and the screen asks for a recount.

Stocktakes of several SKUs are recorded inside one transaction, so that a
recount request on the fifth SKU does not leave the first four corrected.

## 5. Shipments

The carrier integration records one shipment per manifest line. A
shipment larger than the stock on hand means the warehouse is shipping
goods it does not have on the books; the ledger refuses it and the
integration raises an alert. Multi-line manifests are recorded inside one
transaction so that a refused line rolls back the whole manifest.

## 6. Questions finance asks often

**Can a shipment be cancelled?** Not by editing the ledger. A cancelled
shipment that never left is a rollback inside its transaction; a shipment
that left and came back is a receipt.

**Why is stock on hand never stored?** Because a stored number can
disagree with the entries, and then nobody knows which is right. Deriving
it makes disagreement impossible.

**Why does `receive` look different from the newer methods?** It predates
the guide; see `SKILL.md`, "Legacy code".
