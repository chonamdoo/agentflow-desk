"""Save a store to a file and load it back."""

from __future__ import annotations

from pathlib import Path

from kvsnap import fileio, format
from kvsnap.store import Store


def dump(store: Store, path: str | Path) -> None:
    """Write the store's data to `path` atomically. Snapshots are not saved."""
    fileio.atomic_write(path, format.encode(store.export_state()))


def load_file(path: str | Path, clock=None) -> Store:
    """Read a store from `path` (any supported format version)."""
    return Store.from_state(format.decode(fileio.read_bytes(path)), clock=clock)
