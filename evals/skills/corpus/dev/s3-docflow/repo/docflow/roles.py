"""Actors and their roles."""

from __future__ import annotations

from dataclasses import dataclass

AUTHOR = "author"
REVIEWER = "reviewer"
EDITOR = "editor"

ALL = (AUTHOR, REVIEWER, EDITOR)


@dataclass(frozen=True)
class Actor:
    name: str
    roles: frozenset[str] = frozenset()

    @classmethod
    def of(cls, name: str, *roles: str) -> "Actor":
        unknown = set(roles) - set(ALL)
        if unknown:
            raise ValueError(f"unknown roles: {sorted(unknown)}")
        return cls(name, frozenset(roles))

    def has(self, role: str) -> bool:
        return role in self.roles
