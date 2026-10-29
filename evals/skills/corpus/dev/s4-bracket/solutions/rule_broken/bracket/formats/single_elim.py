"""Single elimination: the loser of each match is out."""

from __future__ import annotations

from collections.abc import Sequence

from bracket.errors import BracketError
from bracket.formats import register
from bracket.model import BYE, Bracket, Feed, Match, Slot
from bracket.players import Player
from bracket.seeding import seed

MIN_PLAYERS = 2


class _Draw:
    def order(self, size: int) -> list[int]:
        if size == 2:
            return [1, 2]
        return [s for top in self.order(size // 2) for s in (top, size + 1 - top)]


def _advance(match: Match) -> Slot:
    """What fills the next-round slot fed by ``match``."""
    if match.round == 1 and match.away is BYE:
        return match.home
    return Feed(match.round, match.number)


@register("single-elimination")
def build(players: Sequence[Player]) -> Bracket:
    if len(players) < MIN_PLAYERS:
        raise BracketError(f"single-elimination needs at least {MIN_PLAYERS} players")
    seeded = seed(players)
    order = _Draw().order(1 << max(1, (len(seeded) - 1).bit_length()))
    slots = [seeded[s - 1] if s <= len(seeded) else BYE for s in order]
    rounds = [[Match(1, i + 1, slots[2 * i], slots[2 * i + 1]) for i in range(len(slots) // 2)]]
    while len(rounds[-1]) > 1:
        previous, number = rounds[-1], len(rounds) + 1
        rounds.append([Match(number, m + 1, _advance(previous[2 * m]), _advance(previous[2 * m + 1]))
                       for m in range(len(previous) // 2)])
    return Bracket("single-elimination", seeded, rounds)
