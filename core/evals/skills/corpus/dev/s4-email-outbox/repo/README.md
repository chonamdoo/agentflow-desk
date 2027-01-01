# outbox

A queue-backed email outbox. Producers `enqueue` emails; a `Worker` drains
the queue through a `Transport`. The queue persists itself to a JSON lines
file (`outbox.store`) so that a restart picks up where it left off.

- `outbox.message` — the `Email` value and its validation
- `outbox.queue` — `OutboxQueue`, in-memory with JSON lines persistence
- `outbox.store` — the on-disk record format and its upgrades
- `outbox.transport` — the `Transport` interface and `FakeTransport`
- `outbox.worker` — `Worker.run_once`
- `outbox.log` — structured events
- `outbox.settings` — tunables

Run the tests with `python -m pytest`.
