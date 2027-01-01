"""Floating-point tolerance used by every comparison in linal."""

from __future__ import annotations

EPS = 1e-9


def is_zero(x: float, eps: float = EPS) -> bool:
    """Whether ``x`` is zero within ``eps``."""
    return abs(x) <= eps


def close(a: float, b: float, eps: float = EPS) -> bool:
    """Whether ``a`` and ``b`` agree within ``eps`` (absolute or relative)."""
    return abs(a - b) <= eps * max(1, abs(a), abs(b))


def clean(x: float, eps: float = EPS) -> float:
    """``x`` with values within ``eps`` of zero (including -0) snapped to zero."""
    return 0 * abs(x) if is_zero(x, eps) else x
