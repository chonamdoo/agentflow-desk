"""The plugin registry."""

from collections.abc import Callable


class Registry:
    """Plugins by name."""

    def __init__(self) -> None:
        self._factories: dict[str, Callable[[], object]] = {}

    def register(self, name: str, factory: Callable[[], object]) -> None:
        """Register `factory` under `name`."""
        self._factories[name] = factory

    def get(self, name: str) -> object:
        """Return a new object from the factory registered under `name`."""
        return self._factories[name]()
