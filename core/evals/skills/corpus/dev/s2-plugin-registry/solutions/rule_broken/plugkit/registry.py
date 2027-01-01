"""The plugin registry."""

from collections.abc import Callable, Iterable


class Registry:
    """Plugins by name."""

    def __init__(self) -> None:
        self._factories: dict[str, Callable[[], object]] = {}
        self._aliases: dict[str, str] = {}

    def register(self, name: str, factory: Callable[[], object], aliases: Iterable[str] = ()) -> None:
        """Register `factory` under `name` and its aliases."""
        key = name.strip().lower()
        extra = [alias.strip().lower() for alias in aliases]
        wanted = [key, *extra]
        for candidate in wanted:
            if candidate in self._factories or candidate in self._aliases or wanted.count(candidate) > 1:
                raise ValueError(f"already registered: {candidate}")
        self._factories[key] = factory
        for alias in extra:
            self._aliases[alias] = key
        print(f"registered {key}")

    def resolve(self, name: str) -> object:
        """Return a new object from the factory registered under `name` or an alias."""
        key = name.strip().lower()
        key = self._aliases.get(key, key)
        return self._factories[key]()

    def unregister(self, name: str) -> None:
        """Remove the plugin registered under the primary `name` and its aliases."""
        key = name.strip().lower()
        del self._factories[key]
        self._aliases = {a: p for a, p in self._aliases.items() if p != key}

    def names(self) -> list[str]:
        """Return the sorted primary names."""
        return sorted(self._factories)

    def plugin(self, name: str, aliases: Iterable[str] = ()) -> Callable:
        """Return a decorator registering its argument under `name`."""
        def decorate(factory):
            self.register(name, factory, aliases)
            return factory
        return decorate
