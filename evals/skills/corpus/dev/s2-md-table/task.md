Add `format_table(header, rows, align=None)` to `mdtools/table.py` and make
it importable as `from mdtools import format_table`.

`header` is a list of column titles and `rows` is a list of rows (each a list
of strings). It returns a GitHub-flavoured Markdown table as a string: a
header line, a separator line, then one line per row, each line ending with a
newline. Every line looks like `| a   | bbb |`: cells are padded with spaces
on the right to the column width. A column is as wide as its widest cell, and
never narrower than 3. East Asian wide characters count as two columns, so
`"日本"` is 4 wide. Rows shorter than the header are filled with empty cells.

`align` is an optional list with one of `"left"`, `"right"` or `"center"` per
column (default: all left). It changes only the separator cell: `---` for
left (no colon), `---:` for right and `:---:` for center, the dashes filling
the column width (e.g. width 5 right → `----:`). Commit your change when it
works.
