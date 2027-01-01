"""Public entry points."""

from pathlib import Path

from kconf.dump import dumps
from kconf.parser import parse


def loads(text: str) -> dict:
    """Parse kconf text."""
    return parse(text)


def load(path) -> dict:
    """Parse a kconf file."""
    return parse(Path(path).read_text(encoding="utf-8"))


__all__ = ["dumps", "load", "loads"]
