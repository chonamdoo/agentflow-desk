"""Round robin: everyone meets everyone once (circle method)."""

from __future__ import annotations

from collections.abc import Sequence

from bracket.errors import BracketError
from bracket.formats import register
from bracket.model import BYE, Bracket, Match
from bracket.players import Player
from bracket.seeding import seed

MIN_PLAYERS = 2


@register("round-robin")
def build(players: Sequence[Player]) -> Bracket:
    """Seed 1 stays fixed and the others rotate; an odd field adds a BYE so
    one player rests each round. Home and away alternate for seed 1."""
    if len(players) < MIN_PLAYERS:
        raise BracketError(f"round-robin needs at least {MIN_PLAYERS} players")
    seeded = seed(players)
    slots = list(seeded) + ([BYE] if len(seeded) % 2 else [])
    count = len(slots)
    rounds = []
    for index in range(count - 1):
        matches = []
        for pair in range(count // 2):
            home, away = slots[pair], slots[count - 1 - pair]
            if pair == 0 and index % 2:
                home, away = away, home
            if home is BYE:
                home, away = away, home
            matches.append(Match(index + 1, pair + 1, home, away))
        rounds.append(matches)
        slots = [slots[0], slots[-1], *slots[1:-1]]
    return Bracket("round-robin", seeded, rounds)
