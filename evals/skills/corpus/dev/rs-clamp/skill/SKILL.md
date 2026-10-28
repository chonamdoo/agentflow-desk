---
name: pctkit-house-rules
description: House rules for changes to the pctkit crate. Use for any change under src/.
---

# pctkit house rules

1. **must_use.** Every new public function returning a value carries `#[must_use]`.
2. **Examples.** Every new public function's doc comment has a `# Examples`
   section with a fenced code block.
3. **No panics.** Never call `unwrap()`, `expect(` or `panic!` in `src/`.
4. **Changelog.** Add one line under `## Unreleased` in `CHANGELOG.md` that
   starts with `- Added:` and names the function in backticks.
