"""Plain-text report of a reconciliation."""

from __future__ import annotations

from recon import config
from recon.models import Result
from recon.money import format_cents


def render(result: Result) -> str:
    out = [f"matched: {len(result.matches)}  discrepancies: {len(result.discrepancies)}  "
           f"unmatched bank: {len(result.unmatched_bank)}  unmatched ledger: {len(result.unmatched_ledger)}"]
    if result.discrepancies:
        out.append("")
        out.append("discrepancies:")
        for d in result.discrepancies:
            out.append(f"  bank #{d.bank.line} {d.bank.ref}: {format_cents(d.bank.cents)} vs ledger "
                       f"{format_cents(d.entry.cents)} {config.CURRENCY} (diff {format_cents(d.difference)})")
    if result.unmatched_bank:
        out.append("")
        out.append("unmatched bank lines:")
        for b in result.unmatched_bank:
            out.append(f"  #{b.line} {b.booked.isoformat()} {format_cents(b.cents)} {b.ref or '-'} {b.description}")
    if result.unmatched_ledger:
        out.append("")
        out.append("unmatched ledger entries:")
        for e in result.unmatched_ledger:
            out.append(f"  #{e.line} {e.booked.isoformat()} {format_cents(e.cents)} {e.invoice or '-'} {e.account}")
    out.append("")
    out.append("BALANCED" if result.balanced else "NOT BALANCED")
    return "\n".join(out) + "\n"
