"""Helpers for keeping old names working while callers migrate."""

from __future__ import annotations

import warnings


def deprecated(old: str, new: str) -> None:
    """Warn the caller of ``old`` (two frames up) that ``new`` replaces it."""
    warnings.warn(f"{old} is deprecated; use {new}", DeprecationWarning, stacklevel=3)
