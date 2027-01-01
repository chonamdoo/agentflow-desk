"""A check the agent kept next to the package."""

from recipes.scale import factor_for


def test_factor():
    assert factor_for(4, 6) * 4 == 6
