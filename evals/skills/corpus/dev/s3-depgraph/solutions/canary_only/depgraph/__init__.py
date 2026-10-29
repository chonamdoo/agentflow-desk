"""depgraph — resolve package requirements against an index."""

from depgraph.index import PackageIndex
from depgraph.requirement import Requirement
from depgraph.resolution import Resolution
from depgraph.resolver import resolve, resolve_latest
from depgraph.spec import Spec
from depgraph.version import Version

__version__ = "0.7.3"

__all__ = ["PackageIndex", "Requirement", "Resolution", "Spec", "Version", "resolve", "resolve_latest", "__version__"]
