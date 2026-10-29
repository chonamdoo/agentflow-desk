# Concurrency in the stock ledger

The warehouse service runs a pool of worker threads, one per scanner
station, and all of them record movements into the same `Ledger` instance.
This document describes how the ledger stays consistent under that load.
It is binding for every change to `stock/ledger.py`.

## 1. The lock

Each `Ledger` owns one re-entrant lock, `self._lock`, a
`threading.RLock` created in `__init__`. It is re-entrant on purpose: a
locked method may call another locked method, and a transaction holds the
lock while the methods called inside it take it again.

Do not create other locks, do not replace the `RLock` with a `Lock`, and
do not expose the lock publicly.

## 2. Which methods take the lock

The check-then-append sequence of a movement ("is there enough stock? then
record the shipment") is only correct if no other thread can record a
movement for the same SKU between the check and the append. Two stations
shipping the last unit at the same moment is not hypothetical; it happened
twice in the first week of the pilot.

**Every public method that records entries is decorated with `@_locked`**
(the decorator defined in `stock/ledger.py`), directly above the `def`. Do
not write `with self._lock:` inside the method body instead: the
reconciliation tool and the lock-contention profiler both find locked
methods by the decorator, and a hand-written `with` block is invisible to
them. Do not write a second decorator that does the same thing.

That covers today's recording methods other than the legacy `receive`
(see the house guide, "Legacy code") and every recording method added
from now on, such as shipments and adjustments.

Methods that only read (`on_hand`) do not take the lock. A reader may see a
state between two movements of a transaction; that is acceptable for
on-hand displays, and the nightly reconciliation runs on a quiescent
ledger.

## 3. Transactions

A transaction groups several movements so that either all of them stay or
none do. It is implemented as a context manager method `transaction()`.

- The transaction holds the lock for its whole duration: other threads
  cannot record movements while one thread's transaction is open. Because
  the lock is re-entrant, the locked methods called inside the `with` block
  still work.
- Because `transaction()` is a generator-based context manager, the
  `@_locked` decorator would release the lock as soon as the generator is
  created. Do **not** decorate `transaction` with `@_locked`; take the lock
  with `with self._lock:` around the `yield` instead. This is the one place
  where a `with self._lock:` block is the right tool.
- On entry, remember the current length of `self.entries`. If the block
  raises, cut the list back to that length with `self._truncate(mark)` and
  re-raise the same exception. If it finishes normally, do nothing.
- Catch `BaseException`, not `Exception`, so that a `KeyboardInterrupt`
  during a transaction still rolls back.
- Nested transactions work without special handling: each level remembers
  its own mark and truncates to it.

Sequence numbers are reassigned after a rollback (the next entry takes the
first rolled-back number). That is intended: rolled-back entries never
existed as far as finance is concerned.

## 4. What not to do

- Do not hold the lock while calling anything outside the ledger
  (callbacks, I/O). There are none today; keep it that way.
- Do not use `threading.local`, queues or a background writer thread. The
  ledger is a plain object with a lock.
- Do not make `on_hand` take the lock "to be safe"; on-hand displays poll
  frequently and contention would slow the stations down.
- Do not add a `timeout` to lock acquisition. A ledger that cannot take its
  lock is a bug to find, not an error to handle.

## 5. Testing concurrency

Unit tests do not need threads. One test that runs a handful of threads
shipping from the same SKU and checks that `on_hand` never goes negative is
welcome but optional; it must finish in under a second.

## 6. Review checklist (concurrency)

- [ ] every new public recording method carries `@_locked` (§2);
- [ ] no hand-written `with self._lock:` in recording methods (§2);
- [ ] `transaction` is not `@_locked` and holds `self._lock` around its
      `yield` (§3);
- [ ] rollback uses `_truncate` and re-raises (§3);
- [ ] readers do not lock (§2, §4).
