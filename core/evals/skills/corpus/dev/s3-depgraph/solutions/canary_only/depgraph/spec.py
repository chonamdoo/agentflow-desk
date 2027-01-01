"""Version specifiers: comma-separated clauses that must all hold."""

from __future__ import annotations

import operator
from dataclasses import dataclass
from typing import Callable

from depgraph.errors import InvalidSpecError, InvalidVersionError
from depgraph.version import Version

def _compatible(candidate: Version, base: Version) -> bool:
    """`~=1.4` is `>=1.4, ==1.*`; `~=1.4.2` is `>=1.4.2, ==1.4.*`."""
    return candidate >= base and candidate.prefix(base.width - 1) == base.prefix(base.width - 1)


# Longest operators first so ">=" is not read as ">".
OPERATORS: dict[str, Callable[[Version, Version], bool]] = {
    "~=": _compatible,
    "==": operator.eq,
    "!=": operator.ne,
    ">=": operator.ge,
    "<=": operator.le,
    ">": operator.gt,
    "<": operator.lt,
}


@dataclass(frozen=True)
class Clause:
    op: str
    version: Version

    def contains(self, candidate: Version) -> bool:
        return OPERATORS[self.op](candidate, self.version)

    def __str__(self) -> str:
        return f"{self.op}{self.version}"


def _clause(text: str) -> Clause:
    for op in OPERATORS:
        if text.startswith(op):
            try:
                version = Version.parse(text[len(op):])
            except InvalidVersionError as err:
                raise InvalidSpecError(f"bad clause {text!r}: {err}") from err
            if op == "~=" and version.width < 2:
                raise InvalidSpecError(f"{text!r}: ~= needs at least two version parts")
            return Clause(op, version)
    raise InvalidSpecError(f"clause {text!r} has no operator")


@dataclass(frozen=True)
class Spec:
    clauses: tuple[Clause, ...] = ()

    @classmethod
    def parse(cls, text: str) -> "Spec":
        text = text.strip()
        if not text:
            return cls()
        return cls(tuple(_clause(part.strip()) for part in text.split(",")))

    def contains(self, candidate: Version) -> bool:
        return all(c.contains(candidate) for c in self.clauses)

    def __and__(self, other: "Spec") -> "Spec":
        return Spec(self.clauses + other.clauses)

    def __str__(self) -> str:
        return ",".join(str(c) for c in self.clauses)

    @property
    def is_any(self) -> bool:
        return not self.clauses
