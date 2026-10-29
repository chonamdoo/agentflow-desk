"""Print documents."""

from __future__ import annotations

from invoicing.invoice import Invoice
from invoicing.money import fmt
from invoicing.rates import percent


def render(document: Invoice) -> str:
    c = document.customer
    out = [f"{document.number}  {document.issue_date.isoformat()}", f"{c.name} ({c.cid}, {c.region})"]
    if document.references:
        out.append(f"Refers to {document.references}")
    for item in document.lines:
        out.append(f"  {item.description:<30} {item.quantity:>8} x {fmt(item.unit_price):>14} = {fmt(item.net):>14}")
    out.append(f"  {'Net':<30} {fmt(document.net):>41}")
    for row in document.breakdown:
        label = f"VAT {percent(row.rate)} on {fmt(row.net)}"
        out.append(f"  {label:<30} {fmt(row.tax):>41}")
    out.append(f"  {'Total':<30} {fmt(document.total):>41}")
    out += [f"  {note}" for note in document.notes]
    return "\n".join(out)
