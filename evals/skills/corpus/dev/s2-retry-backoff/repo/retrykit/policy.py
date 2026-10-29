"""Retry decisions for the platform clients."""

RETRYABLE_STATUS = frozenset({408, 425, 429, 500, 502, 503, 504})


def should_retry(status: int, attempt: int, max_attempts: int) -> bool:
    """True if a response with `status` on attempt `attempt` (0-based) may be retried."""
    return status in RETRYABLE_STATUS and attempt + 1 < max_attempts
