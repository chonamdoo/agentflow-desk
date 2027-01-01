---
name: s4-permissions-house-rules
description: House rules for changes to the acl package. Use for any change under acl/ or docs/POLICY.md.
---

# acl house rules

Follow all of these for every change to `acl/`:

1. **Deprecation shims.** A public function or method that is renamed keeps
   its old name as a shim: it calls
   `warnings.warn(..., DeprecationWarning, stacklevel=2)` and then
   delegates to the new name. Never delete the old name in the same change.
2. **Policy grammar doc.** Every directive the policy parser accepts is
   listed in the `## Directives` section of `docs/POLICY.md` as a bullet
   starting ``- `<directive> <arguments>` ``.
3. **Error codes.** Every `raise` in `acl/` passes a message that starts
   with `ACL-<three digits>: `. Each code appears in exactly one `raise`
   statement in the package; a new error site takes a new code.
4. **Audited decisions.** Every public method you add to `Checker` records
   its decision by calling `self._audit(...)` itself.
