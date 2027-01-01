"""Brackets, rounds and matches."""

from __future__ import annotations

from dataclasses import dataclass, field

from bracket.players import Player


class _Bye:
    """The empty side of a match: the other side advances or rests."""

    _instance: _Bye | None = None

    def __new__(cls) -> _Bye:
        if cls._instance is None:
            cls._instance = super().__new__(cls)
        return cls._instance

    def __repr__(self) -> str:
        return "BYE"


BYE = _Bye()


@dataclass(frozen=True)
class Feed:
    """The winner of match ``match`` of round ``round`` (both 1-based)."""

    round: int
    match: int


Slot = Player | Feed | _Bye


@dataclass(frozen=True)
class Match:
    round: int
    number: int
    home: Slot
    away: Slot

    @property
    def is_bye(self) -> bool:
        return self.home is BYE or self.away is BYE


@dataclass
class Bracket:
    format: str
    players: tuple[Player, ...]
    rounds: list[list[Match]] = field(default_factory=list)

    def round(self, number: int) -> list[Match]:
        """The matches of round ``number`` (1-based)."""
        if not 1 <= number <= len(self.rounds):
            raise IndexError(f"no round {number}")
        return self.rounds[number - 1]

    def matches(self) -> list[Match]:
        return [m for r in self.rounds for m in r]

    def match(self, round_number: int, number: int) -> Match:
        for m in self.round(round_number):
            if m.number == number:
                return m
        raise IndexError(f"no match {number} in round {round_number}")
