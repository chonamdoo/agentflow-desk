"""The package's random source. The chaos-test harness reseeds it to replay
retry storms; nothing else in retrykit may create randomness."""

import random

RNG = random.Random()


def seed(value: int) -> None:
    """Reseed the shared generator (tests and the chaos harness only)."""
    RNG.seed(value)
