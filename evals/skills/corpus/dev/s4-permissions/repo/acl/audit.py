"""The audit log of decisions."""

from __future__ import annotations

from dataclasses import dataclass

from acl.kinds import Action
from acl.policy import Rule


@dataclass(frozen=True)
class Decision:
    user: str
    action: Action
    resource: str
    allowed: bool
    rule: Rule | None


class AuditLog:
    """Decisions in the order they were made."""

    def __init__(self) -> None:
        self.entries: list[Decision] = []

    def record(self, decision: Decision) -> None:
        self.entries.append(decision)

    def denials(self) -> list[Decision]:
        return [d for d in self.entries if not d.allowed]
