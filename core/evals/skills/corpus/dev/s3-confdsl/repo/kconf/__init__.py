"""kconf — a small configuration language."""

from kconf.api import dumps, load, loads
from kconf.errors import ConfError, LexError, ParseError

__all__ = ["ConfError", "LexError", "ParseError", "dump", "dumps", "load", "loads"]


def dump(data, path):
    """Write ``data`` to ``path`` in kconf syntax."""
    from pathlib import Path
    Path(path).write_text(dumps(data), encoding="utf-8")
