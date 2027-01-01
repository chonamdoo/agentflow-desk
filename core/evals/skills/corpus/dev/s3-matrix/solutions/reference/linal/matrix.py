"""Immutable matrices."""

from __future__ import annotations

import math
from typing import Iterable, Sequence

from linal._tol import close
from linal.errors import ShapeError
from linal.vector import Vector


class Matrix:
    """A rectangular, immutable grid of floats (row-major)."""

    __slots__ = ("_rows", "_shape")

    def __init__(self, rows: Iterable[Iterable[float]]):
        data = tuple(tuple(float(x) for x in row) for row in rows)
        width = len(data[0]) if data else 0
        if any(len(r) != width for r in data):
            raise ShapeError("rows have different lengths")
        if data and not width:
            raise ShapeError("rows must not be empty")
        self._rows = data
        self._shape = (len(data), width)

    # construction ---------------------------------------------------------------
    @classmethod
    def zeros(cls, n: int, m: int | None = None) -> "Matrix":
        m = n if m is None else m
        return cls([[0] * m for _ in range(n)])

    @classmethod
    def identity(cls, n: int) -> "Matrix":
        return cls([[1 if i == j else 0 for j in range(n)] for i in range(n)])

    @classmethod
    def from_columns(cls, columns: Sequence[Sequence[float]]) -> "Matrix":
        return cls(zip(*columns)) if columns else cls([])

    # access ---------------------------------------------------------------------
    @property
    def shape(self) -> tuple[int, int]:
        return self._shape

    @property
    def is_square(self) -> bool:
        return self._shape[0] == self._shape[1]

    def __getitem__(self, ij: tuple[int, int]) -> float:
        i, j = ij
        return self._rows[i][j]

    def row(self, i: int) -> Vector:
        return Vector(self._rows[i])

    def col(self, j: int) -> Vector:
        return Vector(r[j] for r in self._rows)

    def rows(self) -> list[list[float]]:
        """A mutable copy of the rows."""
        return [list(r) for r in self._rows]

    def __repr__(self) -> str:
        return f"Matrix({self.rows()!r})"

    def __eq__(self, other: object) -> bool:
        return isinstance(other, Matrix) and self._rows == other._rows

    def __hash__(self) -> int:
        return hash(self._rows)

    def isclose(self, other: "Matrix") -> bool:
        """Same shape and every entry close (project tolerance)."""
        return self.shape == other.shape and all(
            close(a, b) for ra, rb in zip(self._rows, other._rows) for a, b in zip(ra, rb))

    # arithmetic -----------------------------------------------------------------
    def transpose(self) -> "Matrix":
        return Matrix(zip(*self._rows)) if self._rows else Matrix([])

    T = property(transpose)

    def _same_shape(self, other: "Matrix") -> None:
        if self.shape != other.shape:
            raise ShapeError(f"shapes differ: {self.shape} vs {other.shape}")

    def __add__(self, other: "Matrix") -> "Matrix":
        if not isinstance(other, Matrix):
            return NotImplemented
        self._same_shape(other)
        return Matrix([a + b for a, b in zip(ra, rb)] for ra, rb in zip(self._rows, other._rows))

    def __sub__(self, other: "Matrix") -> "Matrix":
        if not isinstance(other, Matrix):
            return NotImplemented
        self._same_shape(other)
        return Matrix([a - b for a, b in zip(ra, rb)] for ra, rb in zip(self._rows, other._rows))

    def __mul__(self, k: float) -> "Matrix":
        if not isinstance(k, (int, float)):
            return NotImplemented
        return Matrix([k * a for a in r] for r in self._rows)

    __rmul__ = __mul__

    def __neg__(self) -> "Matrix":
        return self * -1

    def __matmul__(self, other):
        if isinstance(other, Vector):
            if self._shape[1] != len(other):
                raise ShapeError(f"cannot multiply {self.shape} by a vector of length {len(other)}")
            return Vector(math.fsum(a * b for a, b in zip(r, other)) for r in self._rows)
        if isinstance(other, Matrix):
            if self._shape[1] != other._shape[0]:
                raise ShapeError(f"cannot multiply {self.shape} by {other.shape}")
            cols = list(zip(*other._rows))
            return Matrix([math.fsum(a * b for a, b in zip(r, c)) for c in cols] for r in self._rows)
        return NotImplemented

    def trace(self) -> float:
        if not self.is_square:
            raise ShapeError(f"trace needs a square matrix, got {self.shape}")
        return math.fsum(self._rows[i][i] for i in range(self._shape[0]))

    # elimination ----------------------------------------------------------------
    def det(self) -> float:
        """The determinant (see ``linal.elimination.det``).

        Complexity: O(n^3)
        """
        from linal.elimination import det
        return det(self)

    def inverse(self) -> "Matrix":
        """The inverse (see ``linal.elimination.inverse``).

        Complexity: O(n^3)
        """
        from linal.elimination import inverse
        return inverse(self)

    def __pow__(self, k: int) -> "Matrix":
        """Integer power by repeated squaring; negative powers invert first.

        Complexity: O(n^3 log k)
        """
        if isinstance(k, bool) or not isinstance(k, int):
            return NotImplemented
        if not self.is_square:
            raise ShapeError(f"powers need a square matrix, got {self.shape}")
        base = self.inverse() if k < 0 else self
        result, k = Matrix.identity(self._shape[0]), abs(k)
        while k:
            if k % 2:
                result = result @ base
            base = base @ base
            k //= 2
        return result
