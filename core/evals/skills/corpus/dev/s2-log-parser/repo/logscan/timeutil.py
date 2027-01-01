"""Timestamp helpers."""

from datetime import datetime


def parse_rfc3339(text: str) -> datetime:
    """Parse an RFC 3339 timestamp with `Z` or an offset; ValueError otherwise."""
    value = datetime.fromisoformat(text[:-1] + "+00:00" if text.endswith(("Z", "z")) else text)
    if value.tzinfo is None:
        raise ValueError(f"timestamp without offset {text!r}")
    return value
