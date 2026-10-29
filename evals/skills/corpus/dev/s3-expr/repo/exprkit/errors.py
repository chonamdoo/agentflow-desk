"""Errors of exprkit."""


class ExprError(ValueError):
    """Base error of exprkit."""


class LexError(ExprError):
    """The text contains a character that starts no token."""

    def __init__(self, pos: int, message: str):
        super().__init__(f"at {pos}: {message}")
        self.pos = pos


class ParseError(ExprError):
    """The tokens do not form an expression."""

    def __init__(self, pos: int, message: str):
        super().__init__(f"at {pos}: {message}")
        self.pos = pos


class EvalError(ExprError):
    """Evaluation failed (division by zero, bad operand types, ...)."""


class NameLookupError(EvalError):
    """A variable or function name is not defined."""


class ArityError(EvalError):
    """A function was called with the wrong number of arguments."""
