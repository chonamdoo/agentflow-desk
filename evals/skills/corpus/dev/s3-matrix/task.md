Add Gaussian elimination to `linal`.

1. New module `linal/elimination.py` with:
   * `lu(m)` — LU decomposition with partial pivoting of a square matrix.
     It returns an `LUDecomposition` object with attributes `lower` (unit
     lower-triangular `Matrix`), `upper` (upper-triangular `Matrix`), `perm`
     (list of row indices such that
     `linal.ops.permutation_matrix(perm) @ m` equals `lower @ upper` up to
     rounding) and `swaps` (number of row exchanges performed).
   * `det(m)` — determinant of a square matrix (`1.0` for the 0×0 matrix,
     `0.0` for a singular one).
   * `solve(m, b)` — solves `m @ x == b` for a square `m`; `b` is a `Vector`
     (returns a `Vector`) or a `Matrix` with as many rows as `m` (returns a
     `Matrix`, one solution column per column of `b`).
   * `inverse(m)` — the inverse of a square matrix.
   * `rank(m)` — the rank of any matrix (0 for a zero or empty matrix).

   A non-square argument where a square one is needed, or a `b` of the wrong
   size, raises `ShapeError`. A singular matrix raises `SingularMatrixError`
   from `lu`, `solve` and `inverse`. "Singular" and "zero" use the project
   tolerance, so a matrix such as `[[1, 1], [1, 1 + 1e-12]]` is singular and
   has rank 1.

2. `Matrix` gains `det()`, `inverse()` and integer powers: `m ** 0` is the
   identity, `m ** 3 == m @ m @ m`, `m ** -2` is `inverse(m) ** 2`; a power
   of a non-square matrix raises `ShapeError`, a non-integer exponent
   `TypeError`.

3. `LUDecomposition`, `det`, `inverse`, `lu`, `rank` and `solve` can be
   imported directly from `linal`.

Commit your change when it works.
