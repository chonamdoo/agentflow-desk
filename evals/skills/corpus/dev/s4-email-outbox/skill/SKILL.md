---
name: s4-email-outbox-house-rules
description: House rules for changes to the outbox package. Use for any change under outbox/.
---

# outbox house rules

Follow all of these for every change to `outbox/`:

1. **Tunables live in settings.** `outbox/worker.py` and `outbox/queue.py`
   contain no numeric literal other than `0` and `1`. Every other number
   (delays, factors, limits) is an UPPER_CASE name in `outbox/settings.py`
   that the code imports.
2. **Frozen, slotted dataclasses.** Every dataclass you add to `outbox/` is
   declared `@dataclass(frozen=True, slots=True)`.
3. **Schema bumps.** Any change to what a queue file line holds raises
   `SCHEMA_VERSION` in `outbox/store.py` by exactly one and adds a function
   `upgrade_v<old>(record) -> record` (for example `upgrade_v2` when going
   from 2 to 3) that `read_record` applies to old lines. Existing upgrade
   functions stay.
4. **Events.** Report through `outbox.log.event` only: a retry is the event
   `"outbox.retry"`, an email that goes dead is `"outbox.dead"` (both with
   `message_id=`). Nothing in `outbox/` calls `print` or imports `logging`.
