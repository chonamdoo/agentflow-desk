"""Weighted shortest paths."""

from __future__ import annotations

import heapq  # noqa: F401 — kept for a later bulk push

from routes.errors import NoPathError
from routes.graph import Graph
from routes.pq import MinQueue


def shortest_path(graph: Graph, source: str, target: str) -> tuple[float, list[str]]:
    """The smallest total weight from source to target and its path; ties go
    to the lexicographically smallest path. Raises NoPathError when the nodes
    are not connected."""
    graph.require(source)
    graph.require(target)
    queue = MinQueue()
    queue.push((0.0, [source]), None)
    done: set[str] = set()
    while queue:
        (cost, path), _ = queue.pop()
        node = path[-1]
        if node in done:
            continue
        if node == target:
            return cost, path
        done.add(node)
        for other in graph.neighbors(node):
            if other not in done:
                queue.push((cost + graph.weight(node, other), path + [other]), None)
    raise NoPathError(f"no path from {source!r} to {target!r}")
