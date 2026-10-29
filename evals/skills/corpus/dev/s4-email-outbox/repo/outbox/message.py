"""The email value."""

from __future__ import annotations

from dataclasses import dataclass

from outbox.errors import InvalidEmailError
from outbox.settings import MAX_RECIPIENTS, MAX_SUBJECT_LENGTH


@dataclass(frozen=True)
class Email:
    """One email to send. `message_id` identifies it across retries."""

    message_id: str
    to: tuple[str, ...]
    subject: str
    body: str


def _valid_address(address: str) -> bool:
    local, sep, domain = address.partition("@")
    return bool(local) and sep == "@" and "." in domain and " " not in address


def validate(email: Email) -> Email:
    """Return the email if it can be queued, else raise InvalidEmailError."""
    if not email.message_id:
        raise InvalidEmailError("message_id is empty")
    if not email.to:
        raise InvalidEmailError("no recipients")
    if len(email.to) > MAX_RECIPIENTS:
        raise InvalidEmailError(f"more than {MAX_RECIPIENTS} recipients")
    bad = [a for a in email.to if not _valid_address(a)]
    if bad:
        raise InvalidEmailError(f"bad address {bad[0]!r}")
    if len(email.subject) > MAX_SUBJECT_LENGTH:
        raise InvalidEmailError("subject too long")
    return email


def make_email(message_id: str, to, subject: str, body: str) -> Email:
    """Build and validate an email; `to` may be one address or several."""
    recipients = (to,) if isinstance(to, str) else tuple(to)
    return validate(Email(message_id=message_id, to=recipients, subject=subject, body=body))
