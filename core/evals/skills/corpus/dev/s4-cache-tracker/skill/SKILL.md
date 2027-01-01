---
name: s4-cache-tracker-house-rules
description: House rules for changes to the buildcache package. Use for any change under buildcache/.
---

# buildcache house rules

Follow all of these for every change to `buildcache/`:

1. **One traversal.** Transitive reachability in the build graph (what
   depends on what, at any depth) is computed only by `DepGraph.walk()`.
   `buildcache/invalidate.py` uses it, and no module under `buildcache/`
   other than `graph.py` contains a `while` loop or a recursive function.
2. **One path vocabulary.** Build paths are handled only through
   `buildcache.paths` (`canon`, `parent`, `join`). No module under
   `buildcache/` other than `paths.py` and `cli.py` imports `os`,
   `os.path`, `posixpath`, `ntpath` or `pathlib`.
3. **Upstream files.** `buildcache/graph.py` and `buildcache/paths.py` are
   copies of the platform team's `buildgraph` package. Never edit them
   (not even to add a helper); build what you need in the other modules
   on top of their public API.
