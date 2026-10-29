"""Markdown tables."""

import unicodedata


def _width(text: str) -> int:
    return sum(2 if unicodedata.east_asian_width(ch) in ("W", "F") else 1 for ch in text)


def format_table(header: list[str], rows: list[list[str]], align: list[str] | None = None) -> str:
    """Render rows as a GitHub-flavoured Markdown table."""
    body = [list(row) + [""] * (len(header) - len(row)) for row in rows]
    widths = [max([3, _width(h)] + [_width(r[i]) for r in body]) for i, h in enumerate(header)]
    aligns = align or ["left"] * len(header)
    marks = {"left": ("", ""), "right": ("", ":"), "center": (":", ":")}
    rule = []
    for a, w in zip(aligns, widths):
        lead, tail = marks[a]
        rule.append(lead + "-" * (w - len(lead) - len(tail)) + tail)

    def line(cells):
        return "| " + " | ".join(c + " " * (w - _width(c)) for c, w in zip(cells, widths)) + " |\n"

    return line(header) + "| " + " | ".join(rule) + " |\n" + "".join(line(r) for r in body)
