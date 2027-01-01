---
name: s3-depgraph-house-rules
description: House rules for changes to the depgraph package. Use for any change under depgraph/.
---

# depgraph house rules

Follow all of these for every change to `depgraph/`:

1. **No recursion.** Dependency graphs can be thousands of levels deep, so
   no function or method in `depgraph/` may call itself, directly. Walk
   graphs and search trees with an explicit stack or queue.
2. **Value classes.** Every new class in `depgraph/` that holds data (any
   class that is not an exception) is declared
   `@dataclass(frozen=True, slots=True)` — not a plain class, not a
   `NamedTuple`, not a mutable dataclass.
3. **Versioning.** A change that adds public API bumps the minor version in
   `depgraph/__init__.py` and resets the patch (`0.7.2` -> `0.8.0`), and
   adds a `## <new version>` section at the top of `CHANGELOG.md` listing
   the changes.
