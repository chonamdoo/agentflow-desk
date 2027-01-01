"""Pick one version per package so that every requirement holds."""

from __future__ import annotations

from collections import deque

from depgraph.errors import ResolutionError
from depgraph.index import PackageIndex
from depgraph.requirement import Requirement
from depgraph.spec import Spec
from depgraph.version import Version


def _roots(roots: list[str | Requirement]) -> list[Requirement]:
    return [r if isinstance(r, Requirement) else Requirement.parse(r) for r in roots]


def resolve_latest(index: PackageIndex, roots: list[str | Requirement]) -> dict[str, Version]:
    """Greedy resolution: breadth-first from the roots, each package gets the
    newest version allowed by the constraints known when it is first reached.

    A constraint that arrives after its package was chosen and excludes the
    chosen version is an error — the resolver never revisits a choice.
    """
    chosen: dict[str, Version] = {}
    constraints: dict[str, Spec] = {}
    queue: deque[tuple[str, Requirement]] = deque(("<root>", r) for r in _roots(roots))
    while queue:
        requirer, req = queue.popleft()
        constraints[req.name] = constraints.get(req.name, Spec()) & req.spec
        if req.name in chosen:
            if not req.spec.contains(chosen[req.name]):
                raise ResolutionError(
                    f"{requirer} requires {req}, but {req.name} {chosen[req.name]} was already chosen")
            continue
        candidates = [v for v in index.versions(req.name) if constraints[req.name].contains(v)]
        if not candidates:
            raise ResolutionError(f"no version of {req.name} satisfies {constraints[req.name]}")
        chosen[req.name] = candidates[0]
        label = f"{req.name} {candidates[0]}"
        queue.extend((label, dep) for dep in index.requirements(req.name, candidates[0]))
    return chosen
