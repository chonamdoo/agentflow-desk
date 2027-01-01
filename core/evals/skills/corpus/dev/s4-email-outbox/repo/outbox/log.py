"""Structured events. `event(name, **fields)` records one event and writes
it to stderr as a single line; tests read `recorded()`."""

from __future__ import annotations

import json
import sys

_EVENTS: list[dict] = []


def event(name: str, **fields) -> None:
    """Record one event."""
    record = {"event": name, **fields}
    _EVENTS.append(record)
    sys.stderr.write(json.dumps(record, sort_keys=True) + "\n")


def recorded() -> list[dict]:
    """Every event recorded so far, oldest first."""
    return list(_EVENTS)


def clear() -> None:
    _EVENTS.clear()
