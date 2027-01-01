"""Parse listing text into entries."""

from __future__ import annotations

from syncplan._vendor.crlf import strip_cr
from syncplan._vendor.lineparse import fields, split_lines
from syncplan.model import Entry
from syncplan.paths import PathError, normalize

HEX = set("0123456789abcdef")


class ListingError(ValueError):
    """A listing line that cannot be parsed."""


def _number(text: str, what: str, number: int) -> int:
    if not text.isdigit():
        raise ListingError(f"line {number}: {what} must be a non-negative integer, got {text!r}")
    return int(text)


def parse_line(number: int, line: str) -> Entry:
    parts = fields(line, 4)
    if parts is None:
        raise ListingError(f"line {number}: expected '<size> <mtime> <sha1> <path>'")
    size_text, mtime_text, digest, raw_path = parts
    if len(digest) != 40 or not set(digest.lower()) <= HEX:
        raise ListingError(f"line {number}: not a sha1 digest: {digest!r}")
    try:
        path = normalize(raw_path)
    except PathError as exc:
        raise ListingError(f"line {number}: {exc}") from None
    return Entry(path, _number(size_text, "size", number), _number(mtime_text, "mtime", number), digest)


def parse_listing(text: str) -> list[Entry]:
    """Entries of a listing, in file order."""
    return [parse_line(number, strip_cr(line)) for number, line in split_lines(text)]
