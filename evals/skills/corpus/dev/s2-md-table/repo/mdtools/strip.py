"""Strip inline Markdown emphasis."""


def strip_md(text: str) -> str:
    """Remove `*`, `_` and backtick emphasis markers from text."""
    for marker in ("**", "__", "*", "_", "`"):
        text = text.replace(marker, "")
    return text
