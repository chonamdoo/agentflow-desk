"""Bracket formats by name. A format is ``build(players) -> Bracket``."""

from __future__ import annotations

from collections.abc import Callable, Sequence

from bracket.errors import BracketError
from bracket.model import Bracket
from bracket.players import Player

FORMATS: dict[str, Callable[[Sequence[Player]], Bracket]] = {}


def register(name: str):
    """Decorator: make ``build`` available as format ``name``."""
    def decorate(build):
        if name in FORMATS:
            raise BracketError(f"format {name!r} registered twice")
        FORMATS[name] = build
        return build
    return decorate


def names() -> list[str]:
    return sorted(FORMATS)


def build(name: str, players: Sequence[Player]) -> Bracket:
    try:
        builder = FORMATS[name]
    except KeyError:
        raise BracketError(f"unknown format {name!r}; choose from {', '.join(names())}") from None
    return builder(players)


from bracket.formats import round_robin, single_elim  # noqa: E402,F401  (register themselves)
