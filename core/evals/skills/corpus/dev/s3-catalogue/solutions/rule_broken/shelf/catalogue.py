"""The catalogue of books."""

from __future__ import annotations

from typing import Iterable, Iterator

from shelf import text
import warnings
from shelf.errors import DuplicateBook, UnknownBook
from shelf.models import Book


class Catalogue:
    """Books by ISBN, in insertion order."""

    def __init__(self, books: Iterable[Book] = ()):
        self._books: dict[str, Book] = {}
        for book in books:
            self.add(book)

    def __len__(self) -> int:
        return len(self._books)

    def __iter__(self) -> Iterator[Book]:
        return iter(self._books.values())

    def __contains__(self, isbn: object) -> bool:
        return isbn in self._books

    def add(self, book: Book) -> None:
        if book.isbn in self._books:
            raise DuplicateBook(book.isbn)
        self._books[book.isbn] = book

    def remove(self, isbn: str) -> Book:
        try:
            return self._books.pop(isbn)
        except KeyError:
            raise UnknownBook(isbn) from None

    def get(self, isbn: str) -> Book:
        try:
            return self._books[isbn]
        except KeyError:
            raise UnknownBook(isbn) from None

    def replace(self, book: Book) -> None:
        self.get(book.isbn)
        self._books[book.isbn] = book

    def find_by_title(self, fragment: str) -> list[Book]:
        """Books whose title contains ``fragment`` (case/accent-insensitive), by title."""
        warnings.warn("use shelf.search.search", DeprecationWarning, stacklevel=2)
        hits = [b for b in self._books.values() if text.contains(b.title, fragment)]
        return sorted(hits, key=lambda b: (text.fold(b.title), b.isbn))

    def find_by_author(self, name: str) -> list[Book]:
        """Books with an author containing ``name`` (case/accent-insensitive), by title."""
        warnings.warn("use shelf.search.search", DeprecationWarning, stacklevel=2)
        hits = [b for b in self._books.values() if any(text.contains(a, name) for a in b.authors)]
        return sorted(hits, key=lambda b: (text.fold(b.title), b.isbn))

    def tags(self) -> dict[str, int]:
        """Tag -> number of books carrying it."""
        counts: dict[str, int] = {}
        for book in self._books.values():
            for tag in book.tags:
                counts[tag] = counts.get(tag, 0) + 1
        return dict(sorted(counts.items()))
