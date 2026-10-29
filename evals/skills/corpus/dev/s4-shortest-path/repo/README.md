# routes

A tiny routing service over an undirected graph. The graph is loaded from
an edge list (`routes.graph.load_graph`), and requests are plain dicts
handled by `routes.service.handle`. The operations and their request and
response shapes are listed in `docs/SERVICE.md`.

Run the tests with `python -m pytest`.
