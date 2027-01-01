"""Issued documents, in issue order."""

from __future__ import annotations

from invoicing.errors import InvoicingError


class InvoiceStore:
    def __init__(self) -> None:
        self._documents: list = []
        self._numbers: set[str] = set()

    def last_number(self) -> str | None:
        """The most recently issued invoice number, ``None`` before the first."""
        return self._documents[-1].number if self._documents else None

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
