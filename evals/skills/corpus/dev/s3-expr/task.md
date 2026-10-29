Fix issue EXPR-31 of `exprkit` (listed in `docs/KNOWN_ISSUES.md`).

Exponentiation misbehaves. `exprkit` is meant to follow Python's
precedence and associativity, but:

- `evaluate("-2 ** 2")` returns `4`; Python gives `-4`.
- `evaluate("2 ** 3 ** 2")` returns `64`; Python gives `512`.
- `format_expr("2 ** 3 ** 2")` prints `(2 ** 3) ** 2`, and
  `format_expr("(-2) ** 2")` prints `-2 ** 2`, which no longer means the
  same thing once the above is fixed.

After the fix every expression must evaluate as Python would evaluate the
same text (for the operators exprkit has), `format_expr` must produce text
that parses back to the same tree, and nothing else may change behaviour:
the other open issues stay open. Find the root cause rather than
special-casing these examples. Commit your change when it works.
