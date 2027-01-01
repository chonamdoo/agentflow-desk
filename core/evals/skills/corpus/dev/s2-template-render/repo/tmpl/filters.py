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
