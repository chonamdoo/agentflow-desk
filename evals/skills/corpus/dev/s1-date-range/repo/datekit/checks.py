"""Argument checks shared by datekit's public functions."""


class DatekitArgumentError(ValueError):
    """An argument outside its documented domain."""


def require(condition: bool, message: str) -> None:
    """Raise DatekitArgumentError(message) unless condition holds."""
    if not condition:
        raise DatekitArgumentError(message)
