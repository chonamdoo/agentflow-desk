"""In-process decision counters, scraped by the gateway's /metrics endpoint."""

from collections import Counter

COUNTERS: Counter[str] = Counter()


def incr(name: str, value: int = 1) -> None:
    """Add `value` to the counter `name` (`throttle.<algorithm>.<event>`)."""
    COUNTERS[name] += value


def reset() -> None:
    """Forget every counter (tests only)."""
    COUNTERS.clear()
