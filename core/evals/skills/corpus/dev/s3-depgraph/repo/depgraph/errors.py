"""Errors of depgraph."""


class DepgraphError(ValueError):
    """Base error of depgraph."""


class InvalidVersionError(DepgraphError):
    """A version string is not 1-3 dot-separated non-negative integers."""


class InvalidSpecError(DepgraphError):
    """A version specifier does not parse."""


class InvalidRequirementError(DepgraphError):
    """A requirement string does not parse."""


class UnknownPackageError(DepgraphError):
    """The index has no package of that name."""


class ResolutionError(DepgraphError):
    """No set of versions satisfies every requirement."""
