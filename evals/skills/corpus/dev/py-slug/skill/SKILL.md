---
name: textkit-house-rules
description: House rules for changes to the textkit package. Use for any change under textkit/.
---

# textkit house rules

1. **Exports.** Every new public function is listed in its module's `__all__`.
2. **Doctest.** Every new public function's docstring contains at least one
   doctest example line starting with `>>> ` that calls it.
3. **No regex.** Modules under `textkit/` never import `re` (use `str`
   methods and `unicodedata`).
4. **API table.** Add one row for the new function to the table in
   `docs/API.md`: `| \`name\` | module | summary |`.
