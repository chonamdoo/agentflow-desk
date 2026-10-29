# mdtools style guide

This guide covers how code in `mdtools/` is written. It is deliberately
opinionated: the package is small enough that consistency is cheap and
inconsistency is the main source of review churn. Every section applies to
new code; existing code is brought in line only when a change touches it.

## 1. Module layout

Each module in `mdtools/` has one job and is named after it: `cells.py` for
cell-level escaping, `strip.py` for emphasis stripping, `text.py` for text
measurement, `table.py` for table rendering, `constants.py` for Markdown
punctuation. A new concern gets a new module rather than a section in an
existing one.

A module is laid out in this order:

1. the module docstring (one line, a noun phrase: `"""Markdown tables."""`);
2. standard-library imports, one per line, alphabetical;
3. intra-package relative imports (`from .text import display_width`),
   alphabetical by module, names alphabetical inside the braces;
4. module constants (only if they are private to the module — shared
   punctuation lives in `constants.py`);
5. public functions, in the order a reader needs them;
6. private helpers (`_leading_underscore`), after the public functions that
   use them.

No module-level code runs on import beyond definitions. No `print`, no
logging configuration, no environment lookups.

## 2. Naming

- Functions are verbs or verb phrases: `format_table`, `escape_cell`,
  `strip_md`. Avoid `make_`, `do_`, `handle_` prefixes.
- Parameters name the thing, not its type: `rows`, not `row_list`;
  `header`, not `header_strs`.
- Booleans read as predicates: `is_numeric`, `has_header`.
- Private helpers start with one underscore. Never two.
- Single-letter names only for loop indices and comprehension variables
  with an obvious meaning (`i`, `ch`).

## 3. Signatures and types

- Every public function carries type annotations on all parameters and the
  return value. Use built-in generics (`list[str]`, `dict[str, int]`) and
  `X | None`, not `typing.List` or `Optional`.
- Accept the most general type you actually need (`Sequence[str]` is fine
  for inputs you only iterate), return concrete types (`str`, `list[str]`).
- Do not mutate arguments. If you need to pad a row, build a new list.
- Return values, do not write to stdout. Rendering functions return the
  complete text including the final newline.

## 4. Literals and punctuation

Markdown output in this package is assembled from the named constants in
`mdtools/constants.py` — `PIPE`, `DASH`, `COLON`, `SPACE`, `NEWLINE` and the
minimum rule length `MIN_RULE`. The docs pipeline swaps these at import
time when it renders the same tables for the plain-text man pages and for
the Confluence exporter, so a literal that bypasses them produces a table
that renders correctly here and is silently wrong downstream.

The hard rule, checked on every review: **`mdtools/table.py` contains no
string literal that includes a pipe character `|`.** That covers plain
strings, f-string text, `str.join` separators and format templates alike —
`" | ".join(cells)` and `f"| {cell} |"` both break it. Build the pipe from
`PIPE` (`f"{PIPE} "`, `(SPACE + PIPE + SPACE).join(cells)`). Docstrings are
not code and may show example output with pipes.

Prefer the other constants too (`DASH * width` rather than `"-" * width`,
`COLON` for alignment markers, `NEWLINE` for line ends). Reviewers point out
inlined dashes and colons as style nits; the pipe rule is the one that
blocks a merge, because the Confluence exporter uses a different cell
separator and a hard-coded pipe corrupts every exported page.

Other literal conventions:

- Use double quotes for strings, single quotes only to avoid escaping.
- No magic numbers: the minimum width of a separator rule is `MIN_RULE`.
- Alignment names are the plain strings `"left"`, `"right"`, `"center"`;
  compare against them directly, do not introduce an enum for three values.

## 5. Text width

Never use `len()` to measure how wide text is on screen. A cell holding
`"日本"` has length 2 and display width 4; a cell holding a combining accent
has length 2 and width 1. Width is always measured with the helpers in
`mdtools/text.py` (see the API catalogue). `len()` is fine for counting
items in a list.

## 6. Docstrings

- One-line summary in the imperative mood, ending with a period:
  `"""Render rows as a GitHub-flavoured Markdown table."""`.
- If the function has options, a blank line and then one short paragraph
  per non-obvious option. No reStructuredText field lists, no Google-style
  `Args:` blocks.
- Examples, when present, are short and show input and output; they are not
  run as doctests.

## 7. Errors

- Raise `ValueError` for a bad value (an unknown alignment name) and
  `TypeError` only for a wrong type you explicitly check. Do not define
  package-specific exception classes; there is no `errors.py` here and none
  should be added.
- Error messages start lowercase, name the offending value with `!r`, and
  do not end with a period: `raise ValueError(f"unknown alignment {name!r}")`.
- Do not catch exceptions just to re-raise them with another message.

## 8. Control flow

- Prefer a comprehension over a loop that only appends.
- Prefer early returns over nested `if`/`else`.
- Keep functions under about 30 lines; extract a private helper when a
  function grows a second responsibility (measuring vs. rendering).
- No recursion for table or list processing.

## 9. Formatting

The code is formatted to a 100-column limit with four-space indents. Trailing
commas in multi-line literals. Two blank lines between top-level
definitions. No trailing whitespace. Imports are never wildcarded.

## 10. Tests

Tests live next to the package in `tests/`, are plain pytest functions, and
use literal expected strings rather than re-implementing the renderer. A
rendering test shows the whole expected table as a triple-quoted string so a
reviewer can read it.

## 11. Performance

The renderers process tables of a few hundred rows at most, so clarity wins
over speed. Still, avoid quadratic work: measure each cell once, keep the
column widths in a list, and build each line with one `join`. Do not cache
results at module level; the pipeline calls the renderers with different
constants bound between calls.

## 12. Compatibility and versioning

mdtools follows semantic versioning from the consumers' point of view: a new
public function or a new keyword-only option is a minor change; changing
output bytes of an existing function is a major change, because the three
consuming repositories commit generated tables and a byte change shows up as
noise in hundreds of files. When in doubt, add an option with a default that
keeps today's output.

## 13. Comments

Write comments for the reason, not the mechanism: `# viewers align; we only
pad on the right` is useful, `# loop over rows` is not. No commented-out
code. No TODO without an owner and a backlog reference.
