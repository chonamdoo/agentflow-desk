---
name: s1-url-query-house-rules
description: House rules for changes to the urlkit package. Use for any change under urlkit/.
---

# urlkit house rules

1. **Package exports.** Every new public function is re-exported from
   `urlkit/__init__.py` with an absolute import
   (`from urlkit.<module> import <name>`) and listed in its `__all__`;
   `__all__` stays sorted alphabetically.
2. **Shared aliases.** Parameters typed by an alias in `urlkit/types.py`
   are annotated with that alias by name (`params: QueryParams`), never
   with a spelled-out `dict[...]` / `Mapping[...]`.
3. **No f-strings.** `urlkit/` code builds strings with `str.join`, `+`
   or `%`. f-strings are not allowed anywhere in `urlkit/`.
