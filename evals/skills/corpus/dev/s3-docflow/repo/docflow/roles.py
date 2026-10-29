"""Actors and their roles."""

from __future__ import annotations

from dataclasses import dataclass

from docflow import codes
from docflow.errors import WorkflowError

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
            raise WorkflowError(codes.UNKNOWN_ROLE, f"unknown roles: {sorted(unknown)}")
        return cls(name, frozenset(roles))

    def has(self, role: str) -> bool:
        return role in self.roles
