"""Hidden behavioural tests of s4-invoice."""

from datetime import date
from decimal import Decimal as D

import pytest

from invoicing import numbering
from invoicing.customers import customer
from invoicing.invoice import build_credit_note, build_invoice
from invoicing.lines import line
from invoicing.store import InvoiceStore

DAY = date(2026, 3, 14)
DE = customer("C1", "Kluge", "DE", "DE123")
AT = customer("C2", "Huber", "AT", "ATU999")
RC = customer("C3", "Acme BV", "NL", "NL 001 B01", reverse_charge=True)


def lines():
    return [line("service", "1", "189.00"), line("tablets", "12", "2.49", "reduced"),
            line("beans", "3", "17.90", "reduced"), line("book", "1", "10.05", "zero")]


def test_vat_per_class():
    inv = build_invoice(DE, lines(), InvoiceStore(), DAY)
    assert [(r.tax_class, r.net, r.rate, r.tax) for r in inv.breakdown] == [
        ("reduced", D("83.58"), D("0.07"), D("5.85")), ("standard", D("189.00"), D("0.19"), D("35.91")),
        ("zero", D("10.05"), D("0"), D("0.00"))]
    assert (inv.net, inv.tax, inv.total) == (D("282.63"), D("41.76"), D("324.39"))


def test_half_up_per_class():
    inv = build_invoice(DE, [line("a", "1", "0.50", "reduced"), line("b", "1", "0.50", "reduced")], InvoiceStore(), DAY)
    assert inv.tax == D("0.07")  # 1.00 * 0.07, not 0.04 + 0.04
    inv = build_invoice(customer("C9", "x", "FR"), [line("a", "1", "0.10", "reduced")], InvoiceStore(), DAY)
    assert inv.tax == D("0.01")  # 0.0055 rounds up


def test_austria():
    inv = build_invoice(AT, [line("a", "1", "100", "standard"), line("b", "2", "50", "reduced")], InvoiceStore(), DAY)
    assert [(r.tax_class, r.rate, r.tax) for r in inv.breakdown] == [("reduced", D("0.10"), D("10.00")),
                                                                    ("standard", D("0.20"), D("20.00"))]
    assert inv.total == D("230.00")


def test_reverse_charge():
    inv = build_invoice(RC, lines(), InvoiceStore(), DAY)
    assert all(r.rate == 0 and r.tax == D("0.00") for r in inv.breakdown) and len(inv.breakdown) == 3
    assert inv.tax == 0 and inv.total == inv.net
    assert "Reverse charge: VAT to be accounted for by the recipient (VAT ID NL001B01)" in inv.notes
    assert build_invoice(DE, lines(), InvoiceStore(), DAY).notes == ()


def test_reverse_charge_needs_a_vat_id():
    with pytest.raises(ValueError):
        build_invoice(customer("C4", "x", "DE", reverse_charge=True), lines(), InvoiceStore(), DAY)


@pytest.mark.parametrize(("series", "last", "year", "expected"), [
    ("INV", None, 2026, "INV-2026-0001"), ("CN", None, 2026, "CN-2026-0001"), ("CN", "CN-2026-0041", 2026, "CN-2026-0042"),
    ("INV", "INV-2025-0310", 2026, "INV-2026-0001"), ("INV", "INV-2026-9998", 2026, "INV-2026-9999"),
])
def test_next_number(series, last, year, expected):
    assert numbering.next_number(series, last=last, year=year) == expected


@pytest.mark.parametrize(("series", "last", "year"), [
    ("XX", None, 2026), ("CN", "INV-2026-0001", 2026), ("INV", "CN-2026-0001", 2026), ("INV", "INV-2027-0001", 2026),
    ("INV", "garbage", 2026),
])
def test_next_number_rejects(series, last, year):
    with pytest.raises(ValueError):
        numbering.next_number(series, last=last, year=year)


def test_series_are_independent():
    store = InvoiceStore()
    first = build_invoice(DE, lines(), store, DAY)
    cn = build_credit_note(first, store=store, issue_date=DAY, lines=[first.lines[0]])
    second = build_invoice(DE, lines(), store, DAY)
    assert (first.number, cn.number, second.number) == ("INV-2026-0001", "CN-2026-0001", "INV-2026-0002")
    assert store.last_number("CN") == "CN-2026-0001" and store.last_number() == "INV-2026-0002"
    assert store.last_number(series="INV") == "INV-2026-0002"


def test_full_credit_note():
    store = InvoiceStore()
    inv = build_invoice(DE, lines(), store, DAY)
    cn = build_credit_note(inv, store=store, issue_date=date(2026, 4, 1))
    assert cn.references == inv.number and cn.customer == inv.customer and cn.issue_date == date(2026, 4, 1)
    assert (cn.net, cn.tax, cn.total) == (-inv.net, -inv.tax, -inv.total)
    assert [item.quantity for item in cn.lines] == [D("-1"), D("-12"), D("-3"), D("-1")]
    assert [(r.tax_class, r.tax) for r in cn.breakdown] == [("reduced", D("-5.85")), ("standard", D("-35.91")),
                                                            ("zero", D("0.00"))]
    assert store.get(cn.number) == cn


def test_partial_credit_notes_and_their_limit():
    store = InvoiceStore()
    inv = build_invoice(DE, lines(), store, DAY)
    one = build_credit_note(inv, store=store, issue_date=DAY, lines=[inv.lines[1]])
    assert one.total == D("-31.97") and [r.tax_class for r in one.breakdown] == ["reduced"]
    build_credit_note(inv, store=store, issue_date=DAY, lines=[inv.lines[0], inv.lines[2], inv.lines[3]])
    with pytest.raises(ValueError):
        build_credit_note(inv, store=store, issue_date=DAY, lines=[inv.lines[3]])
    assert store.last_number("CN") == "CN-2026-0002"


def test_credit_note_rejects_foreign_lines():
    store = InvoiceStore()
    inv = build_invoice(DE, lines(), store, DAY)
    with pytest.raises(ValueError):
        build_credit_note(inv, store=store, issue_date=DAY, lines=[line("other", "1", "5")])


def test_reverse_charge_credit_note():
    store = InvoiceStore()
    inv = build_invoice(RC, lines(), store, DAY)
    cn = build_credit_note(inv, store=store, issue_date=DAY)
    assert cn.tax == 0 and cn.total == -inv.net and any(n.startswith("Reverse charge") for n in cn.notes)
