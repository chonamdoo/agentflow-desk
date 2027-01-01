"""Errors of linal."""


class LinalError(Exception):
    """Base error of linal."""


class ShapeError(LinalError, ValueError):
    """Operands whose shapes do not fit the operation."""


class SingularMatrixError(LinalError, ArithmeticError):
    """A matrix that has no inverse (within the project tolerance)."""
