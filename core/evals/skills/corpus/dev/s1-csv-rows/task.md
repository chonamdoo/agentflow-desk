Add a new module `rowcheck/validate.py` with `validate_file(path) -> int`.

`path` (a `str` or `pathlib.Path`) names a UTF-8 CSV file whose header row
contains at least the columns `id`, `email` and `age` (in any order; extra
columns are ignored). A header missing one of them raises a `ValueError`.

Each data row is checked, columns in the order `id`, `email`, `age`:

- `id`: a positive integer (digits only) not used by an earlier row;
- `email`: exactly one `@` with at least one character on each side;
- `age`: an integer from 0 to 150 (digits only).

For every row that fails, write one line `row <n>: <column>` to standard
output, where `<n>` is the 1-based data row number (the header is not
counted) and `<column>` is the first failing column. After all rows, write
`<k> bad rows` (also when `k` is 0). Return `k`. Commit your change when it
works.
