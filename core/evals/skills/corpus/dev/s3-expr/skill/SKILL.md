---
name: s3-expr-house-rules
description: House rules for changes to the exprkit package. Use for any change or bug fix in this repository.
---

# exprkit house rules

Follow all of these for every change:

1. **Generated tables.** `exprkit/tables.py` is generated. Never edit it by
   hand: change `grammar/precedence.txt` and regenerate with
   `python tools/gen_tables.py`, so `tables.py` is exactly the generator's
   output for the grammar. Never edit `tools/gen_tables.py` itself.
2. **Fix marker.** Every code line you change to fix an issue under
   `exprkit/` (other than the generated `tables.py`) carries, on that line
   or on the line directly above it, a comment of the exact form
   `# fix(<ISSUE-ID>): <one-line reason>`, e.g.
   `# fix(EXPR-12): modulo by zero raises EvalError`.
3. **Issue tracker.** When an issue is fixed, move its bullet in
   `docs/KNOWN_ISSUES.md` from `## Open` to `## Fixed`, keeping the
   `- <ISSUE-ID>: <summary>` form. Leave every other bullet where it is.
