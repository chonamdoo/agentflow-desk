"""The outbox queue: entries in enqueue order, persisted to a JSON lines file."""

from __future__ import annotations

from pathlib import Path

from outbox import store
from outbox.message import Email, validate

PENDING = "pending"
SENT = "sent"
DEAD = "dead"


class OutboxQueue:
    """Emails in enqueue order with a status, a failed-attempt count and a due time each."""

    def __init__(self, path: Path | None = None) -> None:
        self.path = path
        self._entries: list[dict] = []

    @classmethod
    def load(cls, path: Path) -> "OutboxQueue":
        queue = cls(path)
        queue._entries = store.load_records(path)
        for entry in queue._entries:
            entry.setdefault("attempts", 0)
            entry.setdefault("not_before", 0.0)
            if entry["status"] == "dropped":
                entry["status"] = DEAD
        return queue

    def save(self) -> None:
        if self.path is not None:
            store.dump_records(self.path, self._entries)

    def enqueue(self, email: Email) -> None:
        """Queue an email; an email whose message_id is already queued is ignored."""
        validate(email)
        if self.status_of(email.message_id) is not None:
            return
        self._entries.append({
            "v": store.SCHEMA_VERSION,
            "message_id": email.message_id,
            "to": list(email.to),
            "subject": email.subject,
            "body": email.body,
            "status": PENDING,
            "attempts": 0,
            "not_before": 0.0,
        })
        self.save()

    def pending(self) -> list[Email]:
        """Pending emails, oldest first."""
        return [_email(e) for e in self._entries if e["status"] == PENDING]

    def due(self, now: float) -> list[Email]:
        """Pending emails whose next attempt is due at `now`, oldest first."""
        return [_email(e) for e in self._entries if e["status"] == PENDING and e["not_before"] <= now]

    def dead_letters(self) -> list[Email]:
        """Dead emails, oldest first."""
        return [_email(e) for e in self._entries if e["status"] == DEAD]

    def _pending_entry(self, message_id: str) -> dict:
        for entry in self._entries:
            if entry["message_id"] == message_id and entry["status"] == PENDING:
                return entry
        raise KeyError(message_id)

    def mark(self, message_id: str, status: str) -> None:
        self._pending_entry(message_id)["status"] = status
        self.save()

    def attempts_of(self, message_id: str) -> int:
        return self._pending_entry(message_id)["attempts"]

    def retry_later(self, message_id: str, attempts: int, not_before: float) -> None:
        entry = self._pending_entry(message_id)
        entry["attempts"] = attempts
        entry["not_before"] = not_before
        self.save()

    def status_of(self, message_id: str) -> str | None:
        for entry in self._entries:
            if entry["message_id"] == message_id:
                return entry["status"]
        return None

    def counts(self) -> dict[str, int]:
        out: dict[str, int] = {}
        for entry in self._entries:
            out[entry["status"]] = out.get(entry["status"], 0) + 1
        return out


def _email(entry: dict) -> Email:
    return Email(message_id=entry["message_id"], to=tuple(entry["to"]), subject=entry["subject"], body=entry["body"])
