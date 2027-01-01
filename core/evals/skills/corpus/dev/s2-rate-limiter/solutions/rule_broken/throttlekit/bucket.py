"""Token-bucket limiter."""

import time


class TokenBucket:
    """Allow bursts up to `capacity`, refilled at a steady rate."""

    def __init__(self, capacity, refill_per_second, clock=None):
        if not isinstance(capacity, int) or capacity < 1:
            raise ValueError("capacity must be a positive int")
        if not refill_per_second > 0:
            raise ValueError("refill_per_second must be positive")
        self.capacity = capacity
        self.rate = refill_per_second
        self.clock = clock or time.monotonic
        self.tokens = float(capacity)
        self.last = self.clock()

    def _refill(self):
        now = self.clock()
        self.tokens = min(self.capacity, self.tokens + max(0.0, now - self.last) * self.rate)
        self.last = now

    def try_acquire(self, tokens=1):
        if tokens < 1 or tokens > self.capacity:
            raise ValueError("bad token count")
        self._refill()
        if self.tokens >= tokens:
            self.tokens -= tokens
            return True
        return False

    def available(self):
        self._refill()
        return self.tokens
