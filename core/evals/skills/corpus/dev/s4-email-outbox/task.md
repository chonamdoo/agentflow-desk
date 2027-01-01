The outbox worker drops an email on the first failed send. Make delivery
reliable:

1. **Retries.** `Worker.run_once(now: float)` takes the current time in
   seconds. A `TransientError` schedules another attempt: the entry stays
   pending but is not tried again before `now + 30 * 2 ** (attempts - 1)`
   seconds, where `attempts` counts the failed attempts so far (so 30 s
   after the first failure, 60 s after the second, ...). After the 5th
   failed attempt the email is dead instead. A `PermanentError` makes it
   dead at once. Emails that are not due yet are skipped and do not count
   against the batch size. Log each retry and each email that goes dead.
2. **Summary.** `run_once` returns a `RunSummary` (defined in
   `outbox/worker.py`) with integer fields `sent`, `retried` and `dead`
   for that run.
3. **Dead letters.** `OutboxQueue.dead_letters()` returns the dead emails
   in enqueue order; `status_of` reports `"dead"` for them. The old
   `"dropped"` status goes away: entries written as dropped by the current
   release must load as dead.
4. **Idempotent enqueue.** Enqueueing an email whose `message_id` is
   already in the queue (in any status) does nothing.
5. **Restarts.** The attempt count and the next due time survive
   `save()`/`OutboxQueue.load(path)`. Queue files written by the current
   release (and the older v1 files it already reads) must still load; their
   entries start with no failed attempts and are due immediately.

Commit your change when it works.
