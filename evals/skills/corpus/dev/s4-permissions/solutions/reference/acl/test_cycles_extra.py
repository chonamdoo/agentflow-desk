"""A check the agent kept next to the package."""

from acl.errors import PolicyError
from acl.policy import parse_policy


def test_cycle():
    try:
        parse_policy("role a\nrole b < a\nrole a < b\n")
    except PolicyError:
        return
    raise AssertionError("cycle not rejected")
