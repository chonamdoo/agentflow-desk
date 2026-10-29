"""Errors raised by logscan."""

import enum


class Reason(enum.Enum):
    """Why a line could not be parsed. The values are stable metric labels."""

    BLANK_LINE = "blank_line"
    BAD_TIMESTAMP = "bad_timestamp"
    BAD_LEVEL = "bad_level"
    BAD_FIELD = "bad_field"
    UNTERMINATED_QUOTE = "unterminated_quote"


class LogParseError(ValueError):
    """A line that is not valid key=value log format."""

    def __init__(self, line: str, reason: Reason) -> None:
        super().__init__(f"{reason.value}: {line!r}")
        self.line = line
        self.reason = reason
