"""Immutable vectors."""

from __future__ import annotations

import math
from typing import Iterable, Iterator

from linal._tol import close, is_zero
from linal.errors import ShapeError


class Vector:
    """A fixed-length tuple of floats with the usual arithmetic."""

    __slots__ = ("_v",)

    def __init__(self, values: Iterable[float]):
        self._v = tuple(float(x) for x in values)

    @classmethod
    def zeros(cls, n: int) -> "Vector":
        return cls(0 for _ in range(n))

    def __len__(self) -> int:
        return len(self._v)

    def __iter__(self) -> Iterator[float]:
        return iter(self._v)

    def __getitem__(self, i: int) -> float:
        return self._v[i]

    def __repr__(self) -> str:
        return f"Vector({list(self._v)!r})"

    def __eq__(self, other: object) -> bool:
        return isinstance(other, Vector) and self._v == other._v

    def __hash__(self) -> int:
        return hash(self._v)

    def _check(self, other: "Vector") -> None:
        if len(self) != len(other):
            raise ShapeError(f"vector lengths differ: {len(self)} vs {len(other)}")

    def __add__(self, other: "Vector") -> "Vector":
        if not isinstance(other, Vector):
            return NotImplemented
        self._check(other)
        return Vector(a + b for a, b in zip(self, other))

    def __sub__(self, other: "Vector") -> "Vector":
        if not isinstance(other, Vector):
            return NotImplemented
        self._check(other)
        return Vector(a - b for a, b in zip(self, other))

    def __mul__(self, k: float) -> "Vector":
        if not isinstance(k, (int, float)):
            return NotImplemented
        return Vector(k * a for a in self)

    __rmul__ = __mul__

    def __neg__(self) -> "Vector":
        return Vector(-a for a in self)

    def dot(self, other: "Vector") -> float:
        self._check(other)
        return math.fsum(a * b for a, b in zip(self, other))

    def norm(self) -> float:
        return math.sqrt(self.dot(self))

    def normalized(self) -> "Vector":
        n = self.norm()
        if is_zero(n):
            raise ZeroDivisionError("cannot normalise a zero vector")
        return self * (1 / n)

    def isclose(self, other: "Vector") -> bool:
        """Same length and every component close (project tolerance)."""
        return len(self) == len(other) and all(close(a, b) for a, b in zip(self, other))
