"""Stable user bucketing shared with the JavaScript and Go SDKs (same output)."""

import hashlib


def bucket(flag_key: str, user_id: str) -> int:
    """Return the user's bucket 0..99 for this flag, identical in every SDK."""
    digest = hashlib.sha256(f"{flag_key}:{user_id}".encode("utf-8")).digest()
    return int.from_bytes(digest[:8], "big") % 100
