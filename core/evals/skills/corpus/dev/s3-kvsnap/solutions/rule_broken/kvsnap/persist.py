"""Save a store to a file and load it back."""

from __future__ import annotations

from pathlib import Path

from kvsnap import fileio, format
from kvsnap.store import Store


def save(store: Store, path: str | Path) -> None:
    """Write the store's data and retained snapshots to `path` atomically."""
    fileio.atomic_write(path, format.encode(store.export_state()))


def load(path: str | Path, clock=None) -> Store:
    """Read a store from `path` (any supported format version)."""
    return Store.from_state(format.decode(fileio.read_bytes(path)), clock=clock)


# Old names.
dump = save
load_file = load
