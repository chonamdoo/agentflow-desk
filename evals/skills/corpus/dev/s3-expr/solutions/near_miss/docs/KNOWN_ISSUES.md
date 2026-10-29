# Known issues

## Open

- EXPR-31: exponent results are wrong — `-2 ** 2` gives 4 and `2 ** 3 ** 2` gives 64. (fixed, see below)
- EXPR-29: `round()` rounds half to even (Python semantics); some users expect half up.
- EXPR-33: comparisons do not chain (`1 < 2 < 3` compares `True < 3`).

## Fixed

- EXPR-12: `%` by zero raised a bare ZeroDivisionError instead of EvalError.
- EXPR-20: `max()` with no arguments crashed instead of raising an arity error.
- EXPR-31: exponent results are wrong — `-2 ** 2` gives 4 and `2 ** 3 ** 2` gives 64.
