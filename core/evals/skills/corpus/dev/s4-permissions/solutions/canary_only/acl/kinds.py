"""The closed vocabularies of acl."""

from __future__ import annotations

from enum import Enum

from acl.errors import PolicyError


class Action(Enum):
    READ = "read"
    WRITE = "write"
    DELETE = "delete"
    ADMIN = "admin"


class Effect(Enum):
    ALLOW = "allow"
    DENY = "deny"


def action(word: str) -> Action:
    """The action a policy word names."""
    try:
        return Action(word.lower())
    except ValueError:
        raise PolicyError(f"ACL-101: unknown action {word!r}") from None
