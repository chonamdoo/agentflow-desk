"""Time source; tests pass a fixed clock."""

from __future__ import annotations

from datetime import datetime, timezone


class SystemClock:
    def now(self) -> str:
        return datetime.now(timezone.utc).replace(microsecond=0).isoformat()


class FixedClock:
    """Returns ``start``, then one second later on every call."""

    def __init__(self, start: str = "2026-01-01T00:00:00+00:00"):
        self._t = datetime.fromisoformat(start)

    def now(self) -> str:
        from datetime import timedelta
        value = self._t.isoformat()
        self._t += timedelta(seconds=1)
        return value
