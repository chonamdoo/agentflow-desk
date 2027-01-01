---
name: s1-date-range-house-rules
description: House rules for changes to the datekit package. Use for any change under datekit/.
---

# datekit house rules

1. **Argument checks.** Public functions validate arguments only with
   `datekit.checks.require(condition, message)`. They never contain a
   `raise` statement of their own.
2. **Iterator annotation.** A generator's return annotation is
   `Iterator[<item type>]`, with `Iterator` imported from `collections.abc`
   (not `typing`, and not `Generator[...]`).
3. **Yields section.** A generator's docstring has a line that is exactly
   `Yields:` followed by an indented line describing the items.
