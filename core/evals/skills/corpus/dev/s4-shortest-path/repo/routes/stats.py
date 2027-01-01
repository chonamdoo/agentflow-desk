"""Summary numbers of a graph."""

from __future__ import annotations

from routes.bfs import component
from routes.graph import Graph


def components(graph: Graph) -> list[list[str]]:
    """The connected components, each sorted, ordered by their first node."""
    left = set(graph.nodes())
    out = []
    for name in graph.nodes():
        if name in left:
            members = component(graph, name)
            left -= members
            out.append(sorted(members))
    return out


def summary(graph: Graph) -> dict:
    """Node, edge and component counts."""
    return {"nodes": len(graph.nodes()), "edges": graph.edge_count(), "components": len(components(graph))}
