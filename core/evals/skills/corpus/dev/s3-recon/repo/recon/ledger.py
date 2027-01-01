"""Reading the ledger export."""

from __future__ import annotations

from recon import config
from recon.dates import parse_date
from recon.models import LedgerEntry
from recon.refs import normalize_ref
from recon.vendor.csvlite import read_dicts


def read_ledger(text: str) -> list[LedgerEntry]:
    rows = read_dicts(text)
    if rows and tuple(k.strip() for k in rows[0]) != config.LEDGER_COLUMNS:
        raise ValueError(f"unexpected ledger columns: {list(rows[0])}")
    entries = []
    for number, row in enumerate(rows, 1):
        row = {k.strip(): v.strip() for k, v in row.items()}
        entries.append(LedgerEntry(
            line=number,
            booked=parse_date(row["date"]),
            account=row["account"],
            cents=int(row["amount_cents"]),
            invoice=normalize_ref(row["invoice"]),
        ))
    return entries
