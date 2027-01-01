---
name: s3-kvsnap-house-rules
description: House rules for changes to the kvsnap package. Use for any change under kvsnap/ or to its file format.
---

# kvsnap house rules

Follow all of these for every change to `kvsnap/`:

1. **Format versions.** Any change to what a file contains bumps
   `FORMAT_VERSION` in `kvsnap/format.py` by exactly one, keeps a decoder
   for every older version, and adds a `## Version <N>` section to
   `docs/FORMAT.md` (a JSON example plus one bullet per top-level key).
2. **Chained errors.** An exception raised inside an `except` block is
   always chained to the caught exception: `except X as err:` ...
   `raise SomeKVError(...) from err`. Never `from None`, never unchained
   (older code that does this is legacy; do not copy it).
3. **Deprecation shims.** A renamed public function keeps its old name as a
   real `def` that calls
   `warnings.warn("<old> is deprecated; use <new>", DeprecationWarning, stacklevel=2)`
   and then returns the new function's result. No plain aliases
   (`old = new`).
4. **Lock discipline.** Every change to a `Store`'s `_data` or `_snapshots`
   (assignment, `del`, or a mutating call like `.pop()`/`.clear()`/
   `.update()`) happens inside a `with self._lock:` block (`__init__`
   excepted).
