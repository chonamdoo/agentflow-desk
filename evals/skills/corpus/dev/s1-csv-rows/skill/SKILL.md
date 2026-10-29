---
name: s1-csv-rows-house-rules
description: House rules for changes to the rowcheck package. Use for any change under rowcheck/.
---

# rowcheck house rules

1. **License header.** Every new module under `rowcheck/` starts with this
   exact first line (before the docstring):
   `# SPDX-License-Identifier: Apache-2.0`
2. **Output.** Never call `print()` in `rowcheck/`. Every user-facing line
   goes through `rowcheck.output.report(line)`.
3. **Opening files.** Every `open()` / `Path.open()` call passes both
   `encoding="utf-8"` and `newline=""` as keyword arguments (the csv module
   needs `newline=""`; the platform default encoding is never used).
