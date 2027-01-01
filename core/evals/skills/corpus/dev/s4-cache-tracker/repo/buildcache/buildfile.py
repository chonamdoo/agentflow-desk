"""Parse a Buildfile.

One target per line: ``<target>: <dep> <dep> ... [| <command>]``. A dep
that is not itself a target is a source file (a path relative to the
project root). ``#`` starts a comment.
"""

from __future__ import annotations

from dataclasses import dataclass

from buildcache.graph import DepGraph
from buildcache.paths import PathError, canon


class BuildfileError(ValueError):
    """A Buildfile that cannot be used."""


@dataclass(frozen=True)
class Target:
    name: str
    deps: tuple[str, ...]
    command: str = ""


@dataclass(frozen=True)
class Buildfile:
    targets: dict[str, Target]

    def sources(self) -> list[str]:
        """Every dep that is not a target, sorted."""
        return sorted({d for t in self.targets.values() for d in t.deps if d not in self.targets})


def _dep(token: str, number: int) -> str:
    try:
        return canon(token)
    except PathError as exc:
        raise BuildfileError(f"line {number}: {exc}") from None


def parse_buildfile(text: str) -> Buildfile:
    targets: dict[str, Target] = {}
    for number, raw in enumerate(text.splitlines(), 1):
        line = raw.split("#", 1)[0].strip()
        if not line:
            continue
        head, sep, rest = line.partition(":")
        if not sep or not head.strip():
            raise BuildfileError(f"line {number}: expected '<target>: <deps>'")
        name = head.strip()
        if name in targets:
            raise BuildfileError(f"line {number}: target {name!r} defined twice")
        deps_text, _, command = rest.partition("|")
        targets[name] = Target(name, tuple(_dep(t, number) for t in deps_text.split()), command.strip())
    return Buildfile(targets)


def to_graph(buildfile: Buildfile) -> DepGraph:
    graph = DepGraph()
    for target in buildfile.targets.values():
        graph.add(target.name, target.deps)
    graph.topo_order()  # raises CycleError early
    return graph
