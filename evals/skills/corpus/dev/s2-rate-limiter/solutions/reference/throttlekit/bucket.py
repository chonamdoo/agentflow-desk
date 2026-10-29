"""Token-bucket limiter."""

from collections.abc import Callable

from . import clock as _clock
from . import metrics


class TokenBucket:
    """Allow bursts up to `capacity`, refilled at a steady rate."""

    __slots__ = ("capacity", "refill_per_second", "_clock", "_tokens", "_last")

    def __init__(self, capacity: int, refill_per_second: float, clock: Callable[[], float] | None = None) -> None:
        if not isinstance(capacity, int) or capacity < 1:
            raise ValueError(f"capacity must be >= 1, got {capacity!r}")
        if not refill_per_second > 0:
            raise ValueError(f"refill_per_second must be > 0, got {refill_per_second!r}")
        self.capacity = capacity
        self.refill_per_second = refill_per_second
        self._clock = clock
        self._tokens = float(capacity)
        self._last = self._now()

    def __repr__(self) -> str:
        return f"TokenBucket(capacity={self.capacity!r}, refill_per_second={self.refill_per_second!r})"

    def try_acquire(self, tokens: int = 1) -> bool:
        """Take `tokens`; True if they were available."""
        if tokens < 1 or tokens > self.capacity:
            raise ValueError(f"tokens must be in 1..{self.capacity}, got {tokens!r}")
        self._refill(self._now())
        if self._tokens >= tokens:
            self._tokens -= tokens
            metrics.incr("throttle.token-bucket.allowed")
            return True
        metrics.incr("throttle.token-bucket.denied")
        return False

    def available(self) -> float:
        """Return the current number of tokens."""
        self._refill(self._now())
        return self._tokens

    def _now(self) -> float:
        return self._clock() if self._clock is not None else _clock.now()

    def _refill(self, t: float) -> None:
        elapsed = max(0.0, t - self._last)
        self._tokens = min(float(self.capacity), self._tokens + elapsed * self.refill_per_second)
        self._last = t
