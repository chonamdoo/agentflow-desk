"""Ordering a resolved set of packages."""

from __future__ import annotations

import heapq

from depgraph.errors import ResolutionError
from depgraph.index import PackageIndex
from depgraph.version import Version


def dependencies(index: PackageIndex, solution: dict[str, Version]) -> dict[str, list[str]]:
    """name -> names it requires (within the solution), sorted."""
    return {name: sorted({r.name for r in index.requirements(name, version)}) for name, version in solution.items()}


def install_order(index: PackageIndex, solution: dict[str, Version]) -> list[str]:
    """Every package after the packages it requires; ties by name."""
    deps = dependencies(index, solution)
    waiting = {name: len(d) for name, d in deps.items()}
    users: dict[str, list[str]] = {name: [] for name in deps}
    for name, d in deps.items():
        for dep in d:
            users[dep].append(name)
    ready = [name for name, count in waiting.items() if count == 0]
    heapq.heapify(ready)
    order = []
    while ready:
        name = heapq.heappop(ready)
        order.append(name)
        for user in users[name]:
            waiting[user] -= 1
            if waiting[user] == 0:
                heapq.heappush(ready, user)
    if len(order) != len(deps):
        raise ResolutionError("dependency cycle among: " + ", ".join(sorted(n for n, c in waiting.items() if c)))
    return order
