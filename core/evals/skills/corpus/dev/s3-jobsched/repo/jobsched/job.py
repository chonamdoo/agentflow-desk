"""Job definitions."""

from __future__ import annotations

from dataclasses import dataclass
from typing import Callable

from jobsched.constants import DEFAULT_PRIORITY, DEFAULT_RETRIES, NAME_CHARS
from jobsched.errors import InvalidJobError

Action = Callable[[], None]


def _noop() -> None:
    return None


@dataclass(frozen=True)
class Job:
    """One unit of work. `deps` are the names of jobs that must succeed first."""

    name: str
    action: Action = _noop
    deps: tuple[str, ...] = ()
    priority: int = DEFAULT_PRIORITY
    retries: int = DEFAULT_RETRIES

    def __post_init__(self) -> None:
        if not self.name or any(ch not in NAME_CHARS for ch in self.name):
            raise InvalidJobError(f"bad job name: {self.name!r}")
        if not isinstance(self.deps, tuple):
            object.__setattr__(self, "deps", tuple(self.deps))
        if self.name in self.deps:
            raise InvalidJobError(f"job {self.name!r} depends on itself")
        if len(set(self.deps)) != len(self.deps):
            raise InvalidJobError(f"job {self.name!r} lists a dependency twice")
        if self.retries < 0:
            raise InvalidJobError(f"job {self.name!r}: retries must be >= 0")

    @property
    def sort_key(self) -> tuple[int, str]:
        """Higher priority first, then by name."""
        return (-self.priority, self.name)
