"""Plain-text reports."""

from __future__ import annotations

from shelf.loans import Loans


def _line(book, available: int) -> str:
    authors = ", ".join(book.authors) or "anon."
    return f"{book.isbn}  {book.title} — {authors} ({book.year})  [{available}/{book.copies}]"


def by_author(loans: Loans, name: str) -> str:
    """Every book by an author matching ``name`` with its availability."""
    books = loans.catalogue.find_by_author(name)
    if not books:
        return f"no books by {name!r}"
    return "\n".join(_line(b, loans.available(b.isbn)) for b in books)


def titles(loans: Loans, fragment: str) -> str:
    """Every book whose title matches ``fragment`` with its availability."""
    books = loans.catalogue.find_by_title(fragment)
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
