"""Algorithm registry: gateway configuration name -> "module:Class" path."""

import importlib

ALGORITHMS: dict[str, str] = {
    "fixed-window": "throttlekit.window:FixedWindow",
    "token-bucket": "throttlekit.bucket.TokenBucket",
}


def load(name: str) -> type:
    """Import and return the limiter class registered under `name`."""
    try:
        path = ALGORITHMS[name]
    except KeyError:
        raise ValueError(f"unknown algorithm {name!r}") from None
    module, _, attr = path.partition(":")
    return getattr(importlib.import_module(module), attr)
