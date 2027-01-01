"""A check the agent kept next to the package."""

from outbox.message import make_email
from outbox.queue import OutboxQueue
from outbox.transport import FakeTransport
from outbox.worker import Worker


def test_backoff_first_step():
    queue = OutboxQueue()
    queue.enqueue(make_email("x", "x@example.com", "s", "b"))
    worker = Worker(queue, FakeTransport({"x": ["transient"]}))
    print(worker.run_once(0))
    assert worker.run_once(30).sent == 1
