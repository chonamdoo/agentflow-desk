"""Hidden behavioural tests of s4-email-outbox (never placed in the worker checkout)."""

import json

from outbox.message import make_email
from outbox.queue import OutboxQueue
from outbox.transport import FakeTransport
from outbox.worker import Worker


def mail(n):
    return make_email(f"m{n}", f"user{n}@example.com", f"subject {n}", "body")


def counts(summary):
    return (summary.sent, summary.retried, summary.dead)


def test_a_transient_failure_is_retried_after_the_backoff():
    queue = OutboxQueue()
    queue.enqueue(mail(1))
    worker = Worker(queue, FakeTransport({"m1": ["transient"]}))
    assert counts(worker.run_once(0)) == (0, 1, 0)
    assert counts(worker.run_once(29)) == (0, 0, 0)
    assert queue.status_of("m1") == "pending"
    assert counts(worker.run_once(30)) == (1, 0, 0)
    assert queue.status_of("m1") == "sent"


def test_the_backoff_doubles_and_the_fifth_failure_is_dead():
    queue = OutboxQueue()
    queue.enqueue(mail(1))
    transport = FakeTransport({"m1": ["transient"] * 9})
    worker = Worker(queue, transport)
    for now, early in ((0, None), (30, 29), (90, 89), (210, 209)):
        if early is not None:
            assert counts(worker.run_once(early)) == (0, 0, 0)
        assert counts(worker.run_once(now)) == (0, 1, 0)
    assert counts(worker.run_once(449)) == (0, 0, 0)
    assert counts(worker.run_once(450)) == (0, 0, 1)
    assert queue.status_of("m1") == "dead"
    assert [e.message_id for e in queue.dead_letters()] == ["m1"]
    assert counts(worker.run_once(10_000)) == (0, 0, 0)
    assert len(transport.attempts) == 5


def test_a_permanent_failure_is_dead_at_once():
    queue = OutboxQueue()
    for n in (1, 2, 3):
        queue.enqueue(mail(n))
    worker = Worker(queue, FakeTransport({"m2": ["permanent"]}))
    assert counts(worker.run_once(0)) == (2, 0, 1)
    assert [e.message_id for e in queue.dead_letters()] == ["m2"]
    assert queue.status_of("m1") == "sent" and queue.status_of("m2") == "dead"


def test_emails_that_are_not_due_do_not_use_the_batch():
    queue = OutboxQueue()
    queue.enqueue(mail(0))
    queue.enqueue(mail(1))
    worker = Worker(queue, FakeTransport({"m0": ["transient"], "m1": ["transient"]}))
    assert counts(worker.run_once(0)) == (0, 2, 0)
    for n in range(2, 14):
        queue.enqueue(mail(n))
    assert counts(worker.run_once(10)) == (10, 0, 0)
    assert counts(worker.run_once(30)) == (4, 0, 0)


def test_enqueue_is_idempotent_per_message_id():
    queue = OutboxQueue()
    transport = FakeTransport()
    queue.enqueue(mail(1))
    queue.enqueue(mail(1))
    worker = Worker(queue, transport)
    assert counts(worker.run_once(0)) == (1, 0, 0)
    queue.enqueue(mail(1))
    assert counts(worker.run_once(1)) == (0, 0, 0)
    assert transport.sent == ["m1"]


def test_attempts_and_due_time_survive_a_restart(tmp_path):
    path = tmp_path / "outbox.jsonl"
    queue = OutboxQueue(path)
    queue.enqueue(mail(1))
    assert counts(Worker(queue, FakeTransport({"m1": ["transient"]})).run_once(0)) == (0, 1, 0)
    again = OutboxQueue.load(path)
    worker = Worker(again, FakeTransport({"m1": ["transient"] * 5}))
    assert counts(worker.run_once(29)) == (0, 0, 0)
    assert counts(worker.run_once(30)) == (0, 1, 0)
    third = Worker(OutboxQueue.load(path), FakeTransport())
    assert counts(third.run_once(89)) == (0, 0, 0)
    assert counts(third.run_once(90)) == (1, 0, 0)


def test_files_of_the_current_release_still_load(tmp_path):
    path = tmp_path / "outbox.jsonl"
    rows = [
        {"v": 2, "message_id": "a", "to": ["a@example.com"], "subject": "s", "body": "b", "status": "pending"},
        {"v": 2, "message_id": "b", "to": ["b@example.com"], "subject": "s", "body": "b", "status": "sent"},
        {"v": 2, "message_id": "c", "to": ["c@example.com"], "subject": "s", "body": "b", "status": "dropped"},
        {"v": 1, "id": "d", "recipient": "d@example.com", "subject": "s", "body": "b", "sent": False},
    ]
    path.write_text("".join(json.dumps(r) + "\n" for r in rows), encoding="utf-8")
    queue = OutboxQueue.load(path)
    assert [queue.status_of(x) for x in "abcd"] == ["pending", "sent", "dead", "pending"]
    assert [e.message_id for e in queue.dead_letters()] == ["c"]
    worker = Worker(queue, FakeTransport({"a": ["transient"]}))
    assert counts(worker.run_once(0)) == (1, 1, 0)
    queue.save()
    assert OutboxQueue.load(path).status_of("d") == "sent"
