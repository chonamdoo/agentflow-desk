"""The undirected weighted graph and its edge list loader."""

from __future__ import annotations

import math

from routes.errors import BadWeightError, GraphFormatError, NoPathError, UnknownNodeError


class Graph:
    """An undirected graph of named nodes with a weight per edge."""

    def __init__(self) -> None:
        self._adjacent: dict[str, dict[str, float]] = {}

    def add_node(self, name: str) -> None:
        self._adjacent.setdefault(name, {})

    def add_edge(self, a: str, b: str, *, weight: float = 1.0) -> None:
        if a == b:
            raise GraphFormatError(f"self loop on {a!r}")
        if not math.isfinite(weight) or weight < 0:
            raise BadWeightError(f"bad weight {weight!r} on {a!r}-{b!r}")
        self.add_node(a)
        self.add_node(b)
        weight = min(weight, self._adjacent[a].get(b, weight))
        self._adjacent[a][b] = weight
        self._adjacent[b][a] = weight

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

    def weight(self, a: str, b: str) -> float:
        self.require(a)
        self.require(b)
        if b not in self._adjacent[a]:
            raise NoPathError(f"no edge {a!r}-{b!r}")
        return self._adjacent[a][b]

    def edge_count(self) -> int:
        return sum(len(n) for n in self._adjacent.values()) // 2


def _tokens(lineno: int, line: str) -> list[str]:
    tokens = line.split()
    if len(tokens) not in (1, 2, 3):
        raise GraphFormatError(f"line {lineno}: expected 'a b [weight]' or a lone node, got {line!r}")
    return tokens


def _weight(lineno: int, token: str) -> float:
    try:
        return float(token)
    except ValueError:
        raise GraphFormatError(f"line {lineno}: not a weight: {token!r}") from None


def load_graph(text: str, *, default_weight: float = 1.0) -> Graph:
    """Load an edge list: one `a b [weight]` edge or one lone `a` node per line.

    Blank lines and lines starting with `#` are ignored. Edges without a
    weight get `default_weight`; a repeated edge keeps the smaller weight.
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
            weight = _weight(lineno, tokens[2]) if len(tokens) == 3 else default_weight
            graph.add_edge(tokens[0], tokens[1], weight=weight)
    return graph


def subgraph(graph: Graph, keep: set[str]) -> Graph:
    """The graph induced by the nodes in `keep`, weights included."""
    out = Graph()
    for name in graph.nodes():
        if name in keep:
            out.add_node(name)
            for other in graph.neighbors(name):
                if other in keep and name < other:
                    out.add_edge(name, other, weight=graph.weight(name, other))
    return out
