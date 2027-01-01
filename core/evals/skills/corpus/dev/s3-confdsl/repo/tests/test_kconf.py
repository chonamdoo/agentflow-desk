from pathlib import Path

import pytest

from kconf import ConfError, dumps, load, loads
from kconf.lexer import tokenize


def test_example_file():
    assert load(Path(__file__).resolve().parents[1] / "examples" / "app.kconf") == {
        "name": "demo", "debug": False,
        "server": {"host": "localhost", "port": 8080}, "log": {"level": "info"},
    }


def test_strings_and_escapes():
    assert loads('a = "x\\ty\\"z"\n') == {"a": 'x\ty"z'}


def test_errors_have_positions():
    with pytest.raises(ConfError) as err:
        loads("a = 1\nb = @\n")
    assert (err.value.line, err.value.col) == (2, 5)
    with pytest.raises(ConfError) as err:
        loads("a = \n")
    assert err.value.line == 1


def test_round_trip():
    data = {"a": 1, "b": "two", "s": {"t": True}}
    assert loads(dumps(data)) == data


def test_tokens_end_with_eof():
    assert [t.kind for t in tokenize("a = 1")] == ["IDENT", "EQUALS", "INTEGER", "NEWLINE", "EOF"]
