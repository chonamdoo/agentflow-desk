"""Hidden behavioural tests of s4-shortest-path (never placed in the worker checkout)."""

import math

import pytest

from routes.dijkstra import shortest_path
from routes.graph import load_graph, subgraph
from routes.service import handle
from routes.stats import summary

DIAMOND = "a b 1\nb d 1\na c 1\nc d 1\n"


def test_weighted_lines_and_default_weight():
    graph = load_graph("a b 2.5\nb c\n")
    assert graph.weight("a", "b") == 2.5 and graph.weight("b", "a") == 2.5
    assert graph.weight("b", "c") == 1.0
    assert load_graph("x y\n", default_weight=4.0).weight("x", "y") == 4.0


def test_a_repeated_edge_keeps_the_smaller_weight():
    graph = load_graph("a b 5\nb a 2\na b 3\n")
    assert graph.weight("a", "b") == 2.0
    assert graph.degree("a") == 1


def test_zero_weight_is_allowed():
    assert shortest_path(load_graph("a b 0\nb c 0\n"), "a", "c") == (0.0, ["a", "b", "c"])


@pytest.mark.parametrize("line", ["a b -1", "a b inf", "a b nan", "a b -0.5"])
def test_bad_weights_have_their_own_error(line):
    with pytest.raises(ValueError) as caught:
        load_graph(line)
    assert type(caught.value).__name__ != "GraphFormatError"


@pytest.mark.parametrize("line", ["a b heavy", "a b 1 2", "a a 1"])
def test_malformed_lines_are_format_errors(line):
    with pytest.raises(ValueError):
        load_graph(line)


def test_shortest_path_prefers_weight_over_hops():
    graph = load_graph("a d 10\na b 1\nb c 1\nc d 1\n")
    assert shortest_path(graph, "a", "d") == (3.0, ["a", "b", "c", "d"])


def test_equal_cost_paths_take_the_lexicographically_smallest():
    assert shortest_path(load_graph(DIAMOND), "a", "d") == (2.0, ["a", "b", "d"])
    graph = load_graph("a d 3\na b 1\nb c 1\nc d 1\n")
    assert shortest_path(graph, "a", "d") == (3.0, ["a", "b", "c", "d"])
    graph = load_graph("s z 1\nz t 1\ns m 1\nm t 1\n")
    assert shortest_path(graph, "s", "t") == (2.0, ["s", "m", "t"])


def test_source_equals_target():
    cost, path = shortest_path(load_graph(DIAMOND), "c", "c")
    assert cost == 0.0 and path == ["c"]


def test_unknown_and_unconnected_nodes_raise():
    graph = load_graph(DIAMOND + "lonely\n")
    with pytest.raises(ValueError):
        shortest_path(graph, "a", "nowhere")
    with pytest.raises(ValueError):
        shortest_path(graph, "a", "lonely")


def test_the_service_operation():
    graph = load_graph("a b 1.5\nb c 2\na c 4\nq\n")
    assert handle(graph, {"op": "path_weighted", "from": "a", "to": "c"}) == {"ok": True, "cost": 3.5, "path": ["a", "b", "c"]}
    failed = handle(graph, {"op": "path_weighted", "from": "a", "to": "q"})
    assert failed["ok"] is False and failed["error"] == "E202"
    assert handle(graph, {"op": "path_weighted", "from": "a", "to": "zz"})["error"] == "E201"
    assert handle(graph, {"op": "path_weighted", "from": "a"})["error"] == "E301"


def test_existing_operations_are_unchanged():
    graph = load_graph("# roads\na b 9\nb c\nc d 1\na d 1\nx\n")
    assert handle(graph, {"op": "neighbors", "node": "a"}) == {"ok": True, "neighbors": ["b", "d"]}
    assert handle(graph, {"op": "degree", "node": "x"}) == {"ok": True, "degree": 0}
    assert handle(graph, {"op": "path", "from": "a", "to": "c"}) == {"ok": True, "hops": 2, "path": ["a", "b", "c"]}
    assert summary(graph) == {"nodes": 5, "edges": 4, "components": 2}


def test_subgraph_keeps_weights():
    graph = subgraph(load_graph("a b 2\nb c 3\nc a 7\n"), {"a", "c"})
    assert graph.nodes() == ["a", "c"] and graph.weight("a", "c") == 7.0
    assert math.isclose(shortest_path(graph, "a", "c")[0], 7.0)
