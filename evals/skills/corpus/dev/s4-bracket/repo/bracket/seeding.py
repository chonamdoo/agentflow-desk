"""Rank players into seeds."""

from __future__ import annotations

from collections.abc import Iterable

from bracket.players import Player


def seed(players: Iterable[Player]) -> tuple[Player, ...]:
    """Players in seed order: highest rating first, ties by name."""
    return tuple(sorted(players, key=lambda p: (-p.rating, p.name.casefold(), p.name)))


def seed_numbers(players: Iterable[Player]) -> dict[str, int]:
    """``{name: seed}`` with seed 1 the strongest player."""
    return {p.name: i for i, p in enumerate(seed(players), 1)}


def pots(players: Iterable[Player], count: int) -> list[tuple[Player, ...]]:
    """Split the seeded players into ``count`` pots of (nearly) equal size,
    strongest pot first; earlier pots get the extra players."""
    if count < 1:
        raise ValueError("need at least one pot")
    seeded = seed(players)
    size, extra = divmod(len(seeded), count)
    out, start = [], 0
    for index in range(count):
        end = start + size + (1 if index < extra else 0)
        out.append(seeded[start:end])
        start = end
    return out
