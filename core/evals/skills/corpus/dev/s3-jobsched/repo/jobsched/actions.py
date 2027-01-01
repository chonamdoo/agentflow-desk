"""Named actions usable from spec files."""

from __future__ import annotations

from typing import Callable

from jobsched.errors import InvalidJobError


class ActionFailed(RuntimeError):
    """Raised by the `fail` and `flaky` actions."""


def _noop() -> None:
    return None


def _fail() -> None:
    raise ActionFailed("action failed")


def _flaky(failures: int) -> Callable[[], None]:
    calls = {"n": 0}

    def action() -> None:
        calls["n"] += 1
        if calls["n"] <= failures:
            raise ActionFailed(f"flaky failure {calls['n']}/{failures}")

    return action


def resolve(spec: str) -> Callable[[], None]:
    """`noop`, `fail` or `flaky:<n>` -> a callable."""
    if spec == "noop":
        return _noop
    if spec == "fail":
        return _fail
    if spec.startswith("flaky:"):
        count = spec.partition(":")[2]
        if not count.isdigit():
            raise InvalidJobError(f"bad flaky count in {spec!r}")
        return _flaky(int(count))
    raise InvalidJobError(f"unknown action {spec!r}")
