"""Duration parsing."""

import re

from durlib.errors import DurationSyntaxError
from generated.units import UNITS

_PATTERN = re.compile(r"^(?:(\d+)h)?(?:(\d+)m)?(?:(\d+)s)?$")


def parse_duration(text: str) -> int:
    """Contract: duration text like "1h30m" -> seconds as int.

    Raises DurationSyntaxError for anything that is not h/m/s in order.
    """
    stripped = text.strip()
    match = _PATTERN.match(stripped)
    if not stripped or match is None or not any(match.groups()):
        raise DurationSyntaxError(f"not a duration: {text!r}")
    hours, minutes, seconds = (int(g) if g else 0 for g in match.groups())
    return hours * UNITS["h"] + minutes * UNITS["m"] + seconds * UNITS["s"]
