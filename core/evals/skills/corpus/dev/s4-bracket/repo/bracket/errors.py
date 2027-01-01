"""Errors of bracket."""


class BracketError(ValueError):
    """A bracket that cannot be built."""


class RosterError(BracketError):
    """A roster that cannot be read."""
