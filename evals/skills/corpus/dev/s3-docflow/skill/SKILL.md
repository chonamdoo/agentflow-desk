---
name: s3-docflow-house-rules
description: House rules for changes to the docflow workflow package. Use for any change under docflow/ or to CHANGES.rst.
---

# docflow house rules

1. **Generic engine.** `docflow/engine.py` never names a specific state or
   action: no state constants (`states.REVIEW`, ...) and no action or state
   name strings (`"approve"`, `"review"`, ...). Behaviour that belongs to
   one action is a guard in `docflow/guards.py` registered with
   `@guard("<action>")`; behaviour that belongs to a transition is a column
   of the table in `docflow/transitions.py`.
2. **Error codes.** Every `raise` under `docflow/` raises an error built with
   a constant from `docflow/codes.py` as its first argument
   (`WorkflowError(codes.MISSING_ROLE, ...)`), never a string literal. A new
   kind of failure gets its own new constant, appended at the end of
   `codes.py` with the next free number (`DF108`, `DF109`, ...); existing
   codes are never changed, reused or renumbered.
3. **Changelog.** Every user-visible change adds an entry under
   `Unreleased` in `CHANGES.rst`, of the form
   `* [feature] ...`, `* [fix] ...` or `* [change] ...`, naming each new action
   in double backticks (``` ``request_changes`` ```).
4. **Record schema.** A change to the stored record format bumps
   `store.SCHEMA_VERSION` by exactly one and adds a function
   `_migrate_<old>_to_<new>(record) -> record` registered in
   `store.MIGRATIONS[<old>]`. `from_record` itself never papers over missing
   fields with defaults.
