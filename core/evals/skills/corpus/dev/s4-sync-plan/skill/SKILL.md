---
name: s4-sync-plan-house-rules
description: House rules for changes to the syncplan package. Use for any change under syncplan/.
---

# syncplan house rules

Follow all of these for every change to `syncplan/`:

1. **Fix log.** Every bug fix appends exactly one entry to `KNOWN_FIXES` in
   `syncplan/fixes.py`: the next id in sequence (`"SP-<n>"`, one more than
   the last entry) and a one-line, non-empty summary of the defect. Never
   edit or reorder existing entries.
2. **Digest case.** Digests are canonicalised only by
   `syncplan.compare.digest_key()`. No module under `syncplan/` other than
   `compare.py` calls `.lower()`, `.upper()` or `.casefold()`; call
   `digest_key()` wherever two digests are compared or used as keys.
3. **Vendored code.** Never edit, add or delete anything under
   `syncplan/_vendor/` — it is shared byte-for-byte with the lister agent.
   Work around its behaviour in syncplan's own modules instead.
