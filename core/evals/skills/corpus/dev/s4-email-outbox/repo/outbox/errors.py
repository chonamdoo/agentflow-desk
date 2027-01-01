"""Errors of outbox."""


class OutboxError(ValueError):
    """Base error of outbox."""


class InvalidEmailError(OutboxError):
    """An email that cannot be queued."""


class CorruptStoreError(OutboxError):
    """A queue file that cannot be read."""


class TransportError(Exception):
    """Base of errors a transport raises while sending."""


class TransientError(TransportError):
    """The send may succeed if tried again later (timeouts, 4xx greylisting)."""


class PermanentError(TransportError):
    """The send will never succeed (unknown mailbox, rejected content)."""
