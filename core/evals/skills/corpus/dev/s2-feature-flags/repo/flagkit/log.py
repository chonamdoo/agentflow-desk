"""Logging for flagkit modules: structured, rate-limited, routed by the host service."""

import logging

_ROOT = "flagkit"


def get_logger(name: str) -> logging.Logger:
    """Return the logger for module `name` (pass `__name__`)."""
    short = name.split(".", 1)[1] if name.startswith(_ROOT + ".") else name
    return logging.getLogger(f"{_ROOT}.{short}")
