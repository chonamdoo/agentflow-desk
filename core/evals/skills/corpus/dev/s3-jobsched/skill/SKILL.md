---
name: s3-jobsched-house-rules
description: House rules for changes to the jobsched package. Use for any change under jobsched/.
---

# jobsched house rules

Follow all of these for every change to `jobsched/`:

1. **Error catalogue.** A new failure kind gets its own exception class in
   `jobsched/errors.py` (a `SchedulerError` subclass) with its own unused
   `code = "JSnnn"`, and every class in `errors.py` has a row in the table
   of `docs/ERRORS.md`: `| JSnnn | \`ClassName\` | raised when ... |`, the
   code in the row equal to the class's `code`.
2. **No literal defaults.** The default value of a parameter of a new
   function is never a literal: define it as an UPPER_CASE constant in
   `jobsched/constants.py` and use that name (`limit=DEFAULT_LIMIT`).
3. **Events are catalogued.** Every new state transition emits an event of
   kind `job.<state>` through the run's `EventLog.emit`, written as a
   literal string (`self.events.emit("job.<state>", job=name)`), and the
   kind is added to `EVENT_KINDS` in `jobsched/events.py`.
4. **Options are keyword-only.** Every parameter of a new public function
   after its first one is keyword-only (`def f(registry, *, option=...)`).
