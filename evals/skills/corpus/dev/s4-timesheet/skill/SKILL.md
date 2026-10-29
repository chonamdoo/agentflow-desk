---
name: s4-timesheet-house-rules
description: House rules for changes to the tsheet package. Use for any change under tsheet/ or docs/fixes/.
---

# tsheet house rules

Follow all of these for every change to `tsheet/`:

1. **Clock helpers only.** Date and time offsets are built only inside
   `tsheet/clock.py`. No other module imports or calls `timedelta`; use
   `clock.add_days`, `clock.add_minutes`, `clock.next_day` (add a helper to
   `clock.py` if one is missing).
2. **Fix record.** Every bug fix adds one file per bug under `docs/fixes/`
   named `NNNN-<slug>.md`, where `NNNN` is four digits continuing the
   existing numbering without gaps (the first new record takes the next free
   number). The file contains a line starting `Symptom:`, a line starting
   `Cause:` and a line starting `Fix:`.
3. **Fix tag.** Every `.py` file you change for a fix carries a comment
   `# FIX-NNNN` naming the record of that fix, next to the changed code.
4. **Legacy export is frozen.** `tsheet/legacy.py` is what payroll reads; it
   stays byte-for-byte as it is, even when it shares a bug being fixed
   elsewhere.
