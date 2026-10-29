"""The unit table. Every unit belongs to a ladder; `factor` is the size of
one unit in the ladder's base unit (tsp, ml or g)."""

from __future__ import annotations

from dataclasses import dataclass
from fractions import Fraction

from recipes.errors import UnknownUnitError


@dataclass(frozen=True)
class Unit:
    name: str
    ladder: str
    factor: Fraction
    metric: bool


UNITS = {
    "tsp": Unit("tsp", "us-volume", Fraction(1), False),
    "tbsp": Unit("tbsp", "us-volume", Fraction(3), False),
    "cup": Unit("cup", "us-volume", Fraction(48), False),
    "ml": Unit("ml", "metric-volume", Fraction(1), True),
    "l": Unit("l", "metric-volume", Fraction(1000), True),
    "g": Unit("g", "mass", Fraction(1), True),
    "kg": Unit("kg", "mass", Fraction(1000), True),
}

ALIASES = {
    "t": "tsp", "teaspoon": "tsp", "teaspoons": "tsp",
    "T": "tbsp", "tablespoon": "tbsp", "tablespoons": "tbsp", "tbs": "tbsp",
    "cups": "cup", "c": "cup",
    "milliliter": "ml", "milliliters": "ml", "liter": "l", "liters": "l",
    "gram": "g", "grams": "g", "kilogram": "kg", "kilograms": "kg",
}


def is_unit(word: str) -> bool:
    """Whether a word names a unit."""
    try:
        lookup(word)
    except UnknownUnitError:
        return False
    return True


def lookup(word: str) -> Unit:
    """The unit a word names (case-insensitive except T and t, aliases allowed).

    >>> lookup("T").name, lookup("t").name, lookup("Cups").name
    ('tbsp', 'tsp', 'cup')
    """
    raw = word.strip().rstrip(".")
    key = ALIASES.get(raw, ALIASES.get(raw.lower(), raw.lower()))
    if key not in UNITS:
        raise UnknownUnitError(f"unknown unit {word!r}")
    return UNITS[key]


def ladder(name: str) -> list[Unit]:
    """The units of a ladder, smallest first."""
    return sorted((u for u in UNITS.values() if u.ladder == name), key=lambda u: u.factor)
