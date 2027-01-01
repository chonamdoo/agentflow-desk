"""Log level names shared with the log shipper and the alerting rules."""

CANONICAL = ("DEBUG", "INFO", "WARNING", "ERROR", "CRITICAL")
_ALIASES = {
    "trace": "DEBUG",
    "dbg": "DEBUG",
    "information": "INFO",
    "warn": "WARNING",
    "err": "ERROR",
    "crit": "CRITICAL",
    "fatal": "CRITICAL",
    "panic": "CRITICAL",
}


def normalize_level(text: str) -> str | None:
    """Return the canonical level for `text` (any case, aliases included), or None."""
    lowered = text.lower()
    if lowered.upper() in CANONICAL:
        return lowered.upper()
    return _ALIASES.get(lowered)
