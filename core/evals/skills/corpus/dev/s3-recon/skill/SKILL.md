---
name: s3-recon-house-rules
description: House rules for changes to the recon reconciliation package. Use for any change under recon/ or to CHANGELOG.md.
---

# recon house rules

1. **Integer cents only.** Money is an `int` number of cents from the moment
   it is read. Nothing under `recon/` uses `float` (no `float(...)` call,
   no float literal) or the `decimal` module, not even as an intermediate
   step; convert amount text to cents with string and `int` operations.
2. **Vendored code is frozen.** Never edit anything under `recon/vendor/`
   (it is upgraded only as a whole). Adapt its behaviour from the `recon`
   modules that call it.
3. **Changelog.** Every fix adds a line under `## Unreleased` in
   `CHANGELOG.md`, inside a `### Fixed` subsection (create it if missing),
   of the form `- <what was wrong, user-visible> (#<issue>)` — the line
   ends with the issue number in parentheses, e.g. `(#49)`.
