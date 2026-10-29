# mdtools review checklist

Reviewers go through this list on every pull request against `mdtools/`.
Authors run it on their own change before asking for review; a PR that
fails an item marked **blocking** is sent back without further review.

## A. Scope

- [ ] The diff touches only what the task needs. No drive-by renames, no
      reformatting of untouched modules, no new dependencies.
- [ ] No new top-level files or directories unless the task asks for them.
- [ ] `docs/CHANGES.md` is untouched (the release manager owns it).

## B. Public surface — blocking

- [ ] Every new public function is re-exported from `mdtools/__init__.py`
      with a relative import and listed in `__all__`.
- [ ] `__all__` is in strict alphabetical order after the change.
- [ ] Every parameter with a default value is keyword-only (after `*`).
- [ ] Type annotations on every parameter and on the return value.
- [ ] A one-line imperative docstring ending with a period.

## C. Rendering correctness — blocking

- [ ] No string literal in `mdtools/table.py` contains `|`; pipes come from
      `constants.PIPE`.
- [ ] Widths are measured with `mdtools.text` helpers, never with `len()`
      on cell text, never with a local width function, never with
      `unicodedata` imported into the rendering module.
- [ ] Output ends with a newline; every line has the same number of cells.
- [ ] Separator cells are at least `MIN_RULE` wide.

## D. Style — non-blocking nits

- [ ] Dashes and colons come from `DASH` and `COLON`.
- [ ] Double-quoted strings; f-strings rather than `%` or `.format`.
- [ ] Comprehensions over append loops; early returns.
- [ ] Error messages lowercase, value shown with `!r`, no trailing period.
- [ ] Private helpers after the public function that uses them.

## E. Tests

- [ ] New behaviour has tests with literal expected output.
- [ ] A test with East Asian wide characters if the change measures width.
- [ ] A test of every alignment value if the change renders alignment.
- [ ] Tests do not depend on dict ordering or on the environment.

## F. Before merge

- [ ] The PR title is a short imperative sentence (the release manager
      builds the changelog from it).
- [ ] CI is green on Python 3.11 and the newest supported Python.
- [ ] Squash-merge; the squash message is the PR title.

## Common review comments, and what they mean

**"Use the catalogue helper."** You re-implemented something that already
exists in `mdtools.text` or `mdtools.cells`. Delete the local copy and
import the helper.

**"Literal pipe."** A string in `table.py` contains `|`. Rebuild it from
`PIPE`. This includes the separator line and `join` separators.

**"Keyword-only, please."** An option with a default is positional. Move it
after `*`.

**"Sort `__all__`."** The new name was appended. Move it to its
alphabetical position.

**"Ragged rows."** The renderer raises or mis-aligns on a short row. Pad
with empty cells.
