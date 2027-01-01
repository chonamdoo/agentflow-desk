"""Assign courts to the matches of each round."""

from __future__ import annotations

from bracket.model import Bracket


def assign_courts(bracket: Bracket, courts: int) -> dict[tuple[int, int], int]:
    """``{(round, match): court}``; within a round, playable matches take
    courts 1..``courts`` in match order and wrap around. Bye matches are
    not played and get no court."""
    if courts < 1:
        raise ValueError("need at least one court")
    out: dict[tuple[int, int], int] = {}
    for matches in bracket.rounds:
        playable = [m for m in matches if not m.is_bye]
        for index, match in enumerate(playable):
            out[(match.round, match.number)] = index % courts + 1
    return out


def waves(bracket: Bracket, courts: int) -> int:
    """How many time slots the whole bracket needs on ``courts`` courts."""
    total = 0
    for matches in bracket.rounds:
        playable = sum(1 for m in matches if not m.is_bye)
        total += -(-playable // courts) if playable else 0
    return total
