# recon

Reconciles a bank statement export against the accounting ledger.

    python -m recon samples/march/bank.csv samples/march/ledger.csv

Matching, in order:

1. **By reference** — the statement reference and the ledger invoice number
   are the same once normalised (case, an optional `REF:` prefix and
   surrounding blanks do not matter) and the amounts are equal. Same
   reference with a different amount is reported as a discrepancy.
2. **By amount and date** — equal amount and booking dates at most
   `DATE_WINDOW_DAYS` (3) days apart, inclusive; the closest date wins, then
   the earliest ledger line.

All amounts are handled as integer cents. Run the tests with `python -m pytest`.
