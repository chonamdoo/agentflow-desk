"""Hidden behavioural tests of s3-matrix."""

import pytest

import linal
from linal import Matrix, ShapeError, SingularMatrixError, Vector
from linal.elimination import det, inverse, lu, rank, solve
from linal.ops import permutation_matrix

A = Matrix([[2, 1, 1], [4, -6, 0], [-2, 7, 2]])
NEEDS_PIVOT = Matrix([[0, 2, 1], [1, 1, 1], [2, 1, 0]])
SINGULAR = Matrix([[1, 2, 3], [2, 4, 6], [1, 0, 1]])
NEAR = Matrix([[1, 1], [1, 1 + 1e-12]])


def approx_matrix(m, rows):
    assert m.isclose(Matrix(rows)), m


@pytest.mark.parametrize("m", [A, NEEDS_PIVOT, Matrix([[5]]), Matrix([[1, 2], [3, 4]])])
def test_lu_reconstructs(m):
    d = lu(m)
    n = m.shape[0]
    assert (permutation_matrix(d.perm) @ m).isclose(d.lower @ d.upper)
    for i in range(n):
        assert d.lower[i, i] == 1
        for j in range(i + 1, n):
            assert d.lower[i, j] == 0
        for j in range(i):
            assert abs(d.upper[i, j]) < 1e-12
    assert sorted(d.perm) == list(range(n))
    assert isinstance(d.swaps, int)


def test_lu_counts_swaps():
    assert lu(Matrix([[0, 1], [1, 0]])).swaps == 1
    assert lu(Matrix([[3, 0], [0, 1]])).swaps == 0


def test_lu_errors():
    with pytest.raises(ShapeError):
        lu(Matrix([[1, 2, 3]]))
    with pytest.raises(SingularMatrixError):
        lu(SINGULAR)


@pytest.mark.parametrize(("m", "value"), [
    (A, -16), (NEEDS_PIVOT, 3), (Matrix([[0, 1], [1, 0]]), -1),
    (Matrix([[7]]), 7), (SINGULAR, 0), (NEAR, 0), (Matrix([]), 1),
])
def test_det(m, value):
    assert det(m) == pytest.approx(value, abs=1e-9)
    assert m.det() == pytest.approx(value, abs=1e-9)
    assert isinstance(det(m), float)


def test_det_needs_square():
    with pytest.raises(ShapeError):
        det(Matrix([[1, 2]]))


def test_solve_vector_and_matrix():
    x = solve(A, Vector([5, -2, 9]))
    assert isinstance(x, Vector) and x.isclose(Vector([1, 1, 2]))
    b = Matrix([[5, 4], [-2, -2], [9, 5]])
    X = solve(A, b)
    assert isinstance(X, Matrix) and X.shape == (3, 2)
    assert (A @ X).isclose(b)
    with pytest.raises(ShapeError):
        solve(A, Vector([1, 2]))
    with pytest.raises(ShapeError):
        solve(A, Matrix([[1], [2]]))
    with pytest.raises(ShapeError):
        solve(Matrix([[1, 2]]), Vector([1]))
    with pytest.raises(SingularMatrixError):
        solve(SINGULAR, Vector([1, 2, 3]))
    with pytest.raises(SingularMatrixError):
        solve(NEAR, Vector([1, 2]))


def test_inverse():
    inv = inverse(A)
    assert (A @ inv).isclose(Matrix.identity(3)) and (inv @ A).isclose(Matrix.identity(3))
    assert A.inverse().isclose(inv)
    approx_matrix(inverse(Matrix([[4, 7], [2, 6]])), [[0.6, -0.7], [-0.2, 0.4]])
    with pytest.raises(SingularMatrixError):
        inverse(SINGULAR)
    with pytest.raises(ShapeError):
        inverse(Matrix([[1, 2]]))


@pytest.mark.parametrize(("m", "r"), [
    (A, 3), (SINGULAR, 2), (NEAR, 1), (Matrix.zeros(2, 3), 0), (Matrix([]), 0),
    (Matrix([[1, 2, 3], [2, 4, 6]]), 1), (Matrix([[1, 0], [0, 1], [1, 1]]), 2), (Matrix([[0, 0, 1]]), 1),
])
def test_rank(m, r):
    assert rank(m) == r


def test_powers():
    m = Matrix([[1, 1], [0, 1]])
    assert m ** 0 == Matrix.identity(2)
    assert m ** 1 == m
    assert (m ** 3).isclose(m @ m @ m)
    approx_matrix(m ** 5, [[1, 5], [0, 1]])
    approx_matrix(m ** -2, [[1, -2], [0, 1]])
    with pytest.raises(ShapeError):
        Matrix([[1, 2]]) ** 2
    with pytest.raises(TypeError):
        m ** 0.5
    with pytest.raises(SingularMatrixError):
        SINGULAR ** -1


def test_package_exports():
    for name in ("LUDecomposition", "det", "inverse", "lu", "rank", "solve"):
        assert hasattr(linal, name)
    assert isinstance(linal.lu(A), linal.LUDecomposition)


def test_existing_api_still_works():
    m = Matrix([[1, 2], [3, 4]])
    assert m @ Vector([1, 1]) == Vector([3, 7])
    assert m.trace() == 5
