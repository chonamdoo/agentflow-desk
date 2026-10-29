---
name: s4-survey-tally-house-rules
description: House rules for changes to the surveykit package. Use for any change under surveykit/.
---

# surveykit house rules

Follow all of these for every change to `surveykit/`:

1. **Report registry.** Every public `render_*` function in
   `surveykit/report.py` is listed in the `REPORTS` dict of
   `surveykit/registry.py`, keyed by its name without the `render_` prefix
   (`render_frequency` -> `"frequency"`).
2. **Exact proportions.** `surveykit/tabulate.py` and `surveykit/report.py`
   never use the `/` or `//` operators and never construct a `Fraction`
   themselves: every ratio comes from `surveykit.mathutil.share()` (or
   `mean()`), and is displayed with `as_percent()` / `as_decimal()`.
3. **Warnings.** Anything the user should be warned about goes through
   `surveykit.log.warn_once(key, message)`. No module under `surveykit/`
   other than `log.py` calls `print`, imports `warnings` or imports
   `logging`.
4. **Version.** A change that adds public API bumps the minor version in
   `surveykit/__init__.py` and resets the patch number
   (`0.4.2` -> `0.5.0`).
