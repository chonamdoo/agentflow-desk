"""Hidden behavioural tests of s1-ini-config."""

import pytest

from inikit.parser import parse_ini


def test_sections_and_keys_still_work():
    assert parse_ini("[a]\nx = 1\ny=2\n\n[b]\nz = 3\n# note") == {"a": {"x": "1", "y": "2"}, "b": {"z": "3"}}


def test_semicolon_and_hash_comments():
    assert parse_ini("; top\n[a]\n  ; indented\n# hash\nx = 1\n; x = 9") == {"a": {"x": "1"}}


def test_continuation_lines():
    text = "[a]\nmsg = hello\n  world\n\tagain\nk = v\n"
    assert parse_ini(text) == {"a": {"msg": "hello\nworld\nagain", "k": "v"}}


def test_lowercase_keys():
    assert parse_ini("[Main]\nKey = V\nOTHER = w", lowercase_keys=True) == {"Main": {"key": "V", "other": "w"}}


def test_keys_keep_their_case_by_default():
    assert parse_ini("[Main]\nKey = V") == {"Main": {"Key": "V"}}


@pytest.mark.parametrize("text", ["  orphan", "[a]\n  orphan", "x = 1", "[a]\nnovalue"])
def test_invalid_raises_a_value_error(text):
    with pytest.raises(ValueError):
        parse_ini(text)
