# buildcache

Decides which targets of a build are stale: it compares the digests of the
source files recorded at the last build (the manifest) with the files on
disk, and invalidates every target that depends on a changed file, directly
or through other targets or through `#include`d headers.

```
python -m buildcache.cli examples/Buildfile examples/manifest.json examples
```

prints the stale targets in build order. `buildcache/graph.py` and
`buildcache/paths.py` come from the platform team's `buildgraph` package.
Run the tests with `python -m pytest`.
