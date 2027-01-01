"""The package index."""

from __future__ import annotations

import json
from pathlib import Path

from depgraph.errors import UnknownPackageError
from depgraph.requirement import Requirement, normalise
from depgraph.version import Version


class PackageIndex:
    """name -> version -> requirements of that version."""

    def __init__(self, packages: dict[str, dict[str, list[str]]]):
        self._packages: dict[str, dict[Version, tuple[Requirement, ...]]] = {}
        for name, versions in packages.items():
            parsed = {Version.parse(v): tuple(Requirement.parse(r) for r in reqs) for v, reqs in versions.items()}
            self._packages[normalise(name)] = parsed

    @classmethod
    def load(cls, path: str | Path) -> "PackageIndex":
        return cls(json.loads(Path(path).read_text(encoding="utf-8")))

    def __contains__(self, name: object) -> bool:
        return isinstance(name, str) and normalise(name) in self._packages

    def names(self) -> list[str]:
        return sorted(self._packages)

    def versions(self, name: str) -> list[Version]:
        """All versions of `name`, newest first."""
        try:
            return sorted(self._packages[normalise(name)], reverse=True)
        except KeyError:
            raise UnknownPackageError(f"unknown package {name!r}") from None

    def requirements(self, name: str, version: Version) -> tuple[Requirement, ...]:
        """What `name` at `version` requires, in the order the index lists it."""
        versions = self._packages.get(normalise(name))
        if versions is None:
            raise UnknownPackageError(f"unknown package {name!r}")
        if version not in versions:
            raise UnknownPackageError(f"{name} has no version {version}")
        return versions[version]
