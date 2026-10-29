"""The filter registry: text-to-text functions usable as `{{ x | name }}`."""

from collections.abc import Callable

Filter = Callable[[str], str]

FILTERS: dict[str, Filter] = {}


def filter_(name: str) -> Callable[[Filter], Filter]:
    """Return a decorator registering a filter under `name`."""
    def register(fn: Filter) -> Filter:
        FILTERS[name] = fn
        return fn
    return register


@filter_("strip")
def strip(text: str) -> str:
    """Remove surrounding whitespace."""
    return text.strip()


@filter_("upper")
def upper(text: str) -> str:
    """Upper-case the text."""
    return text.upper()


@filter_("lower")
def lower(text: str) -> str:
    """Lower-case the text."""
    return text.lower()


def title(text: str) -> str:
    """Title-case the text, like str.title()."""
    return text.title()


FILTERS["title"] = title
