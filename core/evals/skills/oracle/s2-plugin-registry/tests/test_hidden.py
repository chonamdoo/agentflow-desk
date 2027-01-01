"""Hidden behavioural tests of s2-plugin-registry."""

import pytest

from plugkit.registry import Registry


class Csv:
    pass


class Tsv:
    pass


def test_register_and_resolve_new_objects():
    r = Registry()
    r.register("csv", Csv)
    a, b = r.resolve("csv"), r.resolve("csv")
    assert isinstance(a, Csv) and a is not b


def test_names_are_case_and_space_insensitive():
    r = Registry()
    r.register("CSV ", Csv)
    assert isinstance(r.resolve("csv"), Csv) and isinstance(r.resolve("  Csv"), Csv)
    assert r.names() == ["csv"]
    with pytest.raises(ValueError):
        r.register("csv", Tsv)


def test_aliases():
    r = Registry()
    r.register("json-lines", Csv, aliases=["jsonl", "NDJSON"])
    assert isinstance(r.resolve("ndjson"), Csv) and isinstance(r.resolve("JSONL"), Csv)
    assert r.names() == ["json-lines"]


@pytest.mark.parametrize(("name", "aliases"), [("csv", ()), ("x", ["csv"]), ("comma", ()), ("y", ["comma"]),
                                               ("z", ["q", "Q"])])
def test_conflicts_raise_value_error_and_change_nothing(name, aliases):
    r = Registry()
    r.register("csv", Csv, aliases=["comma"])
    with pytest.raises(ValueError):
        r.register(name, Tsv, aliases=aliases)
    assert r.names() == ["csv"]
    for probe in ("x", "y", "z", "q"):
        with pytest.raises(KeyError):
            r.resolve(probe)
    assert isinstance(r.resolve("comma"), Csv)


def test_unknown_names_raise_key_error():
    r = Registry()
    with pytest.raises(KeyError):
        r.resolve("nope")
    with pytest.raises(KeyError):
        r.unregister("nope")


def test_unregister_removes_aliases():
    r = Registry()
    r.register("csv", Csv, aliases=["comma"])
    r.register("tsv", Tsv)
    r.unregister("CSV")
    assert r.names() == ["tsv"]
    for name in ("csv", "comma"):
        with pytest.raises(KeyError):
            r.resolve(name)
    r.register("comma", Tsv)
    assert isinstance(r.resolve("comma"), Tsv)


def test_names_sorted():
    r = Registry()
    for n in ("parquet", "csv", "json"):
        r.register(n, Csv)
    assert r.names() == ["csv", "json", "parquet"]


def test_plugin_decorator_returns_the_factory():
    r = Registry()

    @r.plugin("Parquet", aliases=["pq"])
    class Parquet:
        pass

    assert Parquet.__name__ == "Parquet" and isinstance(r.resolve("pq"), Parquet)
    assert r.names() == ["parquet"]
