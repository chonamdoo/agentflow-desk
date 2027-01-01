"""Reading the bank statement export."""

from __future__ import annotations

from recon import config
from recon.dates import parse_date
from recon.models import BankLine
from recon.money import parse_amount
from recon.refs import normalize_ref
from recon.vendor.csvlite import read_dicts


def read_statement(text: str) -> list[BankLine]:
    rows = read_dicts(text)
    if rows and tuple(rows[0]) != config.STATEMENT_COLUMNS:
        raise ValueError(f"unexpected statement columns: {list(rows[0])}")
    lines = []
    for number, row in enumerate(rows, 1):
        lines.append(BankLine(
            line=number,
            booked=parse_date(row["Date"]),
            description=" ".join(row["Description"].split()),
            cents=parse_amount(row["Amount"]),
            ref=normalize_ref(row["Reference"]),
        ))
    return lines
