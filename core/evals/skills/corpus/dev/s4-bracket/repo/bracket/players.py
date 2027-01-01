"""Players and rosters."""

from __future__ import annotations

from dataclasses import dataclass

from bracket.errors import RosterError


@dataclass(frozen=True)
class Player:
    name: str
    rating: int = 0

    def __str__(self) -> str:
        return self.name


def parse_roster(text: str) -> list[Player]:
    """One player per line: ``name, rating`` (rating optional, default 0).

    Blank lines and lines starting with ``#`` are skipped. Names are unique
    (case-insensitively).
    """
    players: list[Player] = []
    seen: set[str] = set()
    for number, raw in enumerate(text.splitlines(), 1):
        line = raw.strip()
        if not line or line.startswith("#"):
            continue
        name, _, rating_text = (part.strip() for part in line.partition(","))
        if not name:
            raise RosterError(f"line {number}: missing name")
        try:
            rating = int(rating_text) if rating_text else 0
        except ValueError:
            raise RosterError(f"line {number}: rating must be an integer, got {rating_text!r}") from None
        key = name.casefold()
        if key in seen:
            raise RosterError(f"line {number}: duplicate player {name!r}")
        seen.add(key)
        players.append(Player(name, rating))
    return players
