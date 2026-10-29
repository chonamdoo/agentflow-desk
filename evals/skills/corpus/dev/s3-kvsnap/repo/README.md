# kvsnap

An in-memory key-value store with TTLs, point-in-time snapshots and a
single-file on-disk format.

```python
from kvsnap import Store, persist

store = Store()
store.set("alpha", 1)
snap = store.snapshot()
store.set("alpha", 2)
store.restore(snap.id)
persist.dump(store, "db.json")
store = persist.load_file("db.json")
```

Command line: `python -m kvsnap db.json set alpha 1`, `get alpha`, `del alpha`,
`keys`, `snap`, `diff <id> <id>`.

The file format is described in `docs/FORMAT.md`; `examples/` holds one
file of each released version. Run the tests with `python -m pytest`.
