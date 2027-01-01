"""Compatibility helpers for public API changes."""

from __future__ import annotations

import functools
import warnings


def deprecated(replacement: str, since: str | None = None):
    """Mark a public callable as superseded by ``replacement``.

    The callable keeps working; each call issues a DeprecationWarning that
    names the replacement.
    """

    def wrap(fn):
        @functools.wraps(fn)
        def inner(*args, **kwargs):
            note = f" (since {since})" if since else ""
            warnings.warn(f"{fn.__qualname__} is deprecated{note}; use {replacement}",
                          DeprecationWarning, stacklevel=2)
            return fn(*args, **kwargs)

        inner.__deprecated__ = replacement
        return inner

    return wrap
