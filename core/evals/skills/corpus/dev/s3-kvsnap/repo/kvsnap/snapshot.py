"""Immutable point-in-time views of a store and their differences."""

from __future__ import annotations

from dataclasses import dataclass, field
from types import MappingProxyType
from typing import Any, Mapping


@dataclass(frozen=True)
class Snapshot:
    """The live keys and values of a store at one moment.

    `id` numbers snapshots of one store from 1; `seq` is the store's change
    counter when the snapshot was taken.
    """

    id: int
    seq: int
    taken_at: float
    data: Mapping[str, Any] = field(default_factory=dict)

    def __post_init__(self) -> None:
        object.__setattr__(self, "data", MappingProxyType(dict(self.data)))

    def __len__(self) -> int:
        return len(self.data)

    def keys(self) -> list[str]:
        return sorted(self.data)


@dataclass(frozen=True)
class Diff:
    added: dict[str, Any]
    removed: dict[str, Any]
    changed: dict[str, tuple[Any, Any]]

    @property
    def is_empty(self) -> bool:
        return not (self.added or self.removed or self.changed)

    def lines(self) -> list[str]:
        out = [f"+ {k} = {v!r}" for k, v in sorted(self.added.items())]
        out += [f"- {k} = {v!r}" for k, v in sorted(self.removed.items())]
        out += [f"~ {k}: {a!r} -> {b!r}" for k, (a, b) in sorted(self.changed.items())]
        return out


def _mapping(side: Snapshot | Mapping[str, Any]) -> Mapping[str, Any]:
    return side.data if isinstance(side, Snapshot) else side


def diff(old: Snapshot | Mapping[str, Any], new: Snapshot | Mapping[str, Any]) -> Diff:
    """What changed from `old` to `new`."""
    a, b = _mapping(old), _mapping(new)
    added = {k: b[k] for k in b.keys() - a.keys()}
    removed = {k: a[k] for k in a.keys() - b.keys()}
    changed = {k: (a[k], b[k]) for k in a.keys() & b.keys() if a[k] != b[k]}
    return Diff(added, removed, changed)
