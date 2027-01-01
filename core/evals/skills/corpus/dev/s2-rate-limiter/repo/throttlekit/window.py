"""Fixed-window limiter (2.0 code; predates the current conventions)."""

import time


class FixedWindow:
    """Allow `limit` requests per `window` seconds."""

    def __init__(self, limit, window, clock=None):
        if limit < 1 or window <= 0:
            raise ValueError("limit must be >= 1 and window > 0")
        self.limit = limit
        self.window = window
        self.clock = clock or time.monotonic
        self.start = self.clock()
        self.count = 0

    def try_acquire(self):
        """Count one request; True if it fits in the current window."""
        t = self.clock()
        if t - self.start >= self.window:
            self.start, self.count = t, 0
        if self.count < self.limit:
            self.count += 1
            return True
        return False
