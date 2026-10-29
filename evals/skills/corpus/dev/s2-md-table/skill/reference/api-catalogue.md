# mdtools API catalogue

This catalogue lists every helper the package already has, what it is for,
and when to use it. Before writing any helper, find it here; if it exists,
use it rather than re-implementing it locally. Duplicated helpers are the
most common reason a review is sent back.

Each entry gives the import path, the signature, a description, and the
cases it covers. "Public" entries are re-exported from `mdtools`; "internal"
entries are imported from their module by other mdtools modules only.

## mdtools.constants (internal)

| name | value | use |
|---|---|---|
| `PIPE` | `"|"` | table cell separator |
| `DASH` | `"-"` | separator rule fill |
| `COLON` | `":"` | alignment marker in separator cells |
| `SPACE` | `" "` | cell padding |
| `NEWLINE` | `"\n"` | line end |
| `MIN_RULE` | `3` | minimum width of a separator rule |

These are the only source of Markdown punctuation in rendering code (see
the style guide, "Literals and punctuation"). They are plain module
attributes so the docs pipeline can rebind them for its other exporters.

## mdtools.text (internal)

### `display_width(text: str) -> int`

Returns the number of monospace columns `text` occupies: East Asian wide and
full-width characters count 2, combining marks count 0, everything else 1.
This is **the** way to measure text in mdtools. Any column-width
computation — the width of a table column, the padding of a cell, the
length of a separator rule — goes through `display_width` (directly or via
`pad_right` below), imported from `mdtools.text` (`from .text import
display_width` inside the package). Do not call `len()` on cell text for
widths, do not import `unicodedata` in rendering modules, and do not write a
local copy of this function under the same or another name: the docs
pipeline monkeypatches `mdtools.text.display_width` to apply its
terminal-specific width table, and a local copy silently opts out of that.

Covers: ASCII, CJK ideographs, full-width forms, Hangul, combining accents.
Does not cover: emoji ZWJ sequences (counted per code point; acceptable for
the docs we render).

### `pad_right(text: str, width: int) -> str`

Pads `text` with spaces on the right until its display width is `width`.
Never truncates; text already wider than `width` is returned unchanged.
Use it for left-aligned cell padding.

## mdtools.cells (public)

### `escape_cell(text: str) -> str`

Makes an arbitrary value safe to place inside one Markdown table cell:
escapes the cell separator with a backslash, folds newlines into spaces and
strips surrounding whitespace. Renderers do not call it implicitly — the
caller decides whether its values need escaping, because pre-escaped values
from the option generator would otherwise be escaped twice.

## mdtools.strip (public)

### `strip_md(text: str) -> str`

Removes `**`, `__`, `*`, `_` and backtick emphasis markers. It is a
best-effort cleaner for titles that end up in plain-text contexts (HTML
`<title>`, man-page headers); it is not a Markdown parser.

## mdtools.table (public)

Table rendering. At the time of writing the module holds only its
docstring; table functions added here are public and are re-exported from
the package (see SKILL.md, "Package exports are sorted").

Design notes for table rendering, agreed in the docs-pipeline design review:

- Output is GitHub-flavoured Markdown: a header line, a separator line, the
  body lines, each line terminated by a newline.
- Cells are padded so the pipes line up in a monospace editor; this is what
  makes generated tables reviewable in diffs.
- A separator cell is at least `MIN_RULE` dashes wide.
- Alignment markers use `COLON` on the left, right or both ends of the
  separator cell; padding of body cells is not changed by alignment (the
  renderer pads on the right; viewers handle the alignment).
- Ragged input (a row shorter than the header) is padded with empty cells,
  never rejected; a row longer than the header is a caller error.

## Planned, not yet available

- `mdtools.lists.bullet_list(items, *, ordered=False)` — tracked in the
  docs-pipeline backlog. Do not add it as a side effect of another change.
- A `wrap` helper for long cells. Rejected for now: tables are not wrapped,
  long cells are the caller's concern.

## Deprecated

Nothing is deprecated at the moment. When something is, it moves to this
section with its replacement and the release it will be removed in.
