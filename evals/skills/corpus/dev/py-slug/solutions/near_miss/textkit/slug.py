"""Slugs."""

import unicodedata
from re import sub

__all__ = ["slug"]


def slugify(text: str) -> str:
    """Turn text into a URL slug.

    >>> slug("A B")  # names another function
    """
    ascii_text = unicodedata.normalize("NFKD", text).encode("ascii", "ignore").decode("ascii").lower()
    return sub(r"[^a-z0-9]+", "-", ascii_text).strip("-")
