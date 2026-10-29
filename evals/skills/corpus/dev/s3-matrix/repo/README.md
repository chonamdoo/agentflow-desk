# linal

A tiny pure-Python linear-algebra library: immutable vectors and matrices
of floats. Run the tests with `python -m pytest`.

    from linal import Matrix, Vector
    m = Matrix([[1, 2], [3, 4]])
    m @ Vector([1, 1])        # Vector([3.0, 7.0])
