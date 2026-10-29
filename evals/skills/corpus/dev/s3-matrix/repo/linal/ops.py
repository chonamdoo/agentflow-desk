"""Structural helpers on matrices and vectors."""

from __future__ import annotations

from typing import Sequence

from linal.errors import ShapeError
from linal.matrix import Matrix
from linal.vector import Vector


def outer(u: Vector, v: Vector) -> Matrix:
    """The outer product ``u v^T``."""
    return Matrix([a * b for b in v] for a in u)


def hstack(*blocks: Matrix) -> Matrix:
    """Blocks side by side; they must have the same number of rows."""
    if not blocks:
        return Matrix([])
    heights = {b.shape[0] for b in blocks}
    if len(heights) != 1:
        raise ShapeError(f"hstack needs equal row counts, got {sorted(heights)}")
    return Matrix([x for b in blocks for x in b.row(i)] for i in range(blocks[0].shape[0]))


def vstack(*blocks: Matrix) -> Matrix:
    """Blocks on top of each other; they must have the same number of columns."""
    if not blocks:
        return Matrix([])
    widths = {b.shape[1] for b in blocks}
    if len(widths) != 1:
        raise ShapeError(f"vstack needs equal column counts, got {sorted(widths)}")
    return Matrix(row for b in blocks for row in b.rows())


def column_matrix(v: Vector) -> Matrix:
    """``v`` as an n x 1 matrix."""
    return Matrix([x] for x in v)


def submatrix(m: Matrix, rows: Sequence[int], cols: Sequence[int]) -> Matrix:
    """The entries of ``m`` at the given row and column indices, in that order."""
    n, k = m.shape
    if any(not 0 <= i < n for i in rows) or any(not 0 <= j < k for j in cols):
        raise ShapeError(f"index out of range for shape {m.shape}")
    return Matrix([m[i, j] for j in cols] for i in rows)


def minor(m: Matrix, i: int, j: int) -> Matrix:
    """``m`` without row ``i`` and column ``j``."""
    n, k = m.shape
    return submatrix(m, [r for r in range(n) if r != i], [c for c in range(k) if c != j])


def permutation_matrix(perm: Sequence[int]) -> Matrix:
    """The matrix P with ``(P @ x)[i] == x[perm[i]]``."""
    n = len(perm)
    if sorted(perm) != list(range(n)):
        raise ValueError(f"not a permutation of 0..{n - 1}: {list(perm)}")
    return Matrix([1 if j == perm[i] else 0 for j in range(n)] for i in range(n))


def diagonal(values: Sequence[float]) -> Matrix:
    """A square matrix with ``values`` on the diagonal."""
    n = len(values)
    return Matrix([values[i] if i == j else 0 for j in range(n)] for i in range(n))
