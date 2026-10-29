"""Pick one version per package so that every requirement holds."""

from __future__ import annotations

from dataclasses import dataclass

from depgraph.errors import ResolutionError
from depgraph.index import PackageIndex
from depgraph.requirement import Requirement
from depgraph.resolution import ROOT, Resolution
from depgraph.spec import Spec
from depgraph.version import Version


def _roots(roots: list[str | Requirement]) -> list[Requirement]:
    return [r if isinstance(r, Requirement) else Requirement.parse(r) for r in roots]


@dataclass(frozen=True, slots=True)
class _State:
    """One node of the search: choices so far and the requirements still to process."""

    chosen: dict[str, Version]
    specs: dict[str, Spec]
    parents: dict[str, frozenset[str]]
    queue: tuple[tuple[str, Requirement], ...]


def _advance(index: PackageIndex, state: _State) -> tuple[str, object]:
    """Process requirements until a decision is needed.

    Returns ("done", state), ("fail", message) or ("choose", [child states, newest first]).
    """
    chosen, specs, parents = dict(state.chosen), dict(state.specs), dict(state.parents)
    queue = list(state.queue)
    while queue:
        requirer, req = queue.pop(0)
        specs[req.name] = specs.get(req.name, Spec()) & req.spec
        parents[req.name] = parents.get(req.name, frozenset()) | {requirer}
        if req.name in chosen:
            if not req.spec.contains(chosen[req.name]):
                return "fail", f"{requirer} requires {req}, which excludes {req.name} {chosen[req.name]}"
            continue
        candidates = [v for v in index.versions(req.name) if specs[req.name].contains(v)]
        if not candidates:
            return "fail", f"no version of {req.name} satisfies {specs[req.name]}"
        children = []
        for version in candidates:
            deps = tuple((req.name, dep) for dep in index.requirements(req.name, version))
            children.append(_State({**chosen, req.name: version}, specs, parents, tuple(queue) + deps))
        return "choose", children
    return "done", _State(chosen, specs, parents, ())


class _Search:
    """Depth-first search over the decisions."""

    def __init__(self, index: PackageIndex):
        self.index = index
        self.failure = "nothing to resolve"

    def run(self, state: _State) -> _State | None:
        kind, value = _advance(self.index, state)
        if kind == "done":
            return value
        if kind == "fail":
            self.failure = value
            return None
        for child in value:
            found = self.run(child)
            if found is not None:
                return found
        return None


def resolve(index: PackageIndex, roots: list[str | Requirement]) -> Resolution:
    """Backtracking resolution (depth-first search over the decisions)."""
    search = _Search(index)
    found = search.run(_State({}, {}, {}, tuple((ROOT, r) for r in _roots(roots))))
    if found is None:
        raise ResolutionError(f"no solution: {search.failure}")
    return Resolution(dict(sorted(found.chosen.items())),
                      {name: tuple(sorted(found.parents[name])) for name in sorted(found.chosen)})


def resolve_latest(index: PackageIndex, roots: list[str | Requirement]) -> dict[str, Version]:
    """The chosen versions of `resolve` as a plain dict."""
    return dict(resolve(index, roots).versions)
