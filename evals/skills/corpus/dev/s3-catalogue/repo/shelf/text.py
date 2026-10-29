"""Text normalisation used for matching."""

from __future__ import annotations

import unicodedata


def fold(text: str) -> str:
    """Case-fold and strip accents: ``"Brontë"`` -> ``"bronte"``."""
    decomposed = unicodedata.normalize("NFKD", text)
    return "".join(ch for ch in decomposed if not unicodedata.combining(ch)).casefold()


def words(text: str) -> list[str]:
    """The folded alphanumeric words of ``text``."""
    out, current = [], []
    for ch in fold(text):
        if ch.isalnum():
            current.append(ch)
        elif current:
            out.append("".join(current))
            current = []
    if current:
        out.append("".join(current))
    return out


def contains(haystack: str, needle: str) -> bool:
    """Whether folded ``needle`` occurs in folded ``haystack``."""
    return fold(needle) in fold(haystack)
