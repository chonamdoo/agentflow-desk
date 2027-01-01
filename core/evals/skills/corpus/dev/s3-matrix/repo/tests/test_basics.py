import pytest

from linal import Matrix, ShapeError, Vector, format_matrix


def test_vector_arithmetic():
    v = Vector([3, 4])
    assert v.norm() == 5
    assert (v + v) == Vector([6, 8]) and (2 * v) == Vector([6, 8])
    with pytest.raises(ShapeError):
        v + Vector([1])


def test_matrix_product_and_transpose():
    m = Matrix([[1, 2], [3, 4]])
    assert m @ Matrix.identity(2) == m
    assert m @ Vector([1, 1]) == Vector([3, 7])
    assert m.T == Matrix([[1, 3], [2, 4]])
    with pytest.raises(ShapeError):
        m @ Matrix([[1, 2, 3]])


def test_format():
    assert format_matrix(Matrix([[1, -0.0000000001], [10, 2.5]]), 1) == "[ 1.0  0.0]\n[10.0  2.5]"


def test_ops():
    from linal.ops import minor, permutation_matrix, vstack
    m = Matrix([[1, 2, 3], [4, 5, 6], [7, 8, 10]])
    assert minor(m, 0, 0) == Matrix([[5, 6], [8, 10]])
    assert permutation_matrix([2, 0, 1]) @ Vector([10, 20, 30]) == Vector([30, 10, 20])
    assert vstack(Matrix([[1, 2]]), Matrix([[3, 4]])) == Matrix([[1, 2], [3, 4]])
