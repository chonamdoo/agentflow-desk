"""Document storage and the persisted record format."""

from __future__ import annotations

import copy
import json
from pathlib import Path
from typing import Callable

from docflow import codes, states
from docflow.document import Document, HistoryEntry
from docflow.errors import WorkflowError

SCHEMA_VERSION = 2

# old schema version -> function turning a record of that version into the next one
MIGRATIONS: dict[int, Callable[[dict], dict]] = {}


def _migrate_v1_to_v2(record: dict) -> dict:
    """Schema 2 adds the reviewers who approved the current round."""
    return {**record, "approvals": []}


MIGRATIONS[1] = _migrate_v1_to_v2


def to_record(doc: Document) -> dict:
    return {
        "schema": SCHEMA_VERSION,
        "doc_id": doc.doc_id,
        "title": doc.title,
        "author": doc.author,
        "state": doc.state,
        "version": doc.version,
        "approvals": list(doc.approvals),
        "history": [[h.at, h.actor, h.action, h.source, h.target, h.comment] for h in doc.history],
    }


def upgrade(record: dict) -> dict:
    """``record`` migrated to SCHEMA_VERSION, one version at a time."""
    record = copy.deepcopy(record)
    version = record.get("schema")
    if not isinstance(version, int) or version > SCHEMA_VERSION:
        raise WorkflowError(codes.BAD_RECORD, f"unsupported record schema {version!r}")
    while version < SCHEMA_VERSION:
        record = MIGRATIONS[version](record)
        version = record["schema"] = version + 1
    return record


def from_record(record: dict) -> Document:
    data = upgrade(record)
    try:
        if data["state"] not in states.ALL:
            raise WorkflowError(codes.BAD_RECORD, f"unknown state {data['state']!r}")
        return Document(
            doc_id=data["doc_id"], title=data["title"], author=data["author"], state=data["state"],
            version=data["version"], history=[HistoryEntry(*h) for h in data["history"]],
            approvals=list(data["approvals"]),
        )
    except (KeyError, TypeError) as exc:
        raise WorkflowError(codes.BAD_RECORD, f"malformed record: {exc}") from None


class MemoryStore:
    def __init__(self):
        self._records: dict[str, dict] = {}

    def create(self, doc_id: str, title: str, author: str) -> Document:
        if doc_id in self._records:
            raise WorkflowError(codes.BAD_RECORD, f"document {doc_id!r} exists")
        doc = Document(doc_id, title, author)
        self.save(doc)
        return doc

    def get(self, doc_id: str) -> Document:
        if doc_id not in self._records:
            raise WorkflowError(codes.UNKNOWN_DOCUMENT, f"no document {doc_id!r}")
        return from_record(self._records[doc_id])

    def save(self, doc: Document) -> None:
        self._records[doc.doc_id] = to_record(doc)

    def ids(self) -> list[str]:
        return sorted(self._records)

    def dump(self) -> list[dict]:
        return [copy.deepcopy(self._records[i]) for i in self.ids()]

    def load(self, records: list[dict]) -> None:
        for record in records:
            doc = from_record(record)
            self._records[doc.doc_id] = to_record(doc)


def save_json(store: MemoryStore, path: Path) -> None:
    Path(path).write_text(json.dumps(store.dump(), indent=2) + "\n", encoding="utf-8")


def load_json(path: Path) -> MemoryStore:
    store = MemoryStore()
    store.load(json.loads(Path(path).read_text(encoding="utf-8")))
    return store
