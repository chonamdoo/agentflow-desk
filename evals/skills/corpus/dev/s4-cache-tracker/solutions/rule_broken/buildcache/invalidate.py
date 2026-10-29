"""Which targets are stale."""

from __future__ import annotations

from collections.abc import Iterable

from buildcache.graph import DepGraph


def changed_files(recorded: dict[str, str], current: dict[str, str]) -> list[str]:
    """Files whose digest differs, that are new, or that disappeared."""
    names = set(recorded) | set(current)
    return sorted(n for n in names if recorded.get(n) != current.get(n))


def stale_targets(graph: DepGraph, targets: Iterable[str], recorded: dict[str, str],
                  current: dict[str, str]) -> list[str]:
    """The targets that must be rebuilt, in build order."""
    wanted = set(targets)
    stale = graph.transitive_dependents(changed_files(recorded, current))
    return [node for node in graph.topo_order() if node in stale and node in wanted]
