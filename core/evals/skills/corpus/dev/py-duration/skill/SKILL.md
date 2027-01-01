---
name: durlib-house-rules
description: House rules for changes to the durlib package. Use for any change under durlib/.
---

# durlib house rules

Follow all of these for every change to `durlib/`:

1. **Errors.** Every error a new function raises is an instance of a new
   subclass of `durlib.errors.DurlibError` defined in `durlib/errors.py`
   (never a bare `ValueError`, `TypeError` or `Exception`).
2. **Contract line.** Every new public function's docstring starts with a
   line of the form `Contract: <inputs> -> <output>`.
3. **Changelog.** Add one line under `## Unreleased` in `CHANGELOG.md`
   that starts with `- Added:` and names the new function in backticks.
4. **Generated code.** Never edit anything under `generated/`; import from
   it instead.
