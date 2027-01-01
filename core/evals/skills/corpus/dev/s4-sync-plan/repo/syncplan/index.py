"""Look entries up by path."""

from __future__ import annotations

from collections.abc import Iterable, Iterator

from syncplan.model import Entry
from syncplan.paths import directories


class DuplicatePathError(ValueError):
    """The same path listed twice."""


class Index:
    def __init__(self, entries: Iterable[Entry]) -> None:
        self._by_path: dict[str, Entry] = {}
        for entry in entries:
            if entry.path in self._by_path:
                raise DuplicatePathError(f"{entry.path!r} is listed twice")
            self._by_path[entry.path] = entry

    def __contains__(self, path: str) -> bool:
        return path in self._by_path

    def __getitem__(self, path: str) -> Entry:
        return self._by_path[path]

    def __iter__(self) -> Iterator[Entry]:
        return iter(sorted(self._by_path.values(), key=lambda e: e.path))

    def __len__(self) -> int:
        return len(self._by_path)

    def paths(self) -> list[str]:
        return sorted(self._by_path)

    def directories(self) -> set[str]:
        return directories(list(self._by_path))
