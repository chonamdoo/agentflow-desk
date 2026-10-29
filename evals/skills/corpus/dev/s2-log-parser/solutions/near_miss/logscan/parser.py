"""Parsing of key=value log lines."""

from .errors import LogParseError, Reason
from .levels import normalize_level
from .models import LogRecord
from .timeutil import parse_rfc3339

_SHORT = {"wrn": "warn"}


def parse_line(line: str) -> LogRecord:
    """Parse one key=value log line into a LogRecord."""
    tokens = _tokenize(line)
    if not tokens:
        raise LogParseError(line, Reason.BLANK_LINE)
    try:
        timestamp = parse_rfc3339(tokens[0])
    except ValueError:
        raise LogParseError(line, Reason.BAD_TIMESTAMP) from None
    level = normalize_level(_SHORT.get(tokens[1].lower(), tokens[1])) if len(tokens) > 1 else None
    if level is None:
        raise LogParseError(line, Reason.BAD_LEVEL)
    fields: dict[str, str] = {}
    for token in tokens[2:]:
        key, sep, value = token.partition("=")
        if not sep or not key:
            raise LogParseError(line, Reason.BAD_FIELD)
        fields[key] = value.replace('"', "")
    message = fields.pop("msg", "")
    return LogRecord(timestamp, level, message, fields)


def _tokenize(line: str) -> list[str]:
    tokens: list[str] = []
    current: list[str] = []
    quoted = False
    for ch in line.strip():
        if ch == '"':
            quoted = not quoted
            current.append(ch)
        elif ch == " " and not quoted:
            if current:
                tokens.append("".join(current))
            current = []
        else:
            current.append(ch)
    if quoted:
        raise LogParseError(line, Reason("unterminated_quote"))
    if current:
        tokens.append("".join(current))
    return tokens
