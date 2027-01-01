"""Errors of shelf."""


class ShelfError(Exception):
    """Base error of shelf."""


class UnknownBook(ShelfError, KeyError):
    """No book with that ISBN is in the catalogue."""


class UnknownMember(ShelfError, KeyError):
    """No member with that id is registered."""


class NoCopiesLeft(ShelfError):
    """Every copy of the book is on loan."""


class DuplicateBook(ShelfError, ValueError):
    """A book with that ISBN is already in the catalogue."""
