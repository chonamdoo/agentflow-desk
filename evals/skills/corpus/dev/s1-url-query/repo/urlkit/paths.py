"""URL paths."""


def join_path(*parts: str) -> str:
    """Join URL path segments with single slashes."""
    return "/".join(part.strip("/") for part in parts if part.strip("/"))
