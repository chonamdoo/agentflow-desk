"""The scheduler's event log."""

from __future__ import annotations

from dataclasses import dataclass
from typing import Iterator

# Every kind the scheduler emits. Consumers (dashboards, the CLI) switch on these.
EVENT_KINDS = (
    "run.started",
    "job.started",
    "job.retry",
    "job.ok",
    "job.failed",
    "job.skipped",
    "run.finished",
)


@dataclass(frozen=True)
class Event:
    kind: str
    job: str | None
    fields: tuple[tuple[str, object], ...]


class EventLog:
    """Append-only list of events of one run."""

    def __init__(self) -> None:
        self._events: list[Event] = []

    def emit(self, kind: str, job: str | None = None, **fields: object) -> None:
        self._events.append(Event(kind, job, tuple(sorted(fields.items()))))

    def __iter__(self) -> Iterator[Event]:
        return iter(self._events)

    def __len__(self) -> int:
        return len(self._events)

    def kinds(self) -> list[str]:
        return [e.kind for e in self._events]

    def for_job(self, name: str) -> list[Event]:
        return [e for e in self._events if e.job == name]
