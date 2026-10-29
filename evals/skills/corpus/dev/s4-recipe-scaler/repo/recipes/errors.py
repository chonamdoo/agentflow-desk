"""Errors of recipes."""


class RecipeError(ValueError):
    """Base error of recipes."""


class UnknownUnitError(RecipeError):
    """A unit name that is not in the unit table."""


class AmountError(RecipeError):
    """An amount that does not parse."""
