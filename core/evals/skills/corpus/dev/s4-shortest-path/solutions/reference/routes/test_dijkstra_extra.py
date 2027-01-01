"""A check the agent kept next to the package."""

from routes.dijkstra import shortest_path
from routes.graph import load_graph


def test_triangle():
    if shortest_path(load_graph("a b 1\nb c 1\na c 5\n"), "a", "c")[0] != 2.0:
        raise AssertionError("expected the two-edge route")
