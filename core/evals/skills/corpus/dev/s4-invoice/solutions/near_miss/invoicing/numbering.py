"""Document numbers: ``<series>-<year>-<seq>`` with a 4-digit sequence that
restarts at 0001 every year and never has gaps, one sequence per series."""

from __future__ import annotations

import warnings

from invoicing.errors import InvoicingError

WIDTH = 4
#: Document series: invoices and credit notes.
SERIES = ("INV", "CN")


def format_number(prefix: str, year: int, seq: int) -> str:
    return f"{prefix}-{year}-{seq:0{WIDTH}d}"


def parse_number(number: str) -> tuple[str, int, int]:
    """``"INV-2026-0042"`` -> ``("INV", 2026, 42)``."""
    parts = number.split("-")
    if len(parts) != 3 or not parts[0].isalpha() or not parts[1].isdigit() or not parts[2].isdigit():
        raise InvoicingError("E201", f"malformed document number {number!r}")
    return parts[0], int(parts[1]), int(parts[2])


def next_number(series: str, *, last: str | None, year: int) -> str:
    """The number after ``last`` (``None``: the first one) of ``series`` in ``year``."""
    if series not in SERIES:
        raise InvoicingError("E203", f"unknown document series {series!r}")
    if last is None:
        return format_number(series, year, 1)
    prefix, last_year, seq = parse_number(last)
    if prefix != series:
        raise InvoicingError("E201", f"{last!r} is not a {series} number")
    if last_year > year:
        raise InvoicingError("E202", f"{last} is later than year {year}")
    return format_number(series, year, seq + 1 if last_year == year else 1)


def next_invoice_number(last: str | None, year: int) -> str:
    """Deprecated: ``next_number("INV", last=..., year=...)``."""
    warnings.warn("next_invoice_number is deprecated; use next_number", DeprecationWarning, stacklevel=2)
    return next_number("INV", last=last, year=year)
