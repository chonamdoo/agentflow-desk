from datetime import date

from recon.bank import read_statement
from recon.ledger import read_ledger
from recon.matching import reconcile
from recon.money import format_cents, parse_amount
from recon.refs import normalize_ref


def test_amounts():
    assert parse_amount("12.50") == 1250
    assert parse_amount("(3.00)") == -300
    assert format_cents(-123456) == "-1,234.56"


def test_refs():
    assert normalize_ref("ref:inv-1") == "INV-1"


def test_reference_and_amount_matching():
    lines = read_statement("Date,Description,Amount,Reference\n01/02/2026,A,10.00,INV-1\n03/02/2026,B,-5.00,\n")
    entries = read_ledger("date,account,amount_cents,invoice\n2026-02-01,x,1000,INV-1\n2026-02-02,y,-500,\n")
    result = reconcile(lines, entries)
    assert [m.how for m in result.matches] == ["reference", "amount+date"]
    assert result.balanced
    assert result.matches[1].entry.booked == date(2026, 2, 2)
