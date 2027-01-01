"""The audit trail of registry changes."""

AUDIT: list[tuple[str, str]] = []


def audit(event: str, name: str) -> None:
    """Record one registry change (`event` is "register" or "unregister")."""
    AUDIT.append((event, name))
