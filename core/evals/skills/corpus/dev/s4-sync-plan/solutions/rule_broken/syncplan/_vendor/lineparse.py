# Vendored from lister-tools 2.1.4 (src/lister_tools/lineparse.py), MIT.
# Shared byte-for-byte with the lister agent; update only by re-vendoring.
"""Split record text into lines and lines into whitespace-separated fields."""

from __future__ import annotations

COMMENT = "#"


def split_lines(text: str) -> list[tuple[int, str]]:
    """``(line number, line)`` for every non-blank, non-comment line."""
    out = []
    for number, line in enumerate(text.splitlines(), 1):
        stripped = line.lstrip(" \t")
        if not stripped or stripped.startswith(COMMENT):
            continue
        out.append((number, line))
    return out


def fields(line: str, count: int) -> list[str] | None:
    """Split ``line`` into ``count`` fields on runs of spaces or tabs; the
    last field keeps the rest of the line verbatim. ``None`` if there are
    fewer fields."""
    parts: list[str] = []
    rest = line.lstrip(" \t")
    while len(parts) < count - 1:
        cut = 0
        while cut < len(rest) and rest[cut] not in " \t":
            cut += 1
        if cut == len(rest):
            return None
        parts.append(rest[:cut])
        rest = rest[cut:].lstrip(" \t")
    if not rest:
        return None
    parts.append(rest)
    return parts
