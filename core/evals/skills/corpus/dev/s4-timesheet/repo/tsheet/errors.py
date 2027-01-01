"""Errors of tsheet."""


class TsheetError(ValueError):
    """Base error of tsheet."""


class ParseError(TsheetError):
    """A line of input that is not a valid entry."""

    def __init__(self, lineno: int, message: str) -> None:
        super().__init__(f"line {lineno}: {message}")
        self.lineno = lineno
