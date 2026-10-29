"""The worker drains the queue through a transport."""

from __future__ import annotations

from dataclasses import dataclass

from outbox import log
from outbox.errors import PermanentError, TransientError
from outbox.queue import DEAD, SENT, OutboxQueue
from outbox.settings import BATCH_SIZE, MAX_ATTEMPTS, RETRY_BASE_SECONDS, RETRY_FACTOR
from outbox.transport import Transport


@dataclass(frozen=True, slots=True)
class RunSummary:
    """What one `run_once` did."""

    sent: int = 0
    retried: int = 0
    dead: int = 0


class Worker:
    """Sends due emails, at most BATCH_SIZE per run, retrying transient failures."""

    def __init__(self, queue: OutboxQueue, transport: Transport) -> None:
        self.queue = queue
        self.transport = transport

    def _dead(self, message_id: str, reason: str) -> None:
        self.queue.mark(message_id, DEAD)
        log.event("outbox.dead", message_id=message_id, reason=reason)

    def run_once(self, now: float) -> RunSummary:
        """Try every due email once."""
        sent = retried = dead = 0
        for email in self.queue.due(now)[:BATCH_SIZE]:
            try:
                self.transport.send(email)
            except PermanentError as exc:
                self._dead(email.message_id, str(exc))
                dead += 1
                continue
            except TransientError as exc:
                attempts = self.queue.attempts_of(email.message_id) + 1
                if attempts >= MAX_ATTEMPTS:
                    self._dead(email.message_id, str(exc))
                    dead += 1
                    continue
                not_before = now + RETRY_BASE_SECONDS * RETRY_FACTOR ** (attempts - 1)
                self.queue.retry_later(email.message_id, attempts, not_before)
                log.event("outbox.retry", message_id=email.message_id, attempts=attempts, not_before=not_before)
                retried += 1
                continue
            self.queue.mark(email.message_id, SENT)
            log.event("outbox.sent", message_id=email.message_id)
            sent += 1
        return RunSummary(sent=sent, retried=retried, dead=dead)
