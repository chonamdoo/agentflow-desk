`buildcache` misses stale targets.

In the example project, `src/core/limits.h` was edited after the last build
(its digest no longer matches `examples/manifest.json`). `limits.h` is
included by `util.h`, which `src/core/core.c` includes, so `core.o`, the
library built from it and the program linked with that library are all out
of date. Yet

```
python -m buildcache.cli examples/Buildfile examples/manifest.json examples
```

prints nothing. It must print

```
core.o
libcore.a
app
```

Find out why and fix it, so that every target that depends on a changed
file — directly, through other targets, or through any chain of quoted
`#include`s — is reported, in build order, for any project, not just the
example. Keep the command line, the Buildfile and manifest formats and the
public functions' signatures as they are. Commit your change when it works.
