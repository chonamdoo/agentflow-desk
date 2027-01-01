# Copied from buildgraph 3.2 (platform team). Keep identical to upstream.
"""A dependency graph of build nodes (targets and files)."""

from __future__ import annotations

from collections import deque
from collections.abc import Iterable


class CycleError(ValueError):
    """The graph has a dependency cycle."""


class DepGraph:
    """``add(node, deps)`` records that ``node`` is built from ``deps``."""

    def __init__(self) -> None:
        self._deps: dict[str, set[str]] = {}
        self._dependents: dict[str, set[str]] = {}

    def add(self, node: str, deps: Iterable[str] = ()) -> None:
        self._deps.setdefault(node, set())
        self._dependents.setdefault(node, set())
        for dep in deps:
            self._deps.setdefault(dep, set())
            self._dependents.setdefault(dep, set())
            self._deps[node].add(dep)
            self._dependents[dep].add(node)

    def __contains__(self, node: str) -> bool:
        return node in self._deps

    def nodes(self) -> list[str]:
        return sorted(self._deps)

    def deps_of(self, node: str) -> set[str]:
        """What ``node`` is built from directly."""
        return set(self._deps.get(node, ()))

    def dependents_of(self, node: str) -> set[str]:
        """What is built directly from ``node``."""
        return set(self._dependents.get(node, ()))

    def walk(self, starts: Iterable[str], *, up: bool = True) -> list[str]:
        """Every node reachable from ``starts`` (included), following
        dependents (``up=True``) or dependencies (``up=False``), breadth
        first, each node once. Unknown start nodes are kept as they are."""
        edges = self._dependents if up else self._deps
        queue = deque(sorted(set(starts)))
        seen: set[str] = set()
        order: list[str] = []
        while queue:
            node = queue.popleft()
            if node in seen:
                continue
            seen.add(node)
            order.append(node)
            queue.extend(sorted(edges.get(node, ())))
        return order

    def topo_order(self) -> list[str]:
        """All nodes, every node after its dependencies; ties by name."""
        remaining = {node: len(deps) for node, deps in self._deps.items()}
        ready = sorted(node for node, count in remaining.items() if count == 0)
        order: list[str] = []
        while ready:
            node = ready.pop(0)
            order.append(node)
            for dependent in sorted(self._dependents[node]):
                remaining[dependent] -= 1
                if remaining[dependent] == 0:
                    ready.append(dependent)
            ready.sort()
        if len(order) != len(self._deps):
            raise CycleError("dependency cycle among: " + ", ".join(sorted(set(self._deps) - set(order))))
        return order

    def transitive_dependents(self, nodes: Iterable[str]) -> set[str]:
        """Everything built (directly or not) from ``nodes``."""
        out: set[str] = set()
        todo = list(nodes)
        while todo:
            for dependent in self._dependents.get(todo.pop(), ()):
                if dependent not in out:
                    out.add(dependent)
                    todo.append(dependent)
        return out
