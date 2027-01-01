"""Fixture-error plumbing shared by the #149 guards (not a test file)."""

from __future__ import annotations

import contextlib
from collections.abc import Iterator


class FixtureBroken(Exception):
    """The scenario did not reach its precondition (not an AssertionError)."""


@contextlib.contextmanager
def fixture_step(what: str) -> Iterator[None]:
    """Run one preparation step; an AssertionError raised inside becomes `FixtureBroken`."""
    try:
        yield
    except AssertionError as error:
        raise FixtureBroken(f"{what}: {error}") from error
