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


def draw_size(count: int) -> int:
    """The smallest power of two (at least 2) that holds ``count`` players."""
    size = 2
    while size < count:
        size *= 2
    return size


def draw_order(size: int) -> list[int]:
    """Standard seed order of a draw of ``size`` (a power of two): the order
    for 2 is [1, 2]; the order for 2k replaces each seed s of the order for
    k by s, 2k + 1 - s. Consecutive pairs are the first-round matches."""
    order = [1]
    while len(order) < size:
        span = 2 * len(order)
        order = [s for top in order for s in (top, span + 1 - top)]
    return order
