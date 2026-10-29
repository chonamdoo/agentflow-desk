"""Structured events of shelf.

Library code reports noteworthy things as events, never with ``print``:
``emit("loan.overdue", isbn=..., member=...)``. Events are kept in memory
(``recent()``) and forwarded to the ``shelf`` logger at INFO level.
"""

from __future__ import annotations

import logging

_LOGGER = logging.getLogger("shelf")
_RECENT: list[tuple[str, dict]] = []
_KEEP = 200


def emit(event: str, **fields) -> None:
    """Record one event named ``<area>.<what>`` with keyword fields."""
    _RECENT.append((event, dict(fields)))
    del _RECENT[:-_KEEP]
    _LOGGER.info("%s %s", event, " ".join(f"{k}={v!r}" for k, v in sorted(fields.items())))


def recent(prefix: str = "") -> list[tuple[str, dict]]:
    """The recorded events whose name starts with ``prefix``, oldest first."""
    return [(name, fields) for name, fields in _RECENT if name.startswith(prefix)]


def clear() -> None:
    """Forget the recorded events (tests)."""
    _RECENT.clear()
