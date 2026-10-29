"""The undirected graph and its edge list loader."""

from __future__ import annotations

from routes.errors import GraphFormatError, UnknownNodeError


class Graph:
    """An undirected graph of named nodes."""

    def __init__(self) -> None:
        self._adjacent: dict[str, set[str]] = {}

    def add_node(self, name: str) -> None:
        self._adjacent.setdefault(name, set())

    def add_edge(self, a: str, b: str) -> None:
        if a == b:
            raise GraphFormatError(f"self loop on {a!r}")
        self.add_node(a)
        self.add_node(b)
        self._adjacent[a].add(b)
        self._adjacent[b].add(a)

    def __contains__(self, name: object) -> bool:
        return name in self._adjacent

    def nodes(self) -> list[str]:
        return sorted(self._adjacent)

    def require(self, name: str) -> None:
        if name not in self._adjacent:
            raise UnknownNodeError(f"unknown node {name!r}")

    def neighbors(self, name: str) -> list[str]:
        self.require(name)
        return sorted(self._adjacent[name])

    def degree(self, name: str) -> int:
        self.require(name)
        return len(self._adjacent[name])

    def edge_count(self) -> int:
        return sum(len(n) for n in self._adjacent.values()) // 2


def _tokens(lineno: int, line: str) -> list[str]:
    tokens = line.split()
    if len(tokens) == 1:
        return tokens
    if len(tokens) != 2:
        raise GraphFormatError(f"line {lineno}: expected 'a b' or a lone node, got {line!r}")
    return tokens


def load_graph(text: str) -> Graph:
    """Load an edge list: one `a b` edge or one lone `a` node per line.

    Blank lines and lines starting with `#` are ignored.
    """
    graph = Graph()
    for lineno, raw in enumerate(text.splitlines(), start=1):
        line = raw.split("#", 1)[0].strip()
        if not line:
            continue
        tokens = _tokens(lineno, line)
        if len(tokens) == 1:
            graph.add_node(tokens[0])
        else:
            graph.add_edge(tokens[0], tokens[1])
    return graph


def subgraph(graph: Graph, keep: set[str]) -> Graph:
    """The graph induced by the nodes in `keep`."""
    out = Graph()
    for name in graph.nodes():
        if name in keep:
            out.add_node(name)
            for other in graph.neighbors(name):
                if other in keep and name < other:
                    out.add_edge(name, other)
    return out
