# routes service

`routes.service.handle(graph, request)` takes a dict with an `"op"` key and
returns a dict. Every response has `"ok"`. A failed request returns
`{"ok": False, "error": <code>, "message": <text>}` where `<code>` is the
`code` of the error class (see `routes/errors.py`).

## Operations

### neighbors

Request: `{"op": "neighbors", "node": <name>}`
Response: `{"ok": True, "neighbors": [<name>, ...]}` sorted by name.

### degree

Request: `{"op": "degree", "node": <name>}`
Response: `{"ok": True, "degree": <int>}`

### path

Request: `{"op": "path", "from": <name>, "to": <name>}`
Response: `{"ok": True, "hops": <int>, "path": [<name>, ...]}` — fewest edges,
ties broken by the lexicographically smallest path.
