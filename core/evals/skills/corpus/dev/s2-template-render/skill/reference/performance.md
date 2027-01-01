# Performance rules for the render path

A campaign renders one template once per recipient: a few million calls
with the same template string and a different context each time. The
notification service budgets 2 µs of renderer time per message at the
95th percentile. This document lists what the render path may and may not
do to stay within that budget. It is binding for `tmpl/render.py`.

## 1. Split scanning from substitution

Rendering has two phases:

1. **Scanning** — turning the template string into a sequence of segments:
   literal text, and placeholders (path segments, filter names, and the
   offset of the placeholder). Scanning depends only on the template
   string. All syntax errors (unclosed placeholder, empty placeholder,
   empty filter name) are detected here.
2. **Substitution** — walking the segments with a context: looking up
   paths, applying filters, joining text. Substitution depends on the
   context. Lookup errors (undefined variable, unknown filter) are
   detected here.

Keep the phases in separate functions. `render` calls the scanner, then
substitutes.

## 2. Cache the scanner with functools

**The scanning function is decorated with `functools.lru_cache`** (or its
unbounded form `functools.cache`) and `render` obtains the segments by
calling that decorated function. Do not hand-roll a cache: no module-level
dictionaries keyed by template, no `global` statements, no attributes on
the function object, no class with a cache field. A hand-rolled cache has
been the cause of two incidents (one memory leak with no bound, one race
under the threaded worker that returned another template's segments); the
standard library's cache is bounded, thread-safe and observable through
`cache_info()`, which the service exports as a metric.

Use `@lru_cache(maxsize=256)` unless you have measurements that justify
another size; campaigns use a few dozen templates at a time.

Consequences of caching that the scanner must respect:

- Its argument is the template string only (hashable). Never pass the
  context to a cached function: contexts are dictionaries, not hashable,
  and caching per context would be useless anyway.
- Its return value is shared between calls, so it must be immutable: a
  `tuple` of segments, each segment a `str` or a `tuple`. Never return a
  `list` or a `dict` from a cached function.
- Exceptions are not cached by `lru_cache`; a bad template is re-scanned
  (and fails again) on each call. That is fine — bad templates do not reach
  campaigns.

## 3. What substitution must not do

Per call, the render path must not:

- re-scan the template or search it for braces;
- compile regular expressions (the package does not use `re` at all);
- build dictionaries or sets that do not depend on the context;
- import modules;
- format the error message of an error it does not raise.

It may:

- look up path segments in the context, one dictionary access each;
- look up filter functions in `FILTERS`, one dictionary access each;
- append to a list and `"".join` it at the end.

## 4. Measuring

`python -m timeit -s "from tmpl.render import render" "render('Hi {{ user.name | title }}', {'user': {'name': 'ada'}})"`
should report well under 2 µs per loop on a developer laptop once the
cache is warm. The CI benchmark job runs the same measurement with a
handful of templates; a regression of more than 20 % fails the job.

## 5. Things that look like optimisations but are not allowed

- **Caching rendered output.** Output depends on the context; a cache keyed
  by `(template, frozen context)` costs more to key than to render.
- **Pre-binding filters at scan time.** Storing filter function objects in
  the cached segments means a filter registered after the first render of
  a template is never seen, and it couples the scanner to the registry.
  Segments hold filter *names*; substitution looks them up.
- **`str.format` / `string.Template` on the template text.** Both
  interpret characters the language treats as literal.
- **`sys.intern` on segments.** No measurable gain, and it hides bugs.

## 6. Review checklist

- [ ] scanning and substitution are separate functions (§1);
- [ ] the scanner is decorated with `functools.lru_cache`/`functools.cache`
      and `render` calls it (§2);
- [ ] no hand-rolled cache, no `global` (§2);
- [ ] the scanner returns tuples only (§2);
- [ ] no per-call work from the forbidden list (§3);
- [ ] segments hold filter names, not functions (§5).
