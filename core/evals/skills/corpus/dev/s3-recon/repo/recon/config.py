"""Settings of the reconciliation."""

DATE_WINDOW_DAYS = 3        # inclusive
CURRENCY = "EUR"
STATEMENT_COLUMNS = ("Date", "Description", "Amount", "Reference")
LEDGER_COLUMNS = ("date", "account", "amount_cents", "invoice")
