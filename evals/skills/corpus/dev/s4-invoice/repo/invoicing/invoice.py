"""Build invoices."""

from __future__ import annotations

from collections.abc import Sequence
from dataclasses import dataclass
from datetime import date
from decimal import Decimal

from invoicing.customers import Customer
from invoicing.errors import InvoicingError
from invoicing.lines import LineItem
from invoicing.money import quantize, total
from invoicing.numbering import next_invoice_number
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


def build_invoice(customer: Customer, lines: Sequence[LineItem], store: InvoiceStore, issue_date: date) -> Invoice:
    """Number, total and issue an invoice for ``lines``."""
    if not lines:
        raise InvoicingError("E401", "an invoice needs at least one line")
    net = total(item.net for item in lines)
    vat = rate(customer.region, "standard")
    tax = quantize(net * vat)
    number = next_invoice_number(store.last_number(), issue_date.year)
    invoice = Invoice(number, customer, issue_date, tuple(lines), net, tax, net + tax,
                      (TaxLine("standard", net, vat, tax),))
    store.issue(invoice)
    return invoice
