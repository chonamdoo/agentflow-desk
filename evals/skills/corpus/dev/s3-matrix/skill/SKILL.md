---
name: s3-matrix-house-rules
description: House rules for changes to the linal linear-algebra package. Use for any change under linal/.
---

# linal house rules

1. **Tolerance.** No module under `linal/` other than `linal/_tol.py`
   contains a float literal — not even `0.0` or `1.0` (write `0`/`1`, or
   `float(...)`). Every zero / equality test on computed floats goes
   through `linal._tol` (`is_zero`, `close`); in particular the pivot test
   of any elimination code calls `is_zero`.
2. **Slots.** Every class under `linal/` (exception classes in
   `linal/errors.py` aside) declares `__slots__` in its class body. No
   `@dataclass`, `NamedTuple` or `namedtuple` result types: write a small
   slotted class instead.
3. **Package exports.** Every new public name is re-exported from
   `linal/__init__.py` and listed in its `__all__`, which stays in plain
   `sorted()` order (uppercase names first).
4. **Complexity.** Every new public function and method has a docstring
   with a line `Complexity: O(...)` giving its time complexity in terms of
   the matrix size (e.g. `Complexity: O(n^3)`).
