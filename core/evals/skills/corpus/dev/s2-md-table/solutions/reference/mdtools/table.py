"""Markdown tables."""

from .constants import COLON, DASH, MIN_RULE, NEWLINE, PIPE, SPACE
from .text import display_width, pad_right


def format_table(header: list[str], rows: list[list[str]], *, align: list[str] | None = None) -> str:
    """Render rows as a GitHub-flavoured Markdown table."""
    body = [list(row) + [""] * (len(header) - len(row)) for row in rows]
    widths = [max([MIN_RULE, display_width(h)] + [display_width(r[i]) for r in body]) for i, h in enumerate(header)]
    aligns = align or ["left"] * len(header)
    rule = [_rule(a, w) for a, w in zip(aligns, widths)]
    lines = [_line([pad_right(c, w) for c, w in zip(cells, widths)]) for cells in [header, *body]]
    return lines[0] + _line(rule) + "".join(lines[1:])


def _rule(name: str, width: int) -> str:
    if name == "left":
        return DASH * width
    if name == "right":
        return DASH * (width - 1) + COLON
    if name == "center":
        return COLON + DASH * (width - 2) + COLON
    raise ValueError(f"unknown alignment {name!r}")


def _line(cells: list[str]) -> str:
    return PIPE + SPACE + (SPACE + PIPE + SPACE).join(cells) + SPACE + PIPE + NEWLINE
