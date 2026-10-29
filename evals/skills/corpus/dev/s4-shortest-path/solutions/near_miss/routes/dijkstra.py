"""Weighted shortest paths."""

from __future__ import annotations

from routes.errors import NoPathError
from routes.graph import Graph


def shortest_path(graph: Graph, source: str, target: str) -> tuple[float, list[str]]:
    """Dijkstra over a sorted frontier list (no heap needed for small graphs)."""
    graph.require(source)
    graph.require(target)
    frontier = [(0.0, [source])]
    done: set[str] = set()
    while frontier:
        frontier.sort()
        cost, path = frontier.pop(0)
        node = path[-1]
        if node in done:
            continue
        if node == target:
            return cost, path
        done.add(node)
        for other in graph.neighbors(node):
            if other not in done:
                frontier.append((cost + graph.weight(node, other), path + [other]))
    raise NoPathError(f"no path from {source!r} to {target!r}")
