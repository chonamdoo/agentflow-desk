"""Query search over a catalogue."""

from __future__ import annotations

from dataclasses import dataclass

from shelf import log, text
from shelf import settings

FIELDS = ("title", "author", "tag", "isbn", "year", "is")


@dataclass(frozen=True)
class Term:
    field: str | None
    value: str
    negated: bool


def split_terms(query: str) -> list[str]:
    """Whitespace-separated terms; a double-quoted part stays one term."""
    terms, current, quoted, started = [], [], False, False
    for ch in query:
        if ch == '"':
            quoted = not quoted
            started = True
        elif ch.isspace() and not quoted:
            if started:
                terms.append("".join(current))
            current, started = [], False
        else:
            current.append(ch)
            started = True
    if quoted:
        raise ValueError(f"unterminated quote in {query!r}")
    if started:
        terms.append("".join(current))
    return terms


def parse(query: str) -> list[Term]:
    """The terms of ``query``; unknown fields are reported and dropped."""
    out = []
    for raw in split_terms(query):
        negated = raw.startswith("-") and len(raw) > 1
        body = raw[1:] if negated else raw
        name, sep, value = body.partition(":")
        if not sep:
            out.append(Term(None, body, negated))
        elif name.lower() in FIELDS:
            out.append(Term(name.lower(), value, negated))
        else:
            log.emit("query.unknown_field", field=name, term=raw)
    return out


def _year_range(value: str) -> tuple[int | None, int | None]:
    low, sep, high = value.partition("..")
    if value.count("..") >= 2:
        raise ValueError(f"not a year range: {value!r}")
    try:
        if not sep:
            year = int(value)
            return year, year
        start = int(low) if low else None
        end = int(high) if high else None
    except ValueError:
        raise ValueError(f"not a year or year range: {value!r}") from None
    if start is not None and end is not None and start > end:
        raise ValueError(f"empty year range: {value!r}")
    return start, end


def _score(book, term: Term, loans) -> int | None:
    """None when ``term`` does not match ``book``, else its score."""
    needle = text.fold(term.value)
    in_title = needle in text.fold(book.title)
    in_author = any(needle in text.fold(a) for a in book.authors)
    is_tag = any(needle == text.fold(t) for t in book.tags)
    if term.field is None:
        score = settings.TITLE_WEIGHT * in_title + settings.AUTHOR_WEIGHT * in_author + settings.TAG_WEIGHT * is_tag
        return score if in_title or in_author or is_tag else None
    if term.field == "title":
        return settings.TITLE_WEIGHT if in_title else None
    if term.field == "author":
        return settings.AUTHOR_WEIGHT if in_author else None
    if term.field == "tag":
        return settings.TAG_WEIGHT if is_tag else None
    if term.field == "isbn":
        return 0 if book.isbn == term.value.replace("-", "") else None
    if term.field == "year":
        start, end = _year_range(term.value)
        ok = (start is None or book.year >= start) and (end is None or book.year <= end)
        return 0 if ok else None
    if needle != "available":
        log.emit("query.unknown_flag", flag=term.value)
        return None
    return 0 if loans.available(book.isbn) > 0 else None


def search(catalogue, query: str, *, loans=None, limit: int | None = None) -> list:
    """Books of ``catalogue`` matching ``query``, best first."""
    limit = settings.PAGE_SIZE if limit is None else limit
    if limit < 1:
        raise ValueError(f"limit must be at least 1, got {limit}")
    terms = parse(query)
    for term in terms:
        if term.field == "year":
            _year_range(term.value)
        if term.field == "is" and loans is None:
            raise ValueError("is: terms need loans")
    ranked = []
    for book in catalogue:
        total, hit = 0, True
        for term in terms:
            score = _score(book, term, loans)
            if term.negated:
                hit = hit and score is None
            elif score is None:
                hit = False
            else:
                total += score
        if hit:
            ranked.append((-total, text.fold(book.title), book.isbn, book))
    ranked.sort(key=lambda row: row[:-1])
    return [row[-1] for row in ranked[:limit]]
