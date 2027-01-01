"""Hidden behavioural tests of s3-confdsl."""

from pathlib import Path

import pytest

from kconf import ConfError, LexError, ParseError, dumps, load, loads

ROOT = Path(__file__).resolve().parents[1]


def where(text, error=ConfError):
    with pytest.raises(error) as err:
        loads(text)
    return err.value.line, err.value.col


# numbers -------------------------------------------------------------------------
@pytest.mark.parametrize(("text", "value"), [
    ("1", 1), ("-5", -5), ("+7", 7), ("1_000_000", 1000000), ("3.25", 3.25), ("-0.5", -0.5),
    ("1_0.2_5", 10.25), ("0", 0), ("10.0", 10.0),
])
def test_numbers(text, value):
    got = loads(f"n = {text}\n")["n"]
    assert got == value and type(got) is type(value)


@pytest.mark.parametrize("text", ["1__0", "1_", "1.", "1.x", "- 1", "--1", "1x"])
def test_bad_numbers(text):
    assert where(f"n = {text}\n", LexError)[0] == 1


# lists ---------------------------------------------------------------------------
def test_lists():
    assert loads("a = [1, 2, 3]\n") == {"a": [1, 2, 3]}
    assert loads("a = []\nb = [1,]\n") == {"a": [], "b": [1]}
    assert loads('a = [1, "x", true, [2, [3]], 4.5]\n') == {"a": [1, "x", True, [2, [3]], 4.5]}
    multi = 'a = [\n  1,  # one\n  # nothing\n  2,\n]\nb = 3\n'
    assert loads(multi) == {"a": [1, 2], "b": 3}


@pytest.mark.parametrize("text", ["a = [1 2]\n", "a = [,]\n", "a = [1,,2]\n", "a = [1\n"])
def test_bad_lists(text):
    where(text, ParseError)


# inline tables ---------------------------------------------------------------------
def test_inline_tables():
    assert loads('t = { a = 1, b = "x" }\n') == {"t": {"a": 1, "b": "x"}}
    assert loads("t = {}\n") == {"t": {}}
    assert loads("t = { a.b = 1, a.c = { d = [1, {e = 2}] } }\n") == {"t": {"a": {"b": 1, "c": {"d": [1, {"e": 2}]}}}}
    assert loads("l = [{ x = 1 }, {}]\n") == {"l": [{"x": 1}, {}]}


@pytest.mark.parametrize("text", ["t = { a = 1, }\n", "t = { a = 1\n}\n", "t = {\na = 1 }\n", "t = { a = 1 b = 2 }\n",
                                  "t = { a = 1, a = 2 }\n"])
def test_bad_inline_tables(text):
    where(text, ParseError)


# dotted keys and sections -------------------------------------------------------------
def test_dotted_keys_and_sections():
    text = 'a.b.c = 1\na.b.d = 2\n[server]\nhost = "h"\ntls.verify = true\n[server.limits]\nrate = 5\n[x.y]\nz = 0\n'
    assert loads(text) == {"a": {"b": {"c": 1, "d": 2}},
                           "server": {"host": "h", "tls": {"verify": True}, "limits": {"rate": 5}},
                           "x": {"y": {"z": 0}}}


@pytest.mark.parametrize(("text", "line"), [
    ("a = 1\na = 2\n", 2),
    ("a.b = 1\na.b = 2\n", 2),
    ("a = 1\na.b = 2\n", 2),
    ("a = { b = 1 }\na.b = 2\n", 2),
    ("a = 1\n[a]\n", 2),
    ("[s]\nk = 1\n[t]\n[s]\n", 4),
    ("[s]\nk = 1\nk = 2\n", 3),
    ("[s]\nk.x = 1\n[s.k]\nx = 2\n", 4),
])
def test_duplicates(text, line):
    assert where(text, ParseError)[0] == line


# interpolation ---------------------------------------------------------------------
def test_interpolation():
    text = ('host = "example.org"\nport = 8080\nsecure = false\nratio = 0.5\n'
            '[server]\nurl = "http://${host}:${port}/"\nflags = ["${secure}", "r=${ratio}"]\n'
            'meta = { by = "${server.url}" }\nprice = "$$5 and $x and ${host}$"\n')
    data = loads(text)
    assert data["server"]["url"] == "http://example.org:8080/"
    assert data["server"]["flags"] == ["false", "r=0.5"]
    assert data["server"]["meta"] == {"by": "http://example.org:8080/"}
    assert data["server"]["price"] == "$5 and $x and example.org$"


@pytest.mark.parametrize(("text", "line"), [
    ('a = "${b}"\nb = 1\n', 1),
    ('b = [1]\na = "${b}"\n', 2),
    ('b = { c = 1 }\na = "${b}"\n', 2),
    ('b = 1\na = "${b"\n', 2),
    ('[s]\nb = 1\na = "${b}"\n', 3),
    ('b = 1\nl = [\n1,\n"${nope}"]\n', 4),
])
def test_bad_interpolation(text, line):
    assert where(text, ParseError)[0] == line


# dumping ----------------------------------------------------------------------------
@pytest.mark.parametrize("data", [
    {"a": [1, 2.5, "x", True, []], "b": -3, "f": -0.25},
    {"s": {"t": {"u": {"v": 1}}, "w": [{"x": 1, "y": [{"z": "q"}]}]}, "top": "t"},
    {"empty": {}, "money": "$5 ${not} $$", "nested": {"e": {}}},
    {"name": "demo", "server": {"host": "h", "port": 1}},
])
def test_round_trip(data):
    assert loads(dumps(data)) == data


# existing behaviour -----------------------------------------------------------------
def test_existing_example_and_errors():
    assert load(ROOT / "examples" / "app.kconf")["server"] == {"host": "localhost", "port": 8080}
    assert where("a = 1\nb = @\n", LexError) == (2, 5)
    assert loads('a = "x\\ty"\n') == {"a": "x\ty"}
