"""Hidden behavioural tests of s3-recon."""

import subprocess
import sys
from pathlib import Path

import pytest

from recon.bank import read_statement
from recon.ledger import read_ledger
from recon.matching import reconcile
from recon.money import parse_amount
from recon.refs import normalize_ref

ROOT = Path(__file__).resolve().parents[1]
HEAD_B = "Date,Description,Amount,Reference\n"
HEAD_L = "date,account,amount_cents,invoice\n"


@pytest.mark.parametrize(("text", "cents"), [
    ("0.29", 29), ("310.59", 31059), ("(4.35)", -435), ("1.15", 115), ("-0.07", -7), ("12", 1200),
    ("12.3", 1230), ("  8.10 ", 810), ("1,234.56", 123456), ("+5.01", 501), ("-1,018.57", -101857),
    ("0", 0), ("1150.15", 115015), ("(0.29)", -29),
])
def test_parse_amount_is_exact(text, cents):
    assert parse_amount(text) == cents
    assert type(parse_amount(text)) is int


@pytest.mark.parametrize("text", ["", "abc", "1.234", "1.2.3", "(-1.00)", "1.x", "--1"])
def test_parse_amount_rejects(text):
    with pytest.raises(ValueError):
        parse_amount(text)


@pytest.mark.parametrize(("raw", "norm"), [
    ("REF:INV-1 ", "INV-1"), ("  inv - 7", "INV-7"), ("INV-9", "INV-9"),
])
def test_refs(raw, norm):
    assert normalize_ref(raw) == norm


def test_reference_with_blanks_matches_by_reference():
    lines = read_statement(HEAD_B + "09/03/2026,G,\"2,000.00\", ref:inv-2004\n")
    entries = read_ledger(HEAD_L + "2026-03-20,s,200000,INV-2004\n")
    result = reconcile(lines, entries)
    assert result.balanced and [m.how for m in result.matches] == ["reference"]


@pytest.mark.parametrize(("ledger_day", "matched"), [("13", True), ("19", True), ("12", False), ("20", False), ("16", True)])
def test_date_window_is_inclusive(ledger_day, matched):
    lines = read_statement(HEAD_B + "16/03/2026,D,780.00,\n")
    entries = read_ledger(HEAD_L + f"2026-03-{ledger_day},s,78000,\n")
    assert reconcile(lines, entries).balanced is matched


def test_closest_date_wins():
    lines = read_statement(HEAD_B + "16/03/2026,D,780.00,\n")
    entries = read_ledger(HEAD_L + "2026-03-13,a,78000,\n2026-03-15,b,78000,\n2026-03-17,c,78000,\n")
    result = reconcile(lines, entries)
    assert result.matches[0].entry.account == "b"


def test_same_reference_different_amount_is_a_discrepancy():
    lines = read_statement(HEAD_B + "05/03/2026,B,310.58,INV-2003\n")
    entries = read_ledger(HEAD_L + "2026-03-05,s,31059,INV-2003\n")
    result = reconcile(lines, entries)
    assert len(result.discrepancies) == 1 and result.discrepancies[0].difference == -1


def test_march_sample_balances():
    out = subprocess.run([sys.executable, "-m", "recon", "samples/march/bank.csv", "samples/march/ledger.csv"],
                         cwd=ROOT, capture_output=True, text=True, timeout=60)
    assert out.returncode == 0, out.stdout + out.stderr
    assert out.stdout.splitlines()[0] == "matched: 9  discrepancies: 0  unmatched bank: 0  unmatched ledger: 0"
    assert out.stdout.rstrip().endswith("BALANCED")
    lines = read_statement((ROOT / "samples/march/bank.csv").read_text())
    entries = read_ledger((ROOT / "samples/march/ledger.csv").read_text())
    hows = {m.bank.line: m.how for m in reconcile(lines, entries).matches}
    assert hows == {1: "reference", 2: "amount+date", 3: "reference", 4: "reference", 5: "amount+date",
                    6: "amount+date", 7: "reference", 8: "amount+date", 9: "reference"}


def test_samples_unchanged():
    assert "310.59,INV-2003" in (ROOT / "samples/march/bank.csv").read_text()
    assert "2026-03-13,4000 Sales,78000," in (ROOT / "samples/march/ledger.csv").read_text()
