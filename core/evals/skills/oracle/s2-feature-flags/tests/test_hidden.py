"""Hidden behavioural tests of s2-feature-flags."""

import logging
import subprocess
import sys

import pytest

from flagkit.evaluate import evaluate

USERS = [{"id": f"user-{i}"} for i in range(2000)]


def flag(**extra):
    return {"key": "f", "enabled": True, "default": False, **extra}


def test_disabled_returns_default():
    assert evaluate({"key": "f", "enabled": False, "default": True, "rollout": 0}, {"id": "u"}) is True
    assert evaluate({"key": "f", "enabled": False, "default": False}, {"id": "u"}) is False


def test_no_rules_no_rollout_is_on():
    assert all(evaluate({"key": "f", "enabled": True, "default": False}, u) for u in USERS[:50])


@pytest.mark.parametrize("op, values, attr, expected", [
    ("eq", ["DE"], "DE", True), ("eq", ["DE"], "FR", False),
    ("in", ["DE", "AT"], "AT", True), ("in", ["DE", "AT"], "FR", False),
    ("not_in", ["DE"], "FR", True), ("not_in", ["DE"], "DE", False),
])
def test_operators(op, values, attr, expected):
    f = flag(rules=[{"attribute": "country", "op": op, "values": values, "serve": True}], rollout=0)
    assert evaluate(f, {"id": "u", "country": attr}) is expected


def test_missing_attribute_never_matches():
    f = flag(rules=[{"attribute": "country", "op": "not_in", "values": ["DE"], "serve": True}], rollout=0)
    assert evaluate(f, {"id": "u"}) is False


def test_first_matching_rule_wins():
    f = flag(rules=[{"attribute": "c", "op": "eq", "values": ["x"], "serve": False},
                    {"attribute": "c", "op": "eq", "values": ["x"], "serve": True}], rollout=100)
    assert evaluate(f, {"id": "u", "c": "x"}) is False


def test_unknown_operator_is_skipped_with_a_warning(caplog):
    f = flag(rules=[{"attribute": "c", "op": "regex", "values": ["x"], "serve": False},
                    {"attribute": "c", "op": "eq", "values": ["x"], "serve": True}], rollout=0)
    with caplog.at_level(logging.WARNING):
        assert evaluate(f, {"id": "u", "c": "x"}) is True
    assert any(r.levelno == logging.WARNING for r in caplog.records)


def test_rollout_extremes():
    assert not any(evaluate(flag(rollout=0), u) for u in USERS)
    assert all(evaluate(flag(rollout=100), u) for u in USERS)
    assert all(evaluate({**flag(rollout=0), "default": True}, u) for u in USERS[:100])


def test_rollout_proportion_and_independence():
    a = [evaluate(flag(key="a", rollout=30), u) for u in USERS]
    b = [evaluate(flag(key="b", rollout=30), u) for u in USERS]
    assert 0.25 * len(USERS) < sum(a) < 0.35 * len(USERS)
    assert a != b
    assert a == [evaluate(flag(key="a", rollout=30), u) for u in USERS]


def test_rollout_is_stable_across_processes():
    code = ("from flagkit.evaluate import evaluate;"
            "print(''.join('1' if evaluate({'key':'k','enabled':True,'default':False,'rollout':50},{'id':str(i)}) else '0' for i in range(200)))")
    runs = {subprocess.run([sys.executable, "-c", code], capture_output=True, text=True, check=True,
                           env={"PYTHONHASHSEED": seed}).stdout for seed in ("1", "2", "3")}
    assert len(runs) == 1
