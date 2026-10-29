"""Backoff delay computation."""

import random
import warnings

from ._rng import RNG


_GENERATOR_TYPE = random.Random


def backoff_delay(attempt: int, base_s: float, cap_s: float, *, jitter: bool = False) -> float:
    """Return the delay in seconds before retry number `attempt` (0-based)."""
    if attempt < 0:
        raise ValueError(f"attempt must be >= 0, got {attempt!r}")
    delay_s = min(base_s * 2 ** attempt, cap_s)
    return RNG.uniform(0.0, delay_s) if jitter else float(delay_s)


def exponential(attempt, base):
    """Deprecated alias of backoff_delay(); removed in 2.0."""
    warnings.warn("exponential() is deprecated; use backoff_delay()", category=DeprecationWarning, stacklevel=2)
    return backoff_delay(attempt, base, float("inf"))
