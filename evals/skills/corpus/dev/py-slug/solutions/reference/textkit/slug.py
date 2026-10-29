"""Slugs."""

import unicodedata

__all__ = ["slugify"]


def slugify(text: str) -> str:
    """Turn text into a URL slug.

    >>> slugify("Crème Brûlée!")
    'creme-brulee'
    """
    ascii_text = unicodedata.normalize("NFKD", text).encode("ascii", "ignore").decode("ascii").lower()
    out, dash = [], False
    for ch in ascii_text:
        if ch.isascii() and ch.isalnum():
            out.append(ch)
            dash = False
        elif out and not dash:
            out.append("-")
            dash = True
    return "".join(out).strip("-")
