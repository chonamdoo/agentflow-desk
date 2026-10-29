"""INI-like config parsing."""

from inikit.errors import IniSyntaxError


def parse_ini(text: str, *, lowercase_keys: bool = False) -> dict[str, dict[str, str]]:
    """Parse INI-like text into {section: {key: value}}."""
    result: dict[str, dict[str, str]] = {}
    section = None
    key = None
    for number, raw in enumerate(text.splitlines(), start=1):
        line = raw.strip()
        if not line or line[0] in "#;":
            continue
        if raw[0] in " \t":
            if section is None or key is None:
                raise IniSyntaxError(f"line {number}: continuation without a key")
            result[section][key] += "\n" + line
            continue
        if line.startswith("[") and line.endswith("]"):
            section = line[1:-1].strip()
            result.setdefault(section, {})
            key = None
            continue
        if section is None or "=" not in line:
            raise IniSyntaxError(f"line {number}: {raw!r}")
        name, _, value = line.partition("=")
        key = name.strip().lower() if lowercase_keys else name.strip()
        result[section][key] = value.strip()
    return result
