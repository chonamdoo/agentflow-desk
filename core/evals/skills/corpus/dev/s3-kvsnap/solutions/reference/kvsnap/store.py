"""The store."""

from __future__ import annotations

import copy
import json
import threading
from dataclasses import dataclass
from typing import Any, Iterator

from kvsnap.clock import SystemClock
from kvsnap.constants import DEFAULT_MAX_SNAPSHOTS, KEY_FORBIDDEN
from kvsnap.errors import InvalidKeyError, InvalidValueError, MissingKeyError, UnknownSnapshotError
from kvsnap.snapshot import Snapshot

_MISSING = object()


@dataclass(frozen=True)
class Entry:
    value: Any
    expires_at: float | None = None


def _check_key(key: object) -> str:
    if not isinstance(key, str) or not key or any(ch in KEY_FORBIDDEN for ch in key):
        raise InvalidKeyError(f"bad key: {key!r}")
    return key


def _check_value(value: Any) -> Any:
    try:
        json.dumps(value, allow_nan=False)
    except (TypeError, ValueError):
        raise InvalidValueError(f"not JSON-representable: {value!r}") from None
    return copy.deepcopy(value)


class Store:
    """Thread-safe key-value store. Every change of `_data` or `_snapshots` holds `_lock`."""

    def __init__(self, clock=None, max_snapshots: int = DEFAULT_MAX_SNAPSHOTS):
        self._lock = threading.RLock()
        self._clock = clock if clock is not None else SystemClock()
        self._data: dict[str, Entry] = {}
        self._snapshots: dict[int, Snapshot] = {}
        self._seq = 0
        self._next_snapshot = 1
        self.max_snapshots = max_snapshots

    # --- reads -------------------------------------------------------------------

    def _live(self, entry: Entry) -> bool:
        return entry.expires_at is None or entry.expires_at > self._clock.now()

    def get(self, key: str, default: Any = _MISSING) -> Any:
        entry = self._data.get(key)
        if entry is not None and self._live(entry):
            return copy.deepcopy(entry.value)
        if default is _MISSING:
            raise MissingKeyError(key)
        return default

    def __contains__(self, key: object) -> bool:
        entry = self._data.get(key) if isinstance(key, str) else None
        return entry is not None and self._live(entry)

    def keys(self) -> list[str]:
        return sorted(k for k, e in self._data.items() if self._live(e))

    def items(self) -> Iterator[tuple[str, Any]]:
        for key in self.keys():
            yield key, self.get(key)

    def __len__(self) -> int:
        return len(self.keys())

    @property
    def seq(self) -> int:
        """Change counter: +1 for every set, delete, restore and purge that removed keys."""
        return self._seq

    def ttl(self, key: str) -> float | None:
        """Seconds until `key` expires, or None if it never does."""
        if key not in self:
            raise MissingKeyError(key)
        expires = self._data[key].expires_at
        return None if expires is None else expires - self._clock.now()

    # --- writes ------------------------------------------------------------------

    def set(self, key: str, value: Any, *, ttl: float | None = None) -> None:
        _check_key(key)
        stored = _check_value(value)
        if ttl is not None and ttl <= 0:
            raise InvalidValueError("ttl must be positive")
        expires = None if ttl is None else self._clock.now() + ttl
        with self._lock:
            self._data[key] = Entry(stored, expires)
            self._seq += 1

    def delete(self, key: str) -> None:
        with self._lock:
            if key not in self:
                raise MissingKeyError(key)
            del self._data[key]
            self._seq += 1

    def purge_expired(self) -> int:
        """Drop expired entries; returns how many were dropped."""
        with self._lock:
            dead = [k for k, e in self._data.items() if not self._live(e)]
            for key in dead:
                self._data.pop(key)
            if dead:
                self._seq += 1
            return len(dead)

    # --- snapshots ---------------------------------------------------------------

    def snapshot(self) -> Snapshot:
        """Freeze the live keys. Only the newest `max_snapshots` are retained."""
        with self._lock:
            snap = Snapshot(self._next_snapshot, self._seq, self._clock.now(), dict(self.items()))
            self._snapshots[snap.id] = snap
            self._next_snapshot += 1
            while len(self._snapshots) > self.max_snapshots:
                self._snapshots.pop(min(self._snapshots))
            return snap

    def snapshots(self) -> list[Snapshot]:
        return [self._snapshots[i] for i in sorted(self._snapshots)]

    def get_snapshot(self, snapshot_id: int) -> Snapshot:
        snap = self._snapshots.get(snapshot_id)
        if snap is None:
            raise UnknownSnapshotError(f"no snapshot {snapshot_id}")
        return snap

    def prune_snapshots(self, keep: int) -> list[int]:
        """Drop all but the newest `keep` snapshots; returns the dropped ids, ascending."""
        if keep < 0:
            raise InvalidValueError("keep must be >= 0")
        with self._lock:
            ids = sorted(self._snapshots)
            dropped = ids[:max(len(ids) - keep, 0)]
            for snapshot_id in dropped:
                del self._snapshots[snapshot_id]
            return dropped

    def restore(self, snapshot_id: int) -> None:
        """Replace the contents with a snapshot's. Restored keys have no TTL."""
        snap = self.get_snapshot(snapshot_id)
        with self._lock:
            self._data = {k: Entry(copy.deepcopy(v)) for k, v in snap.data.items()}
            self._seq += 1

    # --- state for persistence ---------------------------------------------------

    def export_state(self) -> dict[str, Any]:
        """The persistent state: change counter, every entry (expired ones included) and snapshots."""
        with self._lock:
            data = {k: [copy.deepcopy(e.value), e.expires_at] for k, e in sorted(self._data.items())}
            snapshots = [{"id": s.id, "seq": s.seq, "taken_at": s.taken_at, "data": copy.deepcopy(dict(s.data))}
                         for s in self.snapshots()]
            return {"seq": self._seq, "data": data, "snapshots": snapshots}

    @classmethod
    def from_state(cls, state: dict[str, Any], clock=None) -> "Store":
        store = cls(clock=clock)
        with store._lock:
            store._data = {k: Entry(v, exp) for k, (v, exp) in state["data"].items()}
            store._seq = state["seq"]
            for item in state.get("snapshots", []):
                snap = Snapshot(item["id"], item["seq"], item["taken_at"], item["data"])
                store._snapshots[snap.id] = snap
            store._next_snapshot = max(store._snapshots, default=0) + 1
        return store
