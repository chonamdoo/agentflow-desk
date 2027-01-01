"""Dependency-graph algorithms over a JobRegistry."""

from __future__ import annotations

import heapq

from jobsched.errors import CycleError
from jobsched.registry import JobRegistry


def topo_order(registry: JobRegistry) -> list[str]:
    """All job names, dependencies first; ties broken by priority then name."""
    registry.validate()
    indegree = {job.name: len(job.deps) for job in registry}
    ready = [registry.get(n).sort_key for n, d in indegree.items() if d == 0]
    heapq.heapify(ready)
    order: list[str] = []
    while ready:
        _, name = heapq.heappop(ready)
        order.append(name)
        for dependent in registry.dependents(name):
            indegree[dependent] -= 1
            if indegree[dependent] == 0:
                heapq.heappush(ready, registry.get(dependent).sort_key)
    if len(order) != len(registry):
        raise CycleError(find_cycle(registry, {n for n, d in indegree.items() if d > 0}))
    return order


def find_cycle(registry: JobRegistry, stuck: set[str]) -> list[str]:
    """One cycle through the `stuck` jobs (each has a stuck dependency),
    rotated to start at its smallest name and closed with that name."""
    path: list[str] = []
    seen: dict[str, int] = {}
    current = min(stuck)
    while current not in seen:
        seen[current] = len(path)
        path.append(current)
        current = min(d for d in registry.get(current).deps if d in stuck)
    cycle = path[seen[current]:]
    start = cycle.index(min(cycle))
    cycle = cycle[start:] + cycle[:start]
    return cycle + [cycle[0]]


def depth(registry: JobRegistry, name: str) -> int:
    """Length of the longest dependency chain below `name` (0 for no deps)."""
    memo: dict[str, int] = {}
    order = topo_order(registry)
    for current in order:
        deps = registry.get(current).deps
        memo[current] = 1 + max((memo[d] for d in deps), default=-1)
    return memo[registry.get(name).name]
