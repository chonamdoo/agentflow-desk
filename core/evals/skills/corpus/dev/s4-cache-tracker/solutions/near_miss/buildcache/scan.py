"""Implicit dependencies: the headers a C source (or header) includes.

Only quoted includes (``#include "x.h"``) are followed; they are resolved
like a C compiler does for quotes, relative to the directory of the file
that contains the ``#include``. Includes of files that do not exist in the
project (system or generated headers) are ignored.
"""

from __future__ import annotations

from posixpath import isabs
from collections.abc import Callable

from buildcache.buildfile import Buildfile
from buildcache.graph import DepGraph
from buildcache.paths import PathError, beside

Reader = Callable[[str], "str | None"]
SCANNED = (".c", ".h")


def includes(text: str) -> list[str]:
    """The quoted include names of a C file, in order."""
    out = []
    for raw in text.splitlines():
        line = raw.strip()
        if not line.startswith("#"):
            continue
        directive = line[1:].strip()
        if not directive.startswith("include"):
            continue
        rest = directive[len("include"):].strip()
        if rest.startswith('"') and rest.count('"') >= 2:
            end = 1
            while rest[end] != '"':
                end += 1
            out.append(rest[1:end])
    return out


def resolve(including: str, name: str) -> str | None:
    """The project path an ``#include "name"`` in file ``including`` refers to."""
    if isabs(name):
        return None
    try:
        return beside(including, name)
    except PathError:
        return None


def add_includes(graph: DepGraph, buildfile: Buildfile, read: Reader) -> list[str]:
    """Add every scanned file's existing headers as its dependencies and
    return the headers found. ``read(path)`` returns a file's text or ``None``."""
    queue = [s for s in buildfile.sources() if s.endswith(SCANNED)]
    seen = set(queue)
    headers: list[str] = []
    for path in queue:  # the queue grows while we scan
        text = read(path)
        if text is None:
            continue
        for name in includes(text):
            header = resolve(path, name)
            if header is None or read(header) is None:
                continue
            graph.add(path, [header])
            if header not in seen:
                seen.add(header)
                queue.append(header)
                headers.append(header)
    return sorted(headers)
