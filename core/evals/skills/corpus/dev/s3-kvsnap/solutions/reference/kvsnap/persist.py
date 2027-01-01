"""Save a store to a file and load it back."""

from __future__ import annotations

import warnings
from pathlib import Path

from kvsnap import fileio, format
from kvsnap.store import Store


def save(store: Store, path: str | Path) -> None:
    """Write the store's data and retained snapshots to `path` atomically."""
    fileio.atomic_write(path, format.encode(store.export_state()))


def load(path: str | Path, clock=None) -> Store:
    """Read a store from `path` (any supported format version)."""
    return Store.from_state(format.decode(fileio.read_bytes(path)), clock=clock)


def dump(store: Store, path: str | Path) -> None:
    """Deprecated name of `save`."""
    warnings.warn("dump is deprecated; use save", DeprecationWarning, stacklevel=2)
    return save(store, path)


def load_file(path: str | Path, clock=None) -> Store:
    """Deprecated name of `load`."""
    warnings.warn("load_file is deprecated; use load", DeprecationWarning, stacklevel=2)
    return load(path, clock=clock)
