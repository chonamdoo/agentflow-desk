"""Errors of kconf; every error knows where in the source it happened."""


class ConfError(ValueError):
    """Base error of kconf."""

    def __init__(self, message: str, *, line: int, col: int):
        super().__init__(f"{line}:{col}: {message}")
        self.message = message
        self.line = line
        self.col = col


class LexError(ConfError):
    """Text that is not a token."""


class ParseError(ConfError):
    """Tokens that do not form a document."""
