"""Value types of logscan."""

from dataclasses import dataclass
from datetime import datetime


@dataclass(frozen=True, slots=True)
class Source:
    """Where a batch of lines came from."""

    host: str
    service: str


@dataclass(frozen=True, slots=True)
class LogRecord:
    """One parsed log line."""

    timestamp: datetime
    level: str
    message: str
    fields: dict[str, str]
