"""Value types of logscan."""

from dataclasses import dataclass


@dataclass(frozen=True, slots=True)
class Source:
    """Where a batch of lines came from."""

    host: str
    service: str
