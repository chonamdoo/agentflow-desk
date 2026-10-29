"""Content digests."""

from __future__ import annotations

import hashlib

ALGORITHM = "sha256"


def digest(data: bytes) -> str:
    """``sha256:<hex>`` of ``data``."""
    return f"{ALGORITHM}:{hashlib.sha256(data).hexdigest()}"


def digest_text(text: str) -> str:
    return digest(text.encode("utf-8"))
