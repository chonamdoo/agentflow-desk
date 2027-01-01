"""Terminal/display width of text."""

import unicodedata


def display_width(text: str) -> int:
    """Number of monospace columns the text occupies (wide = 2, combining = 0)."""
    width = 0
    for ch in text:
        if unicodedata.combining(ch):
            continue
        width += 2 if unicodedata.east_asian_width(ch) in ("W", "F") else 1
    return width


def pad_right(text: str, width: int) -> str:
    """Pad text with spaces on the right to the given display width."""
    return text + " " * max(0, width - display_width(text))
