"""Scaling and unit normalisation."""

from __future__ import annotations

from fractions import Fraction

from recipes.ingredient import Ingredient
from recipes.units import Unit, ladder


def normalize(amount: Fraction, unit: Unit) -> tuple[Fraction, Unit]:
    """The amount in the largest unit of its ladder in which it is at least 1."""
    base = amount * unit.factor
    best = ladder(unit.ladder)[0]
    for candidate in ladder(unit.ladder):
        if base >= candidate.factor:
            best = candidate
    return base / best.factor, best


def scale_ingredient(ingredient: Ingredient, factor: Fraction) -> Ingredient:
    amount = ingredient.amount * factor
    if ingredient.unit is None:
        return Ingredient(amount=amount, unit=None, name=ingredient.name)
    amount, unit = normalize(amount, ingredient.unit)
    return Ingredient(amount=amount, unit=unit, name=ingredient.name)


def factor_for(current: int, wanted: int) -> Fraction:
    """The factor that turns `current` servings into `wanted` servings.

    >>> factor_for(4, 6), factor_for(4, 2)
    (Fraction(3, 2), Fraction(1, 2))
    """
    return Fraction(wanted, current)


def scale_recipe(recipe, factor: Fraction):
    from recipes.recipe import Recipe

    return Recipe(title=recipe.title, servings=recipe.servings * factor,
                  ingredients=[scale_ingredient(i, factor) for i in recipe.ingredients])


def for_servings(recipe, servings: int):
    """The recipe scaled to `servings`."""
    return scale_recipe(recipe, factor_for(recipe.servings, servings))
