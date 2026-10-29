"""Weighted shortest paths."""

from __future__ import annotations

import heapq

from routes.errors import NoPathError
from routes.graph import Graph


def shortest_path(graph: Graph, source: str, target: str) -> tuple[float, list[str]]:
    """Dijkstra with (cost, path) heap entries for lexicographic tie-breaking."""
    graph.require(source)
    graph.require(target)
    heap = [(0.0, [source])]
    done: set[str] = set()
    while heap:
        cost, path = heapq.heappop(heap)
        node = path[-1]
        if node in done:
            continue
        if node == target:
            return cost, path
        done.add(node)
        for other in graph.neighbors(node):
            if other not in done:
                heapq.heappush(heap, (cost + graph.weight(node, other), path + [other]))
    raise NoPathError(f"no path from {source!r} to {target!r}")
