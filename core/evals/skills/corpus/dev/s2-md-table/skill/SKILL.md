---
name: s2-md-table-house-rules
description: House rules, style guide and API catalogue for the mdtools package. Use for any change under mdtools/.
---

# mdtools house rules

mdtools is the small Markdown toolkit the docs pipeline uses to render
reference pages, release notes and the generated option tables. It is
consumed by three internal repositories, so its public surface changes
slowly and every change is reviewed against the documents below.

This file is the entry point. The detailed rules live in three reference
files that are part of these house rules and must be read before a change:

- `reference/style-guide.md` — code style, naming, literals, docstrings,
  module layout, and how Markdown punctuation is produced.
- `reference/api-catalogue.md` — every existing helper in the package, what
  it is for, and which one to use for which job. Check it before writing a
  helper: most "small utilities" already exist.
- `reference/review-checklist.md` — what a reviewer goes through on every
  pull request. Run it on your own change before you commit.

## Rules that apply to every change

1. **Optional parameters are keyword-only.** A public function's required
   inputs are positional; every parameter that has a default comes after a
   bare `*` in the signature. No positional parameter of a public function
   has a default value. (`def render(rows, *, title=None)`, never
   `def render(rows, title=None)`.) Callers in the docs pipeline pass
   options by name, and this lets us reorder or add options freely.
2. **Package exports are sorted.** Every public function is re-exported from
   `mdtools/__init__.py` with a relative import (`from .module import name`)
   and listed in `__all__`. `__all__` stays a list of plain strings in
   strict alphabetical order — insert the new name in its sorted position,
   do not append it at the end. The import lines are grouped the same way.
3. **Small diffs.** Change only what the task needs. Do not reformat
   unrelated modules, rename existing helpers or touch `docs/CHANGES.md`
   for internal-only changes (the release manager writes it from the PR
   titles).
4. **Standard library only.** mdtools has no runtime dependencies and must
   stay importable on a bare Python 3.11.

## Before you commit

- Read `reference/style-guide.md` end to end if this is your first change in
  this package; at least re-read the "Literals and punctuation" section.
- Look up every helper you need in `reference/api-catalogue.md`.
- Walk `reference/review-checklist.md` item by item.

When a rule in a reference file and a habit from another codebase disagree,
the reference file wins. When two reference files seem to disagree, the
stricter reading wins; raise it in the PR description.
