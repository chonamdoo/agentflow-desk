"""Documents and their history."""

from __future__ import annotations

from dataclasses import dataclass, field

from docflow import states


@dataclass(frozen=True)
class HistoryEntry:
    at: str
    actor: str
    action: str
    source: str
    target: str
    comment: str | None = None


@dataclass
class Document:
    doc_id: str
    title: str
    author: str
    state: str = states.INITIAL
    version: int = 1
    history: list[HistoryEntry] = field(default_factory=list)
    approvals: list[str] = field(default_factory=list)

    def last(self) -> HistoryEntry | None:
        return self.history[-1] if self.history else None
