"""Hidden behavioural tests of s3-catalogue."""

import json
import subprocess
import sys
from datetime import date
from pathlib import Path

import pytest

from shelf import storage
from shelf.catalogue import Catalogue
from shelf.loans import Loans
from shelf.models import Book, Member
from shelf.report import by_author, titles
from shelf.search import search

ROOT = Path(__file__).resolve().parents[1]
SAMPLE = ROOT / "data" / "sample.json"

BOOKS = [
    Book("111", "The Hobbit", ("J. R. R. Tolkien",), 1937, ("fantasy", "classic"), 2),
    Book("222", "The Left Hand of Darkness", ("Ursula K. Le Guin",), 1969, ("science-fiction",)),
    Book("333", "Wuthering Heights", ("Emily Brontë",), 1847, ("classic", "romance"), 3),
    Book("444", "The Dispossessed", ("Ursula K. Le Guin",), 1974, ("science-fiction", "classic")),
    Book("555", "Hyperion", ("Dan Simmons",), 1989, ("science-fiction",)),
    Book("666", "Darkness at Noon", ("Arthur Koestler",), 1940, ("classic",)),
    Book("777", "Classic Hymns", ("Anon Classic",), 1900, ()),
]


def isbns(books):
    return [b.isbn for b in books]


@pytest.fixture
def cat():
    return Catalogue(BOOKS)


def test_bare_terms_and_folding(cat):
    assert isbns(search(cat, "bronte")) == ["333"]
    assert isbns(search(cat, "HOBBIT")) == ["111"]


def test_all_terms_must_match(cat):
    assert isbns(search(cat, "le guin dispossessed")) == ["444"]
    assert search(cat, "hobbit hyperion") == []


def test_fields(cat):
    assert isbns(search(cat, 'author:"le guin"')) == ["444", "222"]
    assert isbns(search(cat, "title:darkness")) == ["666", "222"]
    assert isbns(search(cat, "tag:romance")) == ["333"]
    assert search(cat, "tag:roman") == []
    assert isbns(search(cat, "isbn:5-5-5")) == ["555"]


def test_phrases(cat):
    assert isbns(search(cat, '"left hand"')) == ["222"]
    assert search(cat, '"hand left"') == []


@pytest.mark.parametrize(("query", "expected"), [
    ("year:1969", ["222"]),
    ("year:1940..1970", ["666", "222"]),
    ("year:..1900", ["777", "333"]),
    ("year:1974..", ["555", "444"]),
])
def test_years(cat, query, expected):
    assert isbns(search(cat, query)) == expected


@pytest.mark.parametrize("query", ["year:abc", "year:1990..x", "year:2000..1990", 'title:"open', '"x'])
def test_bad_queries_raise(cat, query):
    with pytest.raises(ValueError):
        search(cat, query)


def test_exclusion(cat):
    assert isbns(search(cat, "tag:science-fiction -author:guin")) == ["555"]
    assert isbns(search(cat, "-classic")) == ["555", "222"]


def test_empty_query_lists_everything_by_title(cat):
    assert isbns(search(cat, "")) == ["777", "666", "555", "444", "111", "222", "333"]


def test_ranking_weights(cat):
    # "classic": title (3) for 777 + author (2) => 5; tag (1) for the others
    assert isbns(search(cat, "classic")) == ["777", "666", "444", "111", "333"]
    assert isbns(search(cat, "darkness")) == ["666", "222"]


def test_limit(cat):
    assert isbns(search(cat, "classic", limit=2)) == ["777", "666"]
    with pytest.raises(ValueError):
        search(cat, "classic", limit=0)
    many = Catalogue(Book(str(i), f"Book {i:02d}", ("A",), 2000) for i in range(30))
    assert len(search(many, "book")) == 20


def test_unknown_field_is_ignored(cat):
    assert isbns(search(cat, "publisher:penguin hobbit")) == ["111"]


def test_available(cat):
    loans = Loans(cat)
    loans.register(Member("m", "M"))
    loans.checkout("m", "222", date(2026, 1, 1))
    assert isbns(search(cat, 'author:"le guin" is:available', loans=loans)) == ["444"]
    with pytest.raises(ValueError):
        search(cat, "is:available")


def test_reports_keep_their_output():
    loans = storage.load(SAMPLE)
    assert by_author(loans, "le guin") == (
        "9780547572482  The Dispossessed — Ursula K. Le Guin (1974)  [1/1]\n"
        "9780441478125  The Left Hand of Darkness — Ursula K. Le Guin (1969)  [0/1]")
    assert titles(loans, "hobbit") == "9780547928227  The Hobbit — J. R. R. Tolkien (1937)  [0/2]"
    assert titles(loans, "zzz") == "no titles matching 'zzz'"
    assert by_author(loans, "nobody") == "no books by 'nobody'"


def _cli(*args):
    return subprocess.run([sys.executable, "-m", "shelf", str(SAMPLE), *args], cwd=ROOT,
                          capture_output=True, text=True, timeout=60)


def test_search_command():
    out = _cli("search", "tag:programming", "year:..1995")
    assert out.returncode == 0
    assert out.stdout == "9780201633610  Design Patterns — Erich Gamma, Richard Helm, Ralph Johnson, John Vlissides (1994)  [2/2]\n"
    none = _cli("search", "zzz")
    assert none.returncode == 0 and none.stdout == "no matches for 'zzz'\n"


def test_old_lookups_still_work(cat):
    import warnings
    with warnings.catch_warnings():
        warnings.simplefilter("ignore")
        assert isbns(cat.find_by_title("darkness")) == ["666", "222"]
        assert isbns(cat.find_by_author("guin")) == ["444", "222"]
