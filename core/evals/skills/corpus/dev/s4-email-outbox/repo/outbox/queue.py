"""The outbox queue: entries in enqueue order, persisted to a JSON lines file."""

from __future__ import annotations

from pathlib import Path

from outbox import store
from outbox.message import Email, validate

PENDING = "pending"
SENT = "sent"
DROPPED = "dropped"


class OutboxQueue:
    """Emails in enqueue order with a status each."""

    def __init__(self, path: Path | None = None) -> None:
        self.path = path
        self._entries: list[dict] = []

    @classmethod
    def load(cls, path: Path) -> "OutboxQueue":
        queue = cls(path)
        queue._entries = store.load_records(path)
        return queue

    def save(self) -> None:
        if self.path is not None:
            store.dump_records(self.path, self._entries)

    def enqueue(self, email: Email) -> None:
        validate(email)
        self._entries.append({
            "v": store.SCHEMA_VERSION,
            "message_id": email.message_id,
            "to": list(email.to),
            "subject": email.subject,
            "body": email.body,
            "status": PENDING,
        })
        self.save()

    def pending(self) -> list[Email]:
        """Pending emails, oldest first."""
        return [_email(e) for e in self._entries if e["status"] == PENDING]

    def mark(self, message_id: str, status: str) -> None:
        for entry in self._entries:
            if entry["message_id"] == message_id and entry["status"] == PENDING:
                entry["status"] = status
                self.save()
                return
        raise KeyError(message_id)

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
