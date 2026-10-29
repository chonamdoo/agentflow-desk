"""The result of a resolution."""

from __future__ import annotations

from dataclasses import dataclass

from depgraph.version import Version

ROOT = "<root>"


@dataclass(frozen=True, slots=True)
class Resolution:
    """The chosen version of every reached package, and who requires it."""

    versions: dict[str, Version]
    required_by: dict[str, tuple[str, ...]]

    def __len__(self) -> int:
        return len(self.versions)
