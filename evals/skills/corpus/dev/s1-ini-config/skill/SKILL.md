---
name: s1-ini-config-house-rules
description: House rules for changes to the inikit package. Use for any change under inikit/.
---

# inikit house rules

1. **Keyword-only options.** Every new parameter added to an existing public
   function is keyword-only (it comes after a bare `*` in the signature).
   Positional parameters are frozen once released.
2. **Options doc.** Every new option gets one bullet in the `## Options`
   section of `README.md`, in exactly this form:
   ``- `name` (default: `value`): what it does.``
3. **Examples.** Every change to the accepted syntax ships a *new* file
   `examples/<topic>.ini` that uses the new syntax. Existing files under
   `examples/` are frozen: never edit them.
