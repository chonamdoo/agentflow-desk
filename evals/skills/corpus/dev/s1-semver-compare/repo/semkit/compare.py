"""Version comparison."""


def cmp_versions(a: str, b: str) -> int:
    """Compare two "MAJOR.MINOR.PATCH" strings: -1, 0 or 1."""
    left = tuple(int(part) for part in a.split("."))
    right = tuple(int(part) for part in b.split("."))
    if left < right:
        return -1
    if left > right:
        return 1
    return 0
