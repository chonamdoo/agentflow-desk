"""Requirements: a package name plus an optional specifier."""

from __future__ import annotations

from dataclasses import dataclass

from depgraph.errors import InvalidRequirementError
from depgraph.spec import Spec

NAME_CHARS = set("abcdefghijklmnopqrstuvwxyz0123456789-")


def normalise(name: str) -> str:
    return name.strip().lower().replace("_", "-")


@dataclass(frozen=True)
class Requirement:
    name: str
    spec: Spec

    @classmethod
    def parse(cls, text: str) -> "Requirement":
        stripped = text.strip()
        cut = len(stripped)
        for i, ch in enumerate(stripped):
            if ch in "<>=!~,":
                cut = i
                break
        name = normalise(stripped[:cut])
        if not name or not set(name) <= NAME_CHARS:
            raise InvalidRequirementError(f"bad requirement {text!r}")
        return cls(name, Spec.parse(stripped[cut:]))

    def __str__(self) -> str:
        return f"{self.name}{self.spec}"
