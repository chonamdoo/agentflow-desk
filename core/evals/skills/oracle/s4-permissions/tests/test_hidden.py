"""Hidden behavioural tests of s4-permissions (never placed in the worker checkout)."""

import pytest

from acl.checker import Checker
from acl.kinds import Action
from acl.policy import Policy, parse_policy

BASE = """
role viewer
role editor < viewer
role intern < editor
allow viewer read projects/**
allow editor write projects/*/docs/**
user alice editor
user ivan intern
user vic viewer
"""


def checker(extra=""):
    return Checker(parse_policy(BASE + extra))


def test_allows_still_work():
    c = checker()
    assert c.can("alice", "write", "projects/apollo/docs/plan")
    assert c.can("vic", "read", "projects/apollo/docs/plan")
    assert not c.can("vic", "write", "projects/apollo/docs/plan")
    assert not c.can("nobody", Action.READ, "projects/x")


def test_a_deny_wins_over_an_allow_wherever_it_sits():
    c = checker("deny intern write projects/*/docs/secret/**\n")
    assert not c.can("ivan", "write", "projects/apollo/docs/secret/keys")
    assert c.can("ivan", "write", "projects/apollo/docs/plan")
    assert c.can("alice", "write", "projects/apollo/docs/secret/keys")
    early = Checker(parse_policy("role viewer\ndeny viewer read a/b\nallow viewer read a/**\nuser u viewer\n"))
    assert not early.can("u", "read", "a/b") and early.can("u", "read", "a/c")


def test_an_inherited_deny_applies():
    c = checker("deny viewer read projects/hr/**\n")
    assert not c.can("ivan", "read", "projects/hr/salaries")
    assert not c.can("alice", "read", "projects/hr/salaries")
    assert c.can("alice", "read", "projects/apollo")


def test_the_python_api():
    policy = Policy()
    policy.add_role("staff")
    allow = policy.allow("staff", Action.READ, "wiki/**")
    deny = policy.deny("staff", Action.READ, "wiki/private")
    policy.assign("sam", ("staff",))
    c = Checker(policy)
    assert allow.pattern == "wiki/**" and deny.pattern == "wiki/private"
    assert c.can("sam", "read", "wiki/home") and not c.can("sam", Action.READ, "wiki/private")


def test_explain_names_the_deciding_rule():
    c = checker("deny editor write projects/*/docs/locked\ndeny viewer write projects/*/docs/locked\n")
    allowed = c.explain("alice", "write", "projects/apollo/docs/plan")
    assert allowed.allowed is True and allowed.rule.role == "editor" and allowed.rule.pattern == "projects/*/docs/**"
    denied = c.explain("alice", Action.WRITE, "projects/apollo/docs/locked")
    assert denied.allowed is False and denied.rule.role == "editor" and denied.rule.pattern == "projects/*/docs/locked"
    nothing = c.explain("vic", "delete", "projects/apollo")
    assert nothing.allowed is False and nothing.rule is None
    for user, act, res in [("alice", "write", "projects/a/docs/locked"), ("vic", "read", "projects/a"), ("x", "read", "y")]:
        assert c.can(user, act, res) == c.explain(user, act, res).allowed


@pytest.mark.parametrize("text", [
    "role a\nrole b < a\nrole a < b\n",
    "role a\nrole a < a\n",
    "role a\nrole b < a\nrole c < b\nrole a < c\n",
])
def test_inheritance_cycles_are_rejected_from_text(text):
    with pytest.raises(ValueError):
        parse_policy(text)


def test_inheritance_cycles_are_rejected_from_the_api():
    policy = Policy()
    policy.add_role("a")
    policy.add_role("b", ("a",))
    with pytest.raises(ValueError):
        policy.add_role("a", ("b",))
    policy.add_role("c", ("a", "b"))
    assert policy.roles.closure("c") == {"a", "b", "c"}


def test_reload_drops_cached_roles():
    c = checker()
    assert c.can("vic", "read", "projects/x")
    c.reload(parse_policy("role viewer\nrole other\nallow other read projects/**\nuser vic viewer\n"))
    assert not c.can("vic", "read", "projects/x")
    c.reload(parse_policy("role viewer\nallow viewer read projects/**\nuser vic viewer\n"))
    assert c.explain("vic", "read", "projects/x").allowed


@pytest.mark.parametrize("line", ["deny viewer read", "deny ghost read a/b", "deny viewer fly a/b", "deny viewer read a/**/b"])
def test_bad_deny_lines_are_policy_errors(line):
    with pytest.raises(ValueError):
        parse_policy(BASE + line + "\n")
