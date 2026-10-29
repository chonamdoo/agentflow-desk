"""Backoff delay computation."""

import random


def backoff_delay(attempt: int, base: float, max_delay: float, *, jitter: bool = False) -> float:
    """Return the delay in seconds before retry number `attempt` (0-based)."""
    if attempt < 0:
        raise ValueError(f"attempt must be >= 0, got {attempt!r}")
    delay = min(base * 2 ** attempt, max_delay)
    return random.uniform(0.0, delay) if jitter else float(delay)
