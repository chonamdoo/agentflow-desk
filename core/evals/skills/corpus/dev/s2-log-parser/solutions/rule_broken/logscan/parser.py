"""Parsing of key=value log lines."""

from datetime import datetime
from typing import NamedTuple

_LEVELS = {"debug": "DEBUG", "trace": "DEBUG", "info": "INFO", "information": "INFO", "warn": "WARNING",
           "warning": "WARNING", "err": "ERROR", "error": "ERROR", "crit": "CRITICAL", "critical": "CRITICAL",
           "fatal": "CRITICAL", "panic": "CRITICAL", "dbg": "DEBUG"}


class LogRecord(NamedTuple):
    timestamp: datetime
    level: str
    message: str
    fields: dict


def parse_line(line):
    text = line.strip()
    if not text:
        raise ValueError("blank line")
    tokens, cur, quoted = [], "", False
    for ch in text:
        if ch == '"':
            quoted = not quoted
        elif ch == " " and not quoted:
            if cur:
                tokens.append(cur)
            cur = ""
        else:
            cur += ch
    if quoted:
        raise ValueError("unterminated quote")
    if cur:
        tokens.append(cur)
    ts = tokens[0]
    try:
        timestamp = datetime.fromisoformat(ts[:-1] + "+00:00" if ts.endswith("Z") else ts)
    except ValueError:
        raise ValueError(f"bad timestamp {ts!r}") from None
    if timestamp.tzinfo is None:
        raise ValueError("timestamp without offset")
    if len(tokens) < 2 or tokens[1].lower() not in _LEVELS:
        raise ValueError("bad level")
    fields = {}
    for tok in tokens[2:]:
        key, sep, value = tok.partition("=")
        if not sep or not key:
            raise ValueError(f"bad field {tok!r}")
        fields[key] = value
    message = fields.pop("msg", "")
    return LogRecord(timestamp, _LEVELS[tokens[1].lower()], message, fields)
