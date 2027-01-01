"""The worker drains the queue through a transport."""

from __future__ import annotations

from outbox import log
from outbox.errors import TransportError
from outbox.queue import DROPPED, SENT, OutboxQueue
from outbox.settings import BATCH_SIZE
from outbox.transport import Transport


class Worker:
    """Sends pending emails, at most BATCH_SIZE per run."""

    def __init__(self, queue: OutboxQueue, transport: Transport) -> None:
        self.queue = queue
        self.transport = transport

    def run_once(self) -> int:
        """Try every pending email once; return how many were sent."""
        sent = 0
        for email in self.queue.pending()[:BATCH_SIZE]:
            try:
                self.transport.send(email)
            except TransportError as exc:
                self.queue.mark(email.message_id, DROPPED)
                log.event("outbox.dropped", message_id=email.message_id, reason=str(exc))
                continue
            self.queue.mark(email.message_id, SENT)
            log.event("outbox.sent", message_id=email.message_id)
            sent += 1
        return sent
