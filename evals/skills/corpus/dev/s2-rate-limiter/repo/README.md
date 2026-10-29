# throttlekit

Rate limiters for the API gateway. Run the tests with `python -m pytest`.

Algorithms are looked up by name through `throttlekit.registry.load(name)`;
the gateway configuration names them (`algorithm: fixed-window`).
