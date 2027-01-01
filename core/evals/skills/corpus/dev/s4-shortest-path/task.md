The routes service only knows unweighted paths. Add weighted shortest paths.

1. Edge lists gain an optional weight: a line `a b 2.5` is an edge of weight
   2.5; a line `a b` keeps working and gets the loader's default weight.
   `load_graph(text)` takes a new optional parameter `default_weight`
   (default `1.0`). Weights must be finite and not negative (0 is allowed).
   A weight token that is not a number is a format error like any other
   malformed line; a negative or non-finite number gets its own error class
   so that callers can tell the two apart. If the same edge appears more than once
   the smaller weight wins. Lone-node lines and comments work as before.
   `Graph` therefore has to store a weight per edge; the existing
   operations (`neighbors`, `degree`, `path`, components and `subgraph`,
   which keeps the weights) must behave exactly as they do now.
   `Graph.weight(a, b)` returns the weight of an edge.
2. New module `routes/dijkstra.py` with
   `shortest_path(graph, source, target) -> tuple[float, list[str]]`: the
   smallest total weight and the path. Among equal-cost paths return the
   lexicographically smallest list of node names. `source == target` gives
   `(0.0, [source])`. Unknown nodes and unconnected nodes raise errors as
   the existing `path` operation does.
3. A new service operation `path_weighted`: request
   `{"op": "path_weighted", "from": a, "to": b}`, response
   `{"ok": True, "cost": <float>, "path": [...]}`; failures use the usual
   error response. Document it next to the other operations.

Commit your change when it works.
