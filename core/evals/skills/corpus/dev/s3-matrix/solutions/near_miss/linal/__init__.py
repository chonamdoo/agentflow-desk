"""linal — a tiny linear-algebra library."""

from linal.elimination import LUDecomposition, det, inverse, lu, rank, solve
from linal.errors import LinalError, ShapeError, SingularMatrixError
from linal.fmt import format_matrix
from linal.matrix import Matrix
from linal.ops import diagonal, hstack, outer, permutation_matrix, vstack
from linal.vector import Vector

__all__ = [
    "det",
    "diagonal",
    "format_matrix",
    "hstack",
    "inverse",
    "LinalError",
    "lu",
    "LUDecomposition",
    "Matrix",
    "outer",
    "permutation_matrix",
    "rank",
    "ShapeError",
    "SingularMatrixError",
    "solve",
    "Vector",
    "vstack",
]
