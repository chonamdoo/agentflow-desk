"""Request handling: `handle(graph, request) -> response`."""

from __future__ import annotations

from routes.bfs import fewest_hops
from routes.dijkstra import shortest_path
from routes.errors import BadRequestError, RoutesError
from routes.graph import Graph
from routes.registry import OPERATIONS, operation


def _field(request: dict, name: str) -> str:
    value = request.get(name)
    if not isinstance(value, str) or not value:
        raise BadRequestError(f"field {name!r} must be a non-empty string")
    return value


@operation("neighbors")
def _neighbors(graph: Graph, request: dict) -> dict:
    return {"ok": True, "neighbors": graph.neighbors(_field(request, "node"))}


@operation("degree")
def _degree(graph: Graph, request: dict) -> dict:
    return {"ok": True, "degree": graph.degree(_field(request, "node"))}


@operation("path")
def _path(graph: Graph, request: dict) -> dict:
    path = fewest_hops(graph, _field(request, "from"), _field(request, "to"))
    return {"ok": True, "hops": len(path) - 1, "path": path}


@operation("path_weighted")
def _path_weighted(graph: Graph, request: dict) -> dict:
    cost, path = shortest_path(graph, _field(request, "from"), _field(request, "to"))
    return {"ok": True, "cost": cost, "path": path}


def handle(graph: Graph, request: dict) -> dict:
    """Dispatch one request; errors become `{"ok": False, ...}` responses."""
    try:
        handler = OPERATIONS.get(request.get("op"))
        if handler is None:
            raise BadRequestError(f"unknown op {request.get('op')!r}")
        return handler(graph, request)
    except RoutesError as exc:
        return {"ok": False, "error": exc.code, "message": str(exc)}
