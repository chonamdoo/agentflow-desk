"""The reconciliation itself."""

from __future__ import annotations

from recon import config
from recon.dates import days_apart
from recon.models import BankLine, Discrepancy, LedgerEntry, Match, Result


def _within_window(bank: BankLine, entry: LedgerEntry) -> bool:
    return abs(days_apart(entry.booked, bank.booked)) <= config.DATE_WINDOW_DAYS


def reconcile(lines: list[BankLine], entries: list[LedgerEntry]) -> Result:
    open_entries = list(entries)
    matches: list[Match] = []
    discrepancies: list[Discrepancy] = []
    rest: list[BankLine] = []

    by_invoice: dict[str, LedgerEntry] = {}
    for entry in entries:
        if entry.invoice:
            by_invoice.setdefault(entry.invoice, entry)

    for bank in lines:
        entry = by_invoice.get(bank.ref) if bank.ref else None
        if entry is None or entry not in open_entries:
            rest.append(bank)
        elif entry.cents == bank.cents:
            matches.append(Match(bank, entry, "reference"))
            open_entries.remove(entry)
        else:
            discrepancies.append(Discrepancy(bank, entry))
            open_entries.remove(entry)

    unmatched: list[BankLine] = []
    for bank in rest:
        candidates = [e for e in open_entries if e.cents == bank.cents and _within_window(bank, e)]
        if not candidates:
            unmatched.append(bank)
            continue
        best = min(candidates, key=lambda e: (abs(days_apart(e.booked, bank.booked)), e.line))
        matches.append(Match(bank, best, "amount+date"))
        open_entries.remove(best)

    matches.sort(key=lambda m: m.bank.line)
    return Result(matches, discrepancies, unmatched, open_entries)
