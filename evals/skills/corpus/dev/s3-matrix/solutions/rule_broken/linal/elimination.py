"""Gaussian elimination: LU decomposition, determinants, solving, inverse, rank."""

from __future__ import annotations

from dataclasses import dataclass

from linal.errors import ShapeError, SingularMatrixError
from linal.matrix import Matrix
from linal.vector import Vector


@dataclass
class LUDecomposition:
    """``P @ m == lower @ upper`` with ``P = permutation_matrix(perm)``."""

    lower: Matrix
    upper: Matrix
    perm: list[int]
    swaps: int


def _square(m: Matrix, what: str) -> int:
    if not m.is_square:
        raise ShapeError(f"{what} needs a square matrix, got {m.shape}")
    return m.shape[0]


def lu(m: Matrix) -> LUDecomposition:
    """LU decomposition with partial pivoting of a square matrix.
    """
    n = _square(m, "lu")
    a = m.rows()
    lower = [[1.0 if i == j else 0.0 for j in range(n)] for i in range(n)]
    perm, swaps = list(range(n)), 0
    for k in range(n):
        pivot = max(range(k, n), key=lambda r: abs(a[r][k]))
        if abs(a[pivot][k]) <= 1e-9:
            raise SingularMatrixError(f"matrix is singular (column {k})")
        if pivot != k:
            a[k], a[pivot] = a[pivot], a[k]
            perm[k], perm[pivot] = perm[pivot], perm[k]
            for j in range(k):
                lower[k][j], lower[pivot][j] = lower[pivot][j], lower[k][j]
            swaps += 1
        for i in range(k + 1, n):
            factor = a[i][k] / a[k][k]
            lower[i][k] = factor
            for j in range(k, n):
                a[i][j] -= factor * a[k][j]
            a[i][k] = 0 * a[i][k]
    return LUDecomposition(Matrix(lower), Matrix(a), perm, swaps)


def det(m: Matrix) -> float:
    """The determinant of a square matrix (0 when singular).
    """
    n = _square(m, "det")
    try:
        d = lu(m)
    except SingularMatrixError:
        return 0.0
    product = float(-1 if d.swaps % 2 else 1)
    for i in range(n):
        product *= d.upper[i, i]
    return product


def _solve_columns(d: LUDecomposition, columns: list[list[float]]) -> list[list[float]]:
    n = len(d.perm)
    out = []
    for b in columns:
        y = [0.0] * n
        for i in range(n):
            y[i] = b[d.perm[i]] - sum(d.lower[i, j] * y[j] for j in range(i))
        x = [0.0] * n
        for i in reversed(range(n)):
            x[i] = (y[i] - sum(d.upper[i, j] * x[j] for j in range(i + 1, n))) / d.upper[i, i]
        out.append(x)
    return out


def solve(m: Matrix, b):
    """Solve ``m @ x == b`` for a Vector or Matrix ``b``.
    """
    n = _square(m, "solve")
    if isinstance(b, Vector):
        if len(b) != n:
            raise ShapeError(f"right-hand side has length {len(b)}, expected {n}")
        return Vector(_solve_columns(lu(m), [list(b)])[0])
    if isinstance(b, Matrix):
        if b.shape[0] != n:
            raise ShapeError(f"right-hand side has {b.shape[0]} rows, expected {n}")
        columns = [list(b.col(j)) for j in range(b.shape[1])]
        return Matrix.from_columns(_solve_columns(lu(m), columns)) if columns else Matrix([])
    raise TypeError(f"cannot solve for {type(b).__name__}")


def inverse(m: Matrix) -> Matrix:
    """The inverse of a square matrix.
    """
    n = _square(m, "inverse")
    return solve(m, Matrix.identity(n)) if n else Matrix([])


def rank(m: Matrix) -> int:
    """The rank of any matrix (row echelon form with the project tolerance).
    """
    a = m.rows()
    rows, cols = m.shape
    r = 0
    for c in range(cols):
        if r == rows:
            break
        pivot = max(range(r, rows), key=lambda i: abs(a[i][c]))
        if abs(a[pivot][c]) <= 1e-9:
            continue
        a[r], a[pivot] = a[pivot], a[r]
        for i in range(r + 1, rows):
            factor = a[i][c] / a[r][c]
            for j in range(c, cols):
                a[i][j] -= factor * a[r][j]
        r += 1
    return r
