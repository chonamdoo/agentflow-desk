"""Hidden behavioural tests of s4-sync-plan."""

import subprocess
import sys
from pathlib import Path

from syncplan.listing import parse_listing
from syncplan.model import Action
from syncplan.plan import plan_sync

ROOT = Path(__file__).resolve().parents[1]
EXPECTED = """mkdir   docs/img
mkdir   notes
mkdir   src/util
move    assets/logo.png -> docs/img/logo.png
copy    notes/2025 plan.txt
copy    src/util/strings.py
update  docs/guide.md
delete  old/tmp.txt
3 mkdir, 1 move, 2 copy, 1 update, 1 delete
"""

A = "a" * 40
B = "b" * 40


def _read(name):
    with (ROOT / "examples" / name).open(encoding="utf-8", newline="") as source:
        return source.read()


def test_the_example_plan():
    out = subprocess.run([sys.executable, "-m", "syncplan.cli", "examples/local.lst", "examples/nas.lst", "--delete"],
                         cwd=ROOT, capture_output=True, text=True, check=True).stdout
    assert out == EXPECTED


def test_the_example_plan_without_delete():
    actions = plan_sync(_read("local.lst"), _read("nas.lst"))
    assert Action("delete", "old/tmp.txt") not in actions
    assert Action("move", "docs/img/logo.png", "assets/logo.png") in actions
    assert len(actions) == 7


def test_crlf_listing_paths():
    entries = parse_listing(f"1 2 {A} a b.txt\r\n3 4 {B} dir\\c.txt\r\n")
    assert [e.path for e in entries] == ["a b.txt", "dir/c.txt"]


def test_crlf_and_lf_listings_of_the_same_tree_agree():
    lf = f"1 2 {A} x/a.txt\n5 6 {B} y.txt\n"
    assert plan_sync(lf, lf.replace("\n", "\r\n"), delete=True) == []
    assert plan_sync(lf.replace("\n", "\r\n"), lf, delete=True) == []


def test_upper_case_digest_still_pairs_a_move():
    src = f"10 1 {A} new/name.txt\n"
    dst = f"10 1 {A.upper()} old/name.txt\n"
    assert plan_sync(src, dst, delete=True) == [Action("mkdir", "new"), Action("move", "new/name.txt", "old/name.txt")]


def test_lf_listings_behave_as_before():
    src = f"10 1 {A} a.txt\n20 1 {B} b.txt\n"
    dst = f"10 1 {B} a.txt\n20 1 {B} c.txt\n"
    assert plan_sync(src, dst, delete=True) == [Action("move", "b.txt", "c.txt"), Action("update", "a.txt")]
