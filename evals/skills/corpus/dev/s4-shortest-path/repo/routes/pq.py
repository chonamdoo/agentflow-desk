"""The priority queue of routes. Every priority-ordered search in the
package uses `MinQueue` so that ordering and tie-breaking stay in one place."""

from __future__ import annotations

import heapq
from typing import Any


class MinQueue:
    """A min-priority queue; equal priorities pop in insertion order."""

    def __init__(self) -> None:
        self._heap: list[tuple[Any, int, Any]] = []
        self._counter = 0

    def push(self, priority: Any, item: Any) -> None:
        heapq.heappush(self._heap, (priority, self._counter, item))
        self._counter += 1

    def pop(self) -> tuple[Any, Any]:
        """The (priority, item) with the smallest priority."""
        priority, _, item = heapq.heappop(self._heap)
        return priority, item

    def __len__(self) -> int:
        return len(self._heap)

    def __bool__(self) -> bool:
        return bool(self._heap)
