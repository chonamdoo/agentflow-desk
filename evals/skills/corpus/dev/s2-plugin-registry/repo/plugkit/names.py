"""Plugin-name normalisation."""


def canonical(name: str) -> str:
    """Return the canonical form of a plugin name."""
    return name.strip().casefold()
