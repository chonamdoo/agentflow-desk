"""Transports send one email or raise a TransportError."""

from __future__ import annotations

from typing import Protocol

from outbox.errors import PermanentError, TransientError
from outbox.message import Email


class Transport(Protocol):
    def send(self, email: Email) -> None:
        """Send one email; raise TransientError or PermanentError on failure."""


class FakeTransport:
    """A scripted transport for tests and local runs.

    `script` maps a message_id to a list of outcomes consumed one per send
    attempt: "ok", "transient" or "permanent". A message without a script
    (or with its script used up) is sent fine.
    """

    def __init__(self, script: dict[str, list[str]] | None = None) -> None:
        self.script = {k: list(v) for k, v in (script or {}).items()}
        self.sent: list[str] = []
        self.attempts: list[str] = []

    def send(self, email: Email) -> None:
        self.attempts.append(email.message_id)
        outcomes = self.script.get(email.message_id, [])
        outcome = outcomes.pop(0) if outcomes else "ok"
        if outcome == "transient":
            raise TransientError(f"try later: {email.message_id}")
        if outcome == "permanent":
            raise PermanentError(f"rejected: {email.message_id}")
        self.sent.append(email.message_id)
