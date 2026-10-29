"""Conversion between units of the same dimension."""

from unitconv.table import ALIASES, FACTORS


def _lookup(unit: str) -> tuple[str, float]:
    symbol = ALIASES.get(unit, unit)
    for dimension, factors in FACTORS.items():
        if symbol in factors:
            return dimension, factors[symbol]
    raise ValueError(f"unknown unit: {unit!r}")


def convert(value: float, from_unit: str, to_unit: str) -> float:
    """Convert `value` from `from_unit` to `to_unit` (same dimension only)."""
    src_dim, src = _lookup(from_unit)
    dst_dim, dst = _lookup(to_unit)
    if src_dim != dst_dim:
        raise ValueError(f"cannot convert {src_dim} to {dst_dim}")
    return value * src / dst
