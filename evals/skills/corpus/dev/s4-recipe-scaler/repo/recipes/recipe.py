"""A whole recipe: title, servings, ingredients."""

from __future__ import annotations

from dataclasses import dataclass, field
from fractions import Fraction

from recipes.errors import RecipeError
from recipes.ingredient import Ingredient, parse_ingredient

_SERVES = "serves:"


@dataclass(frozen=True)
class Recipe:
    title: str
    servings: Fraction
    ingredients: list[Ingredient] = field(default_factory=list)

    def render(self) -> str:
        lines = [self.title, f"Serves: {self.servings}"]
        lines += [i.render() for i in self.ingredients]
        return "\n".join(lines)


def parse_recipe(text: str) -> Recipe:
    """Title line, `Serves: N` line, then one ingredient per line."""
    lines = [line.strip() for line in text.splitlines() if line.strip() and not line.strip().startswith("#")]
    if len(lines) < 2 or not lines[1].lower().startswith(_SERVES):
        raise RecipeError("a recipe starts with a title and a 'Serves: N' line")
    try:
        servings = int(lines[1][len(_SERVES):].strip())
    except ValueError:
        raise RecipeError(f"bad servings line {lines[1]!r}") from None
    if servings <= 0:
        raise RecipeError("servings must be positive")
    return Recipe(title=lines[0], servings=Fraction(servings),
                  ingredients=[parse_ingredient(line) for line in lines[2:]])
