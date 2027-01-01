"""Cell-level helpers."""

from .constants import PIPE


def escape_cell(text: str) -> str:
    """Escape a value so it can sit inside one Markdown table cell."""
    return text.replace(PIPE, "\\" + PIPE).replace("\n", " ").strip()
