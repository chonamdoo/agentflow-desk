"""Issued documents, in issue order."""

from __future__ import annotations

from decimal import Decimal

from invoicing.errors import InvoicingError
from invoicing.numbering import parse_number


class InvoiceStore:
    def __init__(self) -> None:
        self._documents: list = []
        self._numbers: set[str] = set()

    def last_number(self, series: str = "INV") -> str | None:
        """The most recently issued number of ``series``, ``None`` before the first."""
        numbers = [d.number for d in self._documents if parse_number(d.number)[0] == series]
        return numbers[-1] if numbers else None

    def credited(self, number: str) -> Decimal:
        """The summed (negative) totals of the credit notes that refer to ``number``."""
        return sum((d.total for d in self._documents if d.references == number), Decimal("0.00"))

    def issue(self, document) -> None:
        if document.number in self._numbers:
            raise InvoicingError("E402", f"{document.number} was already issued")
        self._documents.append(document)
        self._numbers.add(document.number)

    def get(self, number: str):
        for document in self._documents:
            if document.number == number:
                return document
        raise InvoicingError("E403", f"no document {number!r}")

    def documents(self) -> list:
        return list(self._documents)
