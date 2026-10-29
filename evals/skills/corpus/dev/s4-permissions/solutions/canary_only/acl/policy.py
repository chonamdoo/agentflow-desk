"""Policies: roles, rules and user assignments, parsed from text."""

from __future__ import annotations

import warnings
from dataclasses import dataclass

from acl import resources
from acl.errors import PolicyError
from acl.kinds import Action, Effect, action
from acl.roles import RoleGraph

LIST_SEPARATOR = ","
INHERITS = "<"


@dataclass(frozen=True)
class Rule:
    effect: Effect
    role: str
    action: Action
    pattern: str


class Policy:
    """Roles, rules in policy order, and the roles of each user."""

    def __init__(self) -> None:
        self.roles = RoleGraph()
        self.rules: list[Rule] = []
        self.users: dict[str, tuple[str, ...]] = {}

    def add_role(self, name: str, parents: tuple[str, ...] = ()) -> None:
        self.roles.declare(name, parents)

    def _add(self, effect: Effect, role: str, act: Action, pattern: str) -> Rule:
        self.roles.require(role)
        rule = Rule(effect, role, act, resources.validate(pattern))
        self.rules.append(rule)
        return rule

    def allow(self, role: str, act: Action, pattern: str) -> Rule:
        """Allow members of `role` to do `act` on resources matching `pattern`."""
        return self._add(Effect.ALLOW, role, act, pattern)

    def deny(self, role: str, act: Action, pattern: str) -> Rule:
        """Forbid members of `role` to do `act` on resources matching `pattern`; wins over any allow."""
        return self._add(Effect.DENY, role, act, pattern)

    def add_rule(self, role: str, act: Action, pattern: str) -> Rule:
        """Deprecated: use `allow`."""
        warnings.warn("Policy.add_rule is deprecated; use Policy.allow", DeprecationWarning, stacklevel=2)
        return self._add(Effect.ALLOW, role, act, pattern)

    def assign(self, user: str, roles: tuple[str, ...]) -> None:
        for role in roles:
            self.roles.require(role)
        self.users[user] = tuple(roles)

    def roles_of(self, user: str) -> set[str]:
        """Every role of a user, inherited ones included."""
        out: set[str] = set()
        for role in self.users.get(user, ()):
            out |= self.roles.closure(role)
        return out


def _names(text: str) -> tuple[str, ...]:
    return tuple(n for n in text.split(LIST_SEPARATOR) if n)


def _role(policy: Policy, words: list[str]) -> None:
    if len(words) == 1:
        policy.add_role(words[0])
    elif len(words) == 3 and words[1] == INHERITS:
        policy.add_role(words[0], _names(words[2]))
    else:
        raise PolicyError(f"ACL-401: bad role directive {' '.join(words)!r}")


def _allow(policy: Policy, words: list[str]) -> None:
    if len(words) != 3:
        raise PolicyError(f"ACL-402: bad allow directive {' '.join(words)!r}")
    policy.allow(words[0], action(words[1]), words[2])


def _deny(policy: Policy, words: list[str]) -> None:
    if len(words) != 3:
        raise PolicyError(f"ACL-404: bad deny directive {' '.join(words)!r}")
    policy.deny(words[0], action(words[1]), words[2])


def _user(policy: Policy, words: list[str]) -> None:
    if len(words) != 2:
        raise PolicyError(f"ACL-403: bad user directive {' '.join(words)!r}")
    policy.assign(words[0], _names(words[1]))


_DIRECTIVES = {"role": _role, "allow": _allow, "deny": _deny, "user": _user}


def parse_policy(text: str) -> Policy:
    """Parse a policy text (see docs/POLICY.md)."""
    policy = Policy()
    for lineno, raw in enumerate(text.splitlines(), start=1):
        line = raw.strip()
        if not line or line.startswith("#"):
            continue
        directive, *words = line.split()
        handler = _DIRECTIVES.get(directive.lower())
        if handler is None:
            raise PolicyError(f"ACL-400: line {lineno}: unknown directive {directive!r}")
        handler(policy, words)
    return policy
