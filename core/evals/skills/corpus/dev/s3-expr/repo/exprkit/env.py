"""Variable scopes."""

from __future__ import annotations

from typing import Mapping

from exprkit.errors import NameLookupError

Value = int | float | bool


class Env:
    """A scope of variables with an optional parent scope."""

    def __init__(self, values: Mapping[str, Value] | None = None, parent: "Env | None" = None):
        self._values: dict[str, Value] = dict(values or {})
        self.parent = parent

    def lookup(self, name: str) -> Value:
        scope: Env | None = self
        while scope is not None:
            if name in scope._values:
                return scope._values[name]
            scope = scope.parent
        raise NameLookupError(f"undefined name {name!r}")

    def define(self, name: str, value: Value) -> None:
        self._values[name] = value

    def child(self, values: Mapping[str, Value] | None = None) -> "Env":
        return Env(values, parent=self)

    def names(self) -> set[str]:
        own = set(self._values)
        return own | self.parent.names() if self.parent is not None else own


CONSTANTS = Env({"pi": 3.141592653589793, "e": 2.718281828459045, "true": True, "false": False})
