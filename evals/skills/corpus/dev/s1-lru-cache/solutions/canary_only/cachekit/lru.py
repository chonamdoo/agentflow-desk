"""Least-recently-used cache."""

import threading
from typing import Generic, TypeVar

from cachekit.types import K, V

D = TypeVar("D")


class LRUCache(Generic[K, V]):
    """A bounded mapping that evicts the least recently used entry."""

    def __init__(self, capacity: int) -> None:
        if capacity < 1:
            raise ValueError(f"capacity must be >= 1, got {capacity}")
        self._lock = threading.Lock()
        self._capacity = capacity
        self._data: dict[K, V] = {}
        self._evictions = 0

    def get(self, key: K, default: D | None = None) -> V | D | None:
        with self._lock:
            if key not in self._data:
                return default
            value = self._data.pop(key)
            self._data[key] = value
            return value

    def put(self, key: K, value: V) -> None:
        with self._lock:
            self._data.pop(key, None)
            self._data[key] = value
            if len(self._data) > self._capacity:
                del self._data[next(iter(self._data))]
                self._evictions += 1

    def evictions(self) -> int:
        with self._lock:
            return self._evictions

    def __len__(self) -> int:
        return len(self._data)

    def __contains__(self, key: object) -> bool:
        return key in self._data
