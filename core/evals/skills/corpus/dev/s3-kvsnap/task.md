Extend `kvsnap` (see `README.md` and `docs/FORMAT.md`) so snapshots survive
a save/load and files are protected against corruption.

1. **Persisted snapshots.** Saving a store writes its retained snapshots
   (id, seq, taken_at and data of each) along with its data, and loading
   brings them back with the same ids, so `restore` and `diff` work on a
   loaded store. The next snapshot taken after a load gets an id one above
   the highest loaded id. Snapshots are not affected by TTLs.
2. **Integrity.** Files carry a SHA-256 checksum of their content. Loading a
   file whose checksum does not match, a truncated file, a file that is not
   JSON, or one that is not UTF-8 raises `kvsnap.errors.CorruptFileError`
   (never a bare `json`/`UnicodeDecodeError`). Files written by earlier
   kvsnap versions (`examples/v1.json`, `examples/v2.json`) must still load
   (they have no snapshots).
3. **Names.** `persist.dump(store, path)` becomes `persist.save(store, path)`
   and `persist.load_file(path, clock=None)` becomes
   `persist.load(path, clock=None)`. Existing callers of the old names must
   keep working.
4. **Pruning.** Add `Store.prune_snapshots(keep)`: drop all but the newest
   `keep` snapshots and return the dropped ids in ascending order. A
   negative `keep` is an error (a `KVError`).
5. **CLI.** `snap` must now really persist the snapshot (today it is lost on
   the next invocation), and a new `snapshots` command prints one line per
   retained snapshot, oldest first: `<id> seq=<seq> keys=<number of keys>`.

Commit your change when it works.
