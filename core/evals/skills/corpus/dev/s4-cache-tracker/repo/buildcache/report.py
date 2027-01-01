"""Explain why targets are stale."""

from __future__ import annotations

from buildcache.graph import DepGraph


def causes(graph: DepGraph, target: str, changed: list[str]) -> list[str]:
    """The changed files ``target`` (transitively) depends on."""
    reachable = set(graph.walk([target], up=False))
    return [path for path in changed if path in reachable]


def explain(graph: DepGraph, stale: list[str], changed: list[str]) -> str:
    lines = []
    for target in stale:
        because = causes(graph, target, changed)
        lines.append(f"{target}: {', '.join(because) if because else 'unknown cause'}")
    return "\n".join(lines)
