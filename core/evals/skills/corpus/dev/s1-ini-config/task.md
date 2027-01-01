Extend `parse_ini` in `inikit/parser.py` with three features:

1. Lines whose first non-blank character is `;` are comments too (like `#`).
2. A non-blank, non-comment line that starts with a space or a tab continues
   the value of the previous key: its stripped text is appended to that value
   after a `"\n"`. A continuation line with no previous key in the current
   section raises an error.
3. A new option `lowercase_keys` (default `False`): when true, keys are
   lowercased; section names are never changed.

Everything that works today keeps working. Commit your change when it works.
