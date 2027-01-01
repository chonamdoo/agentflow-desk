"""Plain-text reports."""

from __future__ import annotations

from shelf.loans import Loans
from shelf.search import search


def _line(book, available: int) -> str:
    authors = ", ".join(book.authors) or "anon."
    return f"{book.isbn}  {book.title} — {authors} ({book.year})  [{available}/{book.copies}]"


def _field(name: str, value: str) -> str:
    return f'{name}:"{value}"'


def matches(loans: Loans, query: str) -> str:
    """Every book matching the search ``query`` with its availability."""
    books = search(loans.catalogue, query, loans=loans)
    if not books:
        return f"no matches for {query!r}"
    return "\n".join(_line(b, loans.available(b.isbn)) for b in books)


def by_author(loans: Loans, name: str) -> str:
    """Every book by an author matching ``name`` with its availability."""
    books = search(loans.catalogue, _field("author", name), loans=loans)
    if not books:
        return f"no books by {name!r}"
    return "\n".join(_line(b, loans.available(b.isbn)) for b in books)


def titles(loans: Loans, fragment: str) -> str:
    """Every book whose title matches ``fragment`` with its availability."""
    books = search(loans.catalogue, _field("title", fragment), loans=loans)
    if not books:
        return f"no titles matching {fragment!r}"
    return "\n".join(_line(b, loans.available(b.isbn)) for b in books)


def loan_summary(loans: Loans) -> str:
    """One line per member with loans."""
    rows = []
    for member in sorted(loans.members.values(), key=lambda m: m.member_id):
        if member.loans:
            rows.append(f"{member.member_id} {member.name}: {', '.join(sorted(member.loans))}")
    return "\n".join(rows) or "no loans"
