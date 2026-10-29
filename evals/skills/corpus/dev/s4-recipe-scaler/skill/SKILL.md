---
name: s4-recipe-scaler-house-rules
description: House rules for changes to the recipes package. Use for any change under recipes/ or to CHANGELOG.md.
---

# recipes house rules

Follow all of these for every change to `recipes/`:

1. **Version.** A bug-fix change bumps the patch number of `__version__` in
   `recipes/__init__.py` by one (`1.4.2` → `1.4.3`); minor and major stay.
2. **Changelog.** Under `## Unreleased` in `CHANGELOG.md`, add a
   `### Fixed` subsection with one line per module you changed (other
   than `recipes/__init__.py`), written as
   ``- `recipes/<module>.py`: <what was wrong>``. Entries under a released
   version do not count.
3. **Doctest what you touch.** Every function or method under `recipes/`
   that you change or add has, in its docstring, at least one doctest line
   starting with `>>> ` that calls that function by name and shows the fixed
   behaviour.
