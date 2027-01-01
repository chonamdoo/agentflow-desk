---
name: s3-confdsl-house-rules
description: House rules for changes to the kconf configuration-language package. Use for any change under kconf/.
---

# kconf house rules

1. **Grammar methods.** Every grammar method of `kconf.parser.Parser` is
   named `_p_<rule>`, and the first line of its docstring is that rule's
   production, `<rule> := ...` (e.g. `pair := key "=" value NEWLINE`).
   Besides grammar methods, `Parser` only has `__init__`, `parse` and the
   token helpers `_peek`, `_advance`, `_at`, `_expect`; any other helper is
   a module-level function.
2. **Future import.** Every module under `kconf/` that you create or change
   has `from __future__ import annotations` as its first statement after
   the module docstring.
3. **Message catalogue.** Every error raised in `kconf/lexer.py` and
   `kconf/parser.py` takes its message from `kconf.messages.MESSAGES`:
   `raise ParseError(MESSAGES["<key>"].format(...), line=..., col=...)`.
   No literal or f-string messages; add new templates to the catalogue.
4. **Token registry.** Every token kind is a constant `NAME = "NAME"` in
   `kconf/tokens.py` with an entry in `tokens.DESCRIPTIONS`; the lexer and
   parser refer to kinds only through these constants.
