"""Query strings."""

from collections.abc import Mapping, Sequence
from urllib.parse import quote


def build_url(base: str, params: Mapping[str, str | int | None | Sequence[str | int | None]]) -> str:
    """Append the params to base as a sorted, percent-encoded query string."""
    pairs = []
    for name in sorted(params):
        value = params[name]
        for item in value if isinstance(value, (list, tuple)) else [value]:
            if item is not None:
                pairs.append(quote(name, safe="") + "=" + quote(str(item), safe=""))
    if not pairs:
        return base
    return f"{base}{'&' if '?' in base else '?'}" + "&".join(pairs)
