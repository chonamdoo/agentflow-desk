# exprkit

A small, safe arithmetic/boolean expression language.

```
python -m exprkit "max(2, x) ** 2 - 1" x=3      # -> 8
python -m exprkit --format "(1+2)*3"             # -> (1 + 2) * 3
```

Operators follow Python's precedence and associativity: `or`, `and`,
`not`, comparisons, `+ -`, `* / %`, unary `- +`, `**` (right-associative,
binding tighter than a unary minus on its left: `-2 ** 2 == -4`).

Precedence lives in `grammar/precedence.txt`; `exprkit/tables.py` is
generated from it by `python tools/gen_tables.py`.

Known issues are tracked in `docs/KNOWN_ISSUES.md`. Run the tests with
`python -m pytest`.
