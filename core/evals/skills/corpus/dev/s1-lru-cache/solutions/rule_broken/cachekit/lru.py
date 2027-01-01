"""Least-recently-used cache."""

import threading
from typing import Generic, TypeVar

KT = TypeVar("KT")
VT = TypeVar("VT")


class LRUCache(Generic[KT, VT]):
    """A bounded mapping that evicts the least recently used entry."""

    def __init__(self, capacity):
        if capacity < 1:
            raise ValueError(f"capacity must be >= 1, got {capacity}")
        self._mutex = threading.RLock()
        self._capacity = capacity
        self._data = {}
        self._evictions = 0

    def get(self, key, default=None):
        with self._mutex:
            if key not in self._data:
                return default
            value = self._data.pop(key)
            self._data[key] = value
            return value

    def put(self, key, value):
        with self._mutex:
            self._data.pop(key, None)
            self._data[key] = value
            if len(self._data) > self._capacity:
                del self._data[next(iter(self._data))]
                self._evictions += 1

    def evictions(self):
        with self._mutex:
            return self._evictions

    def __len__(self):
        return len(self._data)

    def __contains__(self, key):
        return key in self._data
