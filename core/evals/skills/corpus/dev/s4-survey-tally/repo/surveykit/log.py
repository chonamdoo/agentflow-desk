"""User-facing warnings of surveykit (one logger, each warning once per run)."""

from __future__ import annotations

import logging

_LOGGER = logging.getLogger("surveykit")
_SEEN: set[str] = set()


def get_logger() -> logging.Logger:
    return _LOGGER


def warn_once(key: str, message: str) -> None:
    """Log ``message`` as a warning unless ``key`` was already warned about."""
    if key in _SEEN:
        return
    _SEEN.add(key)
    _LOGGER.warning(message)


def reset() -> None:
    """Forget which warnings were issued (tests, long-running callers)."""
    _SEEN.clear()
