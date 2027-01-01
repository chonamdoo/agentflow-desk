Extend `plugkit.registry.Registry` (in `plugkit/registry.py`) into a complete
plugin registry. A plugin is a name plus a zero-argument factory.

- `register(name, factory, aliases=...)` — registers `factory` under `name`;
  `aliases` is an optional iterable of extra names that resolve to the same
  plugin (default: none). Registering a name or alias that is already taken
  (as a name or as an alias) raises an error that is a `ValueError`, and
  leaves the registry unchanged.
- `resolve(name)` — calls the factory registered under `name` (or under an
  alias) and returns the new object. An unknown name raises an error that is
  a `KeyError`. `resolve` replaces the current `get` method for callers.
- `unregister(name)` — removes the plugin registered under the primary
  `name`, together with all its aliases. Unknown names raise a `KeyError`.
- `names()` — the sorted list of primary names (aliases excluded).
- `plugin(name, aliases=...)` — a decorator form of `register`: it
  registers the decorated factory and returns it unchanged.

Names are case-insensitive and surrounding whitespace is ignored, so
`"CSV "` and `"csv"` are the same plugin. Commit your change when it works.
