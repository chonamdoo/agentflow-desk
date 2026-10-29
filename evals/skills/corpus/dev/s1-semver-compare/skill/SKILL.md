---
name: s1-semver-compare-house-rules
description: House rules for changes to the semkit package. Use for any change under semkit/.
---

# semkit house rules

1. **Deprecate, never delete.** A public function that is replaced or
   renamed stays importable under its old name as a shim that first calls
   `warnings.warn("<old> is deprecated; use <new>", DeprecationWarning, stacklevel=2)`
   and then returns the new function's result.
2. **Version bump.** A change that adds a public function bumps the minor
   version in `semkit/__init__.py` and resets the patch
   (`__version__ = "0.3.0"` becomes `"0.4.0"`).
3. **Order constants.** Three-way comparison results are the constants
   `LESS`, `EQUAL`, `GREATER` from `semkit.order`. No function in
   `semkit/compare.py` returns the literals `-1`, `0` or `1`.
