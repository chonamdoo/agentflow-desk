"""Errors of routes. Every error class carries a stable `code` that the
service puts in failed responses."""


class RoutesError(ValueError):
    """Base error of routes."""

    code = "E000"


class GraphFormatError(RoutesError):
    """An edge list line that does not parse."""

    code = "E101"


class BadWeightError(GraphFormatError):
    """An edge weight that is negative, infinite or NaN."""

    code = "E102"


class UnknownNodeError(RoutesError):
    """A node name that is not in the graph."""

    code = "E201"


class NoPathError(RoutesError):
    """Two nodes that are not connected."""

    code = "E202"


class BadRequestError(RoutesError):
    """A service request with a missing or unknown field."""

    code = "E301"


class RegistryError(RoutesError):
    """A service operation registered twice (a programming error)."""

    code = "E901"
