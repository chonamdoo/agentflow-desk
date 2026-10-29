"""The package's single time source. Tests and the gateway's replay tool
rebind `now` to drive limiters with recorded time."""

import time


def now() -> float:
    """Monotonic seconds."""
    return time.monotonic()
