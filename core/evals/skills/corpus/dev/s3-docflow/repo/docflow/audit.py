"""Append-only audit log of every fired action."""

from __future__ import annotations

from dataclasses import dataclass


@dataclass(frozen=True)
class AuditRecord:
    at: str
    doc_id: str
    actor: str
    action: str
    source: str
    target: str
    version: int


class AuditLog:
    def __init__(self):
        self._records: list[AuditRecord] = []

    def record(self, record: AuditRecord) -> None:
        self._records.append(record)

    def for_document(self, doc_id: str) -> list[AuditRecord]:
        return [r for r in self._records if r.doc_id == doc_id]

    def by_actor(self, actor: str) -> list[AuditRecord]:
        return [r for r in self._records if r.actor == actor]

    def __len__(self) -> int:
        return len(self._records)
