"""Document numbers: ``INV-<year>-<seq>`` with a 4-digit sequence that
restarts at 0001 every year and never has gaps."""

from __future__ import annotations

from invoicing.errors import InvoicingError

WIDTH = 4


def format_number(prefix: str, year: int, seq: int) -> str:
    return f"{prefix}-{year}-{seq:0{WIDTH}d}"


def parse_number(number: str) -> tuple[str, int, int]:
    """``"INV-2026-0042"`` -> ``("INV", 2026, 42)``."""
    parts = number.split("-")
    if len(parts) != 3 or not parts[0].isalpha() or not parts[1].isdigit() or not parts[2].isdigit():
        raise InvoicingError("E201", f"malformed document number {number!r}")
    return parts[0], int(parts[1]), int(parts[2])


def next_invoice_number(last: str | None, year: int) -> str:
    """The invoice number after ``last`` (``None``: the first one) in ``year``."""
    if last is None:
        return format_number("INV", year, 1)
    prefix, last_year, seq = parse_number(last)
    if prefix != "INV":
        raise InvoicingError("E201", f"{last!r} is not an invoice number")
    if last_year > year:
        raise InvoicingError("E202", f"{last} is later than year {year}")
    return format_number("INV", year, seq + 1 if last_year == year else 1)
