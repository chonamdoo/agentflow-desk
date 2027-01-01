"""Decide whether two entries hold the same content."""

from __future__ import annotations

from syncplan.model import Entry


def digest_key(digest: str) -> str:
    """The canonical form of a digest for comparisons (listers disagree on case)."""
    return digest.strip().lower()


def same_content(a: Entry, b: Entry) -> bool:
    """Same bytes: equal size and equal digest."""
    return a.size == b.size and digest_key(a.digest) == digest_key(b.digest)


def is_newer(a: Entry, b: Entry, slack: int = 2) -> bool:
    """``a`` was modified after ``b``, allowing ``slack`` seconds of clock skew."""
    return a.mtime > b.mtime + slack
