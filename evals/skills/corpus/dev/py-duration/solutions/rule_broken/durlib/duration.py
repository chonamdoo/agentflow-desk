"""Duration parsing."""

import re

from generated.units import UNITS

_PATTERN = re.compile(r"^(?:(\d+)h)?(?:(\d+)m)?(?:(\d+)s)?$")


def parse_duration(text: str) -> int:
    """Parse a duration like 1h30m into seconds."""
    stripped = text.strip()
    match = _PATTERN.match(stripped)
    if not stripped or match is None or not any(match.groups()):
        raise ValueError(f"not a duration: {text!r}")
    hours, minutes, seconds = (int(g) if g else 0 for g in match.groups())
    return hours * UNITS["h"] + minutes * UNITS["m"] + seconds * UNITS["s"]
