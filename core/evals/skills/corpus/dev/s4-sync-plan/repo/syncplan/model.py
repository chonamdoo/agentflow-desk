"""Listing entries and plan actions."""

from __future__ import annotations

from dataclasses import dataclass

#: Action kinds, in the order a plan lists them.
KINDS = ("mkdir", "move", "copy", "update", "delete")


@dataclass(frozen=True)
class Entry:
    """One file of a listing. ``path`` is normalised (see ``paths.normalize``)."""

    path: str
    size: int
    mtime: int
    digest: str


@dataclass(frozen=True)
class Action:
    """One step of a plan. ``source`` is the old path of a ``move``."""

    kind: str
    path: str
    source: str | None = None

    def __post_init__(self) -> None:
        if self.kind not in KINDS:
            raise ValueError(f"unknown action kind {self.kind!r}")
        if (self.kind == "move") != (self.source is not None):
            raise ValueError("only a move has a source")

    def sort_key(self) -> tuple[int, str]:
        return (KINDS.index(self.kind), self.path)
