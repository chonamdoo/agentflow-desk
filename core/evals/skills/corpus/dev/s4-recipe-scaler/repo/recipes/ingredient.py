"""One ingredient line: amount, optional unit, name."""

from __future__ import annotations

from dataclasses import dataclass
from fractions import Fraction

from recipes.errors import AmountError
from recipes.format import render_amount
from recipes.quantity import looks_like_amount, parse_amount
from recipes.units import Unit, is_unit, lookup


@dataclass(frozen=True)
class Ingredient:
    amount: Fraction
    unit: Unit | None
    name: str

    def render(self) -> str:
        metric = self.unit is not None and self.unit.metric
        amount = render_amount(self.amount, metric=metric)
        return f"{amount} {self.unit.name} {self.name}" if self.unit else f"{amount} {self.name}"


def parse_ingredient(line: str) -> Ingredient:
    """Parse `1 1/2 cup flour`, `3 T butter`, `2 eggs`."""
    words = line.split()
    count = 0
    while count < min(2, len(words)) and looks_like_amount(words[count]):
        count += 1
    if count == 0:
        raise AmountError(f"no amount in {line!r}")
    amount = parse_amount(" ".join(words[:count]))
    rest = words[count:]
    unit = None
    if len(rest) > 1 and is_unit(rest[0]):
        unit = lookup(rest[0])
        rest = rest[1:]
    if not rest:
        raise AmountError(f"no ingredient name in {line!r}")
    return Ingredient(amount=amount, unit=unit, name=" ".join(rest))
