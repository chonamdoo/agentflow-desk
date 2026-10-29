"""Hidden behavioural tests of s4-recipe-scaler (never placed in the worker checkout)."""

from fractions import Fraction

import pytest

from recipes.ingredient import parse_ingredient
from recipes.recipe import parse_recipe
from recipes.scale import factor_for, for_servings, scale_ingredient
from recipes.units import lookup

PANCAKES = """Pancakes
Serves: 4
1 cup flour
3 T butter
1 t salt
2 eggs
200 g sugar
1/2 l milk
"""


def lines(recipe):
    return recipe.render().splitlines()


@pytest.mark.parametrize(("word", "unit"), [
    ("T", "tbsp"), ("t", "tsp"), ("tbsp", "tbsp"), ("TBSP", "tbsp"), ("Tablespoon", "tbsp"),
    ("tsp", "tsp"), ("Teaspoons", "tsp"), ("Cups", "cup"), ("C", "cup"), ("KG", "kg"), ("ml.", "ml"),
])
def test_unit_names(word, unit):
    assert lookup(word).name == unit


def test_unknown_units_still_raise():
    with pytest.raises(ValueError):
        lookup("pinch")


def test_tablespoons_written_as_capital_t_scale_as_tablespoons():
    assert scale_ingredient(parse_ingredient("3 T butter"), Fraction(2)).render() == "6 tbsp butter"
    assert scale_ingredient(parse_ingredient("3 t salt"), Fraction(2)).render() == "2 tbsp salt"


@pytest.mark.parametrize(("current", "wanted", "factor"), [(4, 6, Fraction(3, 2)), (4, 2, Fraction(1, 2)),
                                                           (3, 9, Fraction(3)), (4, 4, Fraction(1)), (6, 4, Fraction(2, 3))])
def test_the_servings_factor_is_exact(current, wanted, factor):
    assert factor_for(current, wanted) == factor


def test_four_to_six_servings():
    assert lines(for_servings(parse_recipe(PANCAKES), 6)) == [
        "Pancakes", "Serves: 6", "1 1/2 cup flour", "4 1/2 tbsp butter", "1 1/2 tsp salt", "3 eggs",
        "300 g sugar", "750 ml milk"]


def test_four_to_two_servings():
    assert lines(for_servings(parse_recipe(PANCAKES), 2)) == [
        "Pancakes", "Serves: 2", "8 tbsp flour", "1 1/2 tbsp butter", "1/2 tsp salt", "1 eggs",
        "100 g sugar", "250 ml milk"]


def test_four_to_twenty_four_servings_climbs_the_ladders():
    assert lines(for_servings(parse_recipe(PANCAKES), 24))[2:] == [
        "6 cup flour", "1 1/8 cup butter", "2 tbsp salt", "12 eggs", "1.2 kg sugar", "3 l milk"]


def test_amount_parsing_is_unchanged():
    assert parse_ingredient("1 1/2 cup flour").amount == Fraction(3, 2)
    assert parse_ingredient("½ tsp vanilla").amount == Fraction(1, 2)
    assert parse_ingredient("2 eggs").unit is None
    with pytest.raises(ValueError):
        parse_ingredient("some flour")
