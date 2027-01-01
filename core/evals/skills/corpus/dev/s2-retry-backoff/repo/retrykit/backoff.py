"""Backoff delay computation."""


def exponential(attempt, base):
    """Delay before retry number `attempt` (0-based): base * 2 ** attempt."""
    return base * 2 ** attempt
