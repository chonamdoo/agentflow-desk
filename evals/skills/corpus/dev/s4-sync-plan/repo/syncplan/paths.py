"""Path normalisation shared by every listing."""

from __future__ import annotations


class PathError(ValueError):
    """A path that cannot appear in a listing."""


def normalize(path: str) -> str:
    """Forward slashes, no leading ``./`` or ``/``, no empty segments.

    >>> normalize("./docs\\\\guide//intro.md")
    'docs/guide/intro.md'
    """
    parts = [p for p in path.replace("\\", "/").split("/") if p not in ("", ".")]
    if not parts:
        raise PathError(f"empty path {path!r}")
    if ".." in parts:
        raise PathError(f"path escapes the tree: {path!r}")
    return "/".join(parts)


def parents(path: str) -> list[str]:
    """Every ancestor directory of a normalised path, outermost first.

    >>> parents("a/b/c.txt")
    ['a', 'a/b']
    """
    parts = path.split("/")[:-1]
    return ["/".join(parts[: i + 1]) for i in range(len(parts))]


def directories(paths: list[str]) -> set[str]:
    """All directories implied by a set of file paths."""
    out: set[str] = set()
    for path in paths:
        out.update(parents(path))
    return out
