"""Resource patterns."""

from __future__ import annotations

from acl.errors import PolicyError

SEPARATOR = "/"
ONE = "*"
REST = "**"


def split(path: str) -> list[str]:
    """The segments of a resource path or pattern."""
    return [s for s in path.strip(SEPARATOR).split(SEPARATOR) if s]


def validate(pattern: str) -> str:
    """Return the pattern if it is well formed."""
    segments = split(pattern)
    if not segments:
        raise PolicyError(f"ACL-201: empty pattern {pattern!r}")
    if REST in segments[:-1]:
        raise PolicyError(f"ACL-202: {REST} only as the last segment: {pattern!r}")
    return pattern


def matches(pattern: str, resource: str) -> bool:
    """Whether a resource path matches a pattern."""
    want = split(pattern)
    have = split(resource)
    for index, segment in enumerate(want):
        if segment == REST:
            return True
        if index >= len(have):
            return False
        if segment != ONE and segment != have[index]:
            return False
    return len(want) == len(have)
