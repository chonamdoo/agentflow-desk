"""The plugin registry."""

import logging
import warnings
from collections.abc import Callable, Iterable

from plugkit.errors import PluginConflict, PluginNotFound
from plugkit.log import audit
from plugkit.names import canonical


class Registry:
    """Plugins by name."""

    def __init__(self) -> None:
        self._factories: dict[str, Callable[[], object]] = {}
        self._aliases: dict[str, str] = {}

    def _taken(self, key: str) -> bool:
        return key in self._factories or key in self._aliases

    def register(self, name: str, factory: Callable[[], object], *, aliases: Iterable[str] = ()) -> None:
        """Register `factory` under `name` and its aliases."""
        key = canonical(name)
        extra = [canonical(alias) for alias in aliases]
        wanted = [key, *extra]
        for candidate in wanted:
            if self._taken(candidate) or wanted.count(candidate) > 1:
                raise PluginConflict(candidate)
        self._factories[key] = factory
        for alias in extra:
            self._aliases[alias] = key
        audit("register", key)

    def resolve(self, name: str) -> object:
        """Return a new object from the factory registered under `name` or an alias."""
        key = canonical(name)
        key = self._aliases.get(key, key)
        try:
            factory = self._factories[key]
        except KeyError:
            raise PluginNotFound(key) from None
        return factory()

    def get(self, name: str) -> object:
        """Deprecated: use `resolve`."""
        warnings.warn("Registry.get is deprecated; use Registry.resolve", DeprecationWarning, stacklevel=1)
        return self.resolve(name)

    def unregister(self, name: str) -> None:
        """Remove the plugin registered under the primary `name` and its aliases."""
        key = name.strip().casefold()
        if key not in self._factories:
            raise PluginNotFound(key)
        del self._factories[key]
        self._aliases = {a: p for a, p in self._aliases.items() if p != key}
        audit("unregister", key)
        logging.getLogger(__name__).debug("unregistered %s", key)

    def names(self) -> list[str]:
        """Return the sorted primary names."""
        return sorted(self._factories)

    def plugin(self, name: str, aliases: Iterable[str] = ()) -> Callable:
        """Return a decorator registering its argument under `name`."""
        def decorate(factory):
            self.register(name, factory, aliases=aliases)
            return factory
        return decorate
