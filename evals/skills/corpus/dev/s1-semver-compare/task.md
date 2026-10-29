`semkit.compare.cmp_versions` only understands `MAJOR.MINOR.PATCH`. Replace
it with a new function `compare(a: str, b: str) -> int` in
`semkit/compare.py` that implements SemVer 2.0.0 precedence, and switch
`semkit/sort.py` to `compare`.

`compare` returns -1, 0 or 1. A version is `MAJOR.MINOR.PATCH` (non-negative
integers without leading zeros), optionally followed by `-` and a pre-release
of dot-separated identifiers (`[0-9A-Za-z-]+`, numeric ones without leading
zeros), optionally followed by `+` and build metadata, which is ignored for
precedence. A version with a pre-release is lower than the same version
without one; pre-release identifiers compare left to right, numeric ones
numerically and lower than alphanumeric ones, which compare in ASCII order,
and a shorter list of identifiers is lower when all the shared ones are equal
(`1.0.0-alpha < 1.0.0-alpha.1 < 1.0.0-alpha.beta < 1.0.0-beta < 1.0.0-beta.2
< 1.0.0-beta.11 < 1.0.0-rc.1 < 1.0.0`). Anything else raises a `ValueError`.
Commit your change when it works.
