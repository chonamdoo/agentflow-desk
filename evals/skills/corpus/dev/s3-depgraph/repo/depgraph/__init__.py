"""depgraph — resolve package requirements against an index."""

from depgraph.index import PackageIndex
from depgraph.requirement import Requirement
from depgraph.resolver import resolve_latest
from depgraph.spec import Spec
from depgraph.version import Version

__version__ = "0.7.2"

__all__ = ["PackageIndex", "Requirement", "Spec", "Version", "resolve_latest", "__version__"]
