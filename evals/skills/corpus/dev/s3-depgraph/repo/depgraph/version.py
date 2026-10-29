"""Versions: 1 to 3 dot-separated non-negative integers, missing parts are 0."""

from __future__ import annotations

from dataclasses import dataclass
from functools import total_ordering

from depgraph.errors import InvalidVersionError


@total_ordering
@dataclass(frozen=True)
class Version:
    parts: tuple[int, int, int]
    width: int = 3  # how many parts were written ("1.4" -> 2), for display and prefix matches

    @classmethod
    def parse(cls, text: str) -> "Version":
        pieces = text.strip().split(".")
        if not 1 <= len(pieces) <= 3 or not all(p.isdigit() for p in pieces):
            raise InvalidVersionError(f"bad version {text!r}")
        numbers = [int(p) for p in pieces] + [0] * (3 - len(pieces))
        return cls((numbers[0], numbers[1], numbers[2]), len(pieces))

    def __eq__(self, other: object) -> bool:
        return isinstance(other, Version) and self.parts == other.parts

    def __hash__(self) -> int:
        return hash(self.parts)

    def __lt__(self, other: "Version") -> bool:
        return self.parts < other.parts

    def __str__(self) -> str:
        return ".".join(str(p) for p in self.parts[: self.width])

    def __repr__(self) -> str:
        return f"Version({str(self)!r})"

    def prefix(self, length: int) -> tuple[int, ...]:
        return self.parts[:length]
