"""Hidden behavioural tests of s3-kvsnap (never placed in the worker checkout)."""

import warnings
from pathlib import Path

import pytest

from kvsnap import ManualClock, Store, diff, persist
from kvsnap.cli import main
from kvsnap.errors import CorruptFileError, KVError

EXAMPLES = Path("examples")


def populated(clock=None):
    store = Store(clock=clock or ManualClock(1000.0))
    store.set("alpha", "secret")
    store.set("beta", [1, 2])
    store.snapshot()                      # id 1
    store.set("alpha", "changed")
    store.delete("beta")
    store.set("gamma", {"x": 1}, ttl=50)
    store.snapshot()                      # id 2
    return store


def test_snapshots_round_trip(tmp_path):
    store = populated()
    path = tmp_path / "db.json"
    persist.save(store, path)
    loaded = persist.load(path, clock=ManualClock(1000.0))
    assert [(s.id, s.seq, s.taken_at, dict(s.data)) for s in loaded.snapshots()] == \
           [(s.id, s.seq, s.taken_at, dict(s.data)) for s in store.snapshots()]
    assert dict(loaded.items()) == dict(store.items()) and loaded.seq == store.seq
    d = diff(loaded.get_snapshot(1), loaded.get_snapshot(2))
    assert d.added == {"gamma": {"x": 1}} and d.removed == {"beta": [1, 2]}
    assert d.changed == {"alpha": ("secret", "changed")}
    loaded.restore(1)
    assert dict(loaded.items()) == {"alpha": "secret", "beta": [1, 2]}
    assert loaded.snapshot().id == 3


def test_snapshots_ignore_ttl(tmp_path):
    clock = ManualClock(1000.0)
    store = populated(clock)
    persist.save(store, tmp_path / "db.json")
    later = ManualClock(5000.0)
    loaded = persist.load(tmp_path / "db.json", clock=later)
    assert "gamma" not in loaded
    assert dict(loaded.get_snapshot(2).data)["gamma"] == {"x": 1}


def test_next_id_after_gaps(tmp_path):
    store = Store(clock=ManualClock())
    for _ in range(5):
        store.snapshot()
    store.prune_snapshots(2)
    persist.save(store, tmp_path / "db.json")
    loaded = persist.load(tmp_path / "db.json")
    assert [s.id for s in loaded.snapshots()] == [4, 5]
    assert loaded.snapshot().id == 6


def test_tampered_file(tmp_path):
    path = tmp_path / "db.json"
    persist.save(populated(), path)
    raw = path.read_bytes()
    assert b"secret" in raw
    path.write_bytes(raw.replace(b"secret", b"secreT"))
    with pytest.raises(CorruptFileError):
        persist.load(path)


@pytest.mark.parametrize("content", [b"hello", b"\xff\xfe\x00\x01", b"[1, 2]", b""])
def test_garbage(tmp_path, content):
    path = tmp_path / "db.json"
    path.write_bytes(content)
    with pytest.raises(CorruptFileError):
        persist.load(path)


def test_truncated(tmp_path):
    path = tmp_path / "db.json"
    persist.save(populated(), path)
    path.write_bytes(path.read_bytes()[:-12])
    with pytest.raises(CorruptFileError):
        persist.load(path)


def test_old_versions_still_load():
    v1 = persist.load(EXAMPLES / "v1.json")
    assert dict(v1.items()) == {"alpha": 1, "beta": "two", "gamma": [3, 4]} and v1.snapshots() == []
    v2 = persist.load(EXAMPLES / "v2.json", clock=ManualClock(0.0))
    assert v2.keys() == ["alpha", "beta", "temp"] and v2.seq == 5 and v2.snapshots() == []
    assert v2.snapshot().id == 1


def test_old_names_keep_working(tmp_path):
    with warnings.catch_warnings():
        warnings.simplefilter("ignore")
        persist.dump(populated(), tmp_path / "old.json")
        loaded = persist.load_file(tmp_path / "old.json", clock=ManualClock(1000.0))
    assert [s.id for s in loaded.snapshots()] == [1, 2]


def test_prune():
    store = Store(clock=ManualClock())
    for _ in range(4):
        store.snapshot()
    assert store.prune_snapshots(10) == []
    assert store.prune_snapshots(1) == [1, 2, 3]
    assert [s.id for s in store.snapshots()] == [4]
    assert store.prune_snapshots(0) == [4] and store.snapshots() == []
    with pytest.raises(KVError):
        store.prune_snapshots(-1)


def test_max_snapshots_still_evicts():
    store = Store(clock=ManualClock(), max_snapshots=2)
    for _ in range(3):
        store.snapshot()
    assert [s.id for s in store.snapshots()] == [2, 3]


def test_cli_snapshots_persist(tmp_path, capsys):
    db = str(tmp_path / "db.json")
    assert main([db, "set", "a", "1"]) == 0
    assert main([db, "snap"]) == 0
    assert main([db, "set", "b", "\"x\""]) == 0
    assert main([db, "snap"]) == 0
    capsys.readouterr()
    assert main([db, "snapshots"]) == 0
    assert capsys.readouterr().out.splitlines() == ["1 seq=1 keys=1", "2 seq=2 keys=2"]
    assert main([db, "diff", "1", "2"]) == 0
    assert capsys.readouterr().out.splitlines() == ["+ b = 'x'"]
