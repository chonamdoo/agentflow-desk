"""Roles and their inheritance."""

from __future__ import annotations

from acl.errors import RoleCycleError, UnknownRoleError


class RoleGraph:
    """Declared roles and their parents."""

    def __init__(self) -> None:
        self._parents: dict[str, tuple[str, ...]] = {}

    def declare(self, name: str, parents: tuple[str, ...] = ()) -> None:
        for parent in parents:
            self.require(parent)
            if name in self.closure(parent):
                raise RoleCycleError(f"ACL-302: role {name!r} would inherit from itself through {parent!r}")
        self._parents[name] = tuple(parents)

    def __contains__(self, name: object) -> bool:
        return name in self._parents

    def names(self) -> list[str]:
        return sorted(self._parents)

    def require(self, name: str) -> None:
        if name not in self._parents:
            raise UnknownRoleError(f"ACL-301: unknown role {name!r}")

    def parents(self, name: str) -> tuple[str, ...]:
        self.require(name)
        return self._parents[name]

    def closure(self, name: str) -> set[str]:
        """The role and every role it inherits from."""
        out = {name}
        for parent in self.parents(name):
            out |= self.closure(parent)
        return out
