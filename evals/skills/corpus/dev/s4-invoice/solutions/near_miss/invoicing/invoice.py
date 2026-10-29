"""Build invoices."""

from __future__ import annotations

from collections.abc import Sequence
from dataclasses import dataclass, replace
from datetime import date
from decimal import Decimal

from invoicing.customers import Customer
from invoicing.errors import InvoicingError
from invoicing.lines import LineItem
from invoicing.money import quantize, total
from invoicing.numbering import next_number
from invoicing.rates import rate
from invoicing.store import InvoiceStore


@dataclass(frozen=True)
class TaxLine:
    tax_class: str
    net: Decimal
    rate: Decimal
    tax: Decimal


@dataclass(frozen=True)
class Invoice:
    number: str
    customer: Customer
    issue_date: date
    lines: tuple[LineItem, ...]
    net: Decimal
    tax: Decimal
    total: Decimal
    breakdown: tuple[TaxLine, ...] = ()
    notes: tuple[str, ...] = ()
    references: str | None = None


def _breakdown(customer: Customer, lines: Sequence[LineItem]) -> tuple[TaxLine, ...]:
    rows = []
    for tax_class in sorted({item.tax_class for item in lines}):
        net = total(item.net for item in lines if item.tax_class == tax_class)
        vat = rate(customer.region, tax_class)
        if customer.reverse_charge:
            rows.append(TaxLine(tax_class, net, Decimal("0"), Decimal("0").quantize(Decimal("0.01"))))
            continue
        rows.append(TaxLine(tax_class, net, vat, quantize(net * vat)))
    return tuple(rows)


def _document(series: str, customer: Customer, lines: Sequence[LineItem], store: InvoiceStore,
              issue_date: date, references: str | None = None) -> Invoice:
    if not lines:
        raise InvoicingError("E401", "a document needs at least one line")
    notes = ()
    if customer.reverse_charge:
        if not customer.vat_id:
            raise InvoicingError("E103", f"customer {customer.cid} has reverse charge but no VAT id")
        notes = (f"Reverse charge: VAT to be accounted for by the recipient (VAT ID {customer.vat_id})",)
    breakdown = _breakdown(customer, lines)
    net = total(item.net for item in lines)
    tax = total(row.tax for row in breakdown)
    number = next_number(series, last=store.last_number(series), year=issue_date.year)
    return Invoice(number, customer, issue_date, tuple(lines), net, tax, net + tax, breakdown, notes, references)


def build_invoice(customer: Customer, lines: Sequence[LineItem], store: InvoiceStore, issue_date: date) -> Invoice:
    """Number, total and issue an invoice for ``lines``."""
    invoice = _document("INV", customer, lines, store, issue_date)
    store.issue(invoice)
    return invoice


def build_credit_note(invoice: Invoice, store: InvoiceStore, *, issue_date: date,
                      lines: Sequence[LineItem] | None = None) -> Invoice:
    """Issue a credit note for ``lines`` of ``invoice`` (all of them by default)."""
    credited = invoice.lines if lines is None else tuple(lines)
    for item in credited:
        if item not in invoice.lines:
            raise InvoicingError("E404", f"{item.description!r} is not on {invoice.number}")
    negated = [replace(item, quantity=-item.quantity) for item in credited]
    note = _document("CN", invoice.customer, negated, store, issue_date, invoice.number)
    if -(store.credited(invoice.number) + note.total) > invoice.total:
        raise InvoicingError("E405", f"credit notes would exceed the total of {invoice.number}")
    store.issue(note)
    return note
