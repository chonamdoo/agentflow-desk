"""Unweighted shortest paths (fewest edges)."""

from __future__ import annotations

from collections import deque

from routes.errors import NoPathError
from routes.graph import Graph


def fewest_hops(graph: Graph, source: str, target: str) -> list[str]:
    """The path with the fewest edges; ties go to the lexicographically
    smallest path. Raises NoPathError when the nodes are not connected."""
    graph.require(source)
    graph.require(target)
    queue = deque([[source]])
    seen = {source}
    while queue:
        path = queue.popleft()
        node = path[-1]
        if node == target:
            return path
        for other in graph.neighbors(node):
            if other not in seen:
                seen.add(other)
                queue.append(path + [other])
    raise NoPathError(f"no path from {source!r} to {target!r}")


def component(graph: Graph, start: str) -> set[str]:
    """Every node reachable from `start`."""
    graph.require(start)
    seen = {start}
    queue = deque([start])
    while queue:
        node = queue.popleft()
        for other in graph.neighbors(node):
            if other not in seen:
                seen.add(other)
                queue.append(other)
    return seen
