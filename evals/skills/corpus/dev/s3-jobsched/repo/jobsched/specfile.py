"""Parse job spec files (see README)."""

from __future__ import annotations

from pathlib import Path

from jobsched import actions
from jobsched.constants import DEFAULT_ACTION, DEFAULT_PRIORITY, DEFAULT_RETRIES
from jobsched.errors import SchedulerError, SpecSyntaxError
from jobsched.job import Job
from jobsched.registry import JobRegistry


def _int_option(lineno: int, key: str, value: str) -> int:
    try:
        return int(value)
    except ValueError:
        raise SpecSyntaxError(lineno, f"{key} must be an integer, got {value!r}") from None


def parse_line(lineno: int, line: str) -> Job | None:
    text = line.strip()
    if not text or text.startswith("#"):
        return None
    name, sep, rest = text.partition(":")
    if not sep:
        raise SpecSyntaxError(lineno, "expected '<name>: <deps>'")
    deps_part, _, tail = rest.partition("|")
    deps = tuple(d.strip() for d in deps_part.split(",") if d.strip())
    action, priority, retries = DEFAULT_ACTION, DEFAULT_PRIORITY, DEFAULT_RETRIES
    tokens = tail.split()
    if tokens and "=" not in tokens[0]:
        action = tokens.pop(0)
    for token in tokens:
        key, eq, value = token.partition("=")
        if not eq:
            raise SpecSyntaxError(lineno, f"expected key=value, got {token!r}")
        if key == "priority":
            priority = _int_option(lineno, key, value)
        elif key == "retries":
            retries = _int_option(lineno, key, value)
        else:
            raise SpecSyntaxError(lineno, f"unknown option {key!r}")
    try:
        return Job(name.strip(), actions.resolve(action), deps, priority, retries)
    except SchedulerError as err:
        raise SpecSyntaxError(lineno, str(err)) from err


def parse(text: str) -> JobRegistry:
    registry = JobRegistry()
    for lineno, line in enumerate(text.splitlines(), start=1):
        job = parse_line(lineno, line)
        if job is not None:
            registry.add(job)
    return registry


def load(path: str | Path) -> JobRegistry:
    return parse(Path(path).read_text(encoding="utf-8"))
