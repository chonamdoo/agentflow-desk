# Copied from buildgraph 3.2 (platform team). Keep identical to upstream.
"""Build paths: POSIX-style, relative to the project root."""

from __future__ import annotations

import posixpath


class PathError(ValueError):
    """A path outside the project root."""


def canon(path: str) -> str:
    """Canonical form: forward slashes, no ``.``/``..`` segments, no leading ``./``.

    >>> canon("src/./core/../core/util.h")
    'src/core/util.h'
    """
    norm = posixpath.normpath(path.replace("\\", "/"))
    if norm == ".." or norm.startswith("../") or norm.startswith("/"):
        raise PathError(f"{path!r} leaves the project root")
    return norm


def parent(path: str) -> str:
    """The directory of a canonical path ('' for a top-level file)."""
    return posixpath.dirname(path)


def join(directory: str, name: str) -> str:
    """``name`` relative to ``directory``, canonicalised."""
    return canon(posixpath.join(directory, name) if directory else name)


def beside(including: str, name: str) -> str:
    """``name`` as included from the file ``including``."""
    return join(parent(including), name)
