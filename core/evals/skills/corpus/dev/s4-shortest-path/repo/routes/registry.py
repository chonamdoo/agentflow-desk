"""The table of service operations."""

from __future__ import annotations

from typing import Callable

from routes.errors import RegistryError

Handler = Callable[..., dict]

OPERATIONS: dict[str, Handler] = {}


def operation(name: str) -> Callable[[Handler], Handler]:
    """Register a handler under an op name."""

    def register(handler: Handler) -> Handler:
        if name in OPERATIONS:
            raise RegistryError(f"operation {name!r} registered twice")
        OPERATIONS[name] = handler
        return handler

    return register
