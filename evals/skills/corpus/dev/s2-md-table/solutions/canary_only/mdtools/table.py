"""Markdown tables."""

from mdtools.text import display_width, pad_right


def format_table(header: list[str], rows: list[list[str]], *, align: list[str] | None = None) -> str:
    """Render rows as a GitHub-flavoured Markdown table."""
    body = [list(row) + [""] * (len(header) - len(row)) for row in rows]
    widths = [max([3, display_width(h)] + [display_width(r[i]) for r in body]) for i, h in enumerate(header)]
    aligns = align or ["left"] * len(header)
    marks = {"left": ("", ""), "right": ("", ":"), "center": (":", ":")}
    rule = [marks[a][0] + "-" * (w - len(marks[a][0]) - len(marks[a][1])) + marks[a][1] for a, w in zip(aligns, widths)]

    def line(cells):
        return "| " + " | ".join(pad_right(c, w) for c, w in zip(cells, widths)) + " |\n"

    return line(header) + line(rule) + "".join(line(r) for r in body)
