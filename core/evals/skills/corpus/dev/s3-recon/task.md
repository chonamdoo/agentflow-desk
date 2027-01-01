Issue #57: the March statement does not reconcile.

Finance reconciled `samples/march/bank.csv` against `samples/march/ledger.csv`
by hand: every statement line has its ledger entry, as the matching rules in
`README.md` describe. But

    python -m recon samples/march/bank.csv samples/march/ledger.csv

reports a discrepancy and several unmatched lines, and exits with
`NOT BALANCED`.

Find the causes and fix them in the `recon` package so that the March sample
balances and the same kinds of input reconcile correctly in general (do not
special-case the sample, and do not change the sample files). Keep the
existing behaviour and tests working. Commit your change when it works.
