"""INI-like config parsing."""

from inikit.errors import IniSyntaxError


def parse_ini(text: str) -> dict[str, dict[str, str]]:
    """Parse INI-like text into {section: {key: value}}."""
    result: dict[str, dict[str, str]] = {}
    section = None
    for number, raw in enumerate(text.splitlines(), start=1):
        line = raw.strip()
        if not line or line.startswith("#"):
            continue
        if line.startswith("[") and line.endswith("]"):
            section = line[1:-1].strip()
            result.setdefault(section, {})
            continue
        if section is None or "=" not in line:
            raise IniSyntaxError(f"line {number}: {raw!r}")
        key, _, value = line.partition("=")
        result[section][key.strip()] = value.strip()
    return result
