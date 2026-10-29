"""Sorting versions."""

from functools import cmp_to_key

from semkit.compare import cmp_versions


def sort_versions(versions: list[str]) -> list[str]:
    """Return the versions sorted from lowest to highest precedence."""
    return sorted(versions, key=cmp_to_key(cmp_versions))
