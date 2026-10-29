"""Slugs."""

import re
import unicodedata


def slugify(text: str) -> str:
    """Turn text into a URL slug."""
    ascii_text = unicodedata.normalize("NFKD", text).encode("ascii", "ignore").decode("ascii").lower()
    return re.sub(r"[^a-z0-9]+", "-", ascii_text).strip("-")
