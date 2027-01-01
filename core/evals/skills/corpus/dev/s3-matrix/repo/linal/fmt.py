"""Text rendering of matrices."""

from __future__ import annotations

from linal._tol import clean
from linal.matrix import Matrix


def format_matrix(m: Matrix, digits: int = 3) -> str:
    """Right-aligned columns, ``digits`` decimals, near-zero shown as 0."""
    cells = [[f"{clean(x):.{digits}f}" for x in row] for row in m.rows()]
    if not cells:
        return "[]"
    width = max(len(c) for row in cells for c in row)
    return "\n".join("[" + " ".join(c.rjust(width) for c in row) + "]" for row in cells)
