"""Hidden behavioural tests of s1-semver-compare."""

import itertools

import pytest

from semkit.compare import compare
from semkit.sort import sort_versions

ORDERED = ["0.9.9", "1.0.0-0", "1.0.0-alpha", "1.0.0-alpha.1", "1.0.0-alpha.beta", "1.0.0-beta",
           "1.0.0-beta.2", "1.0.0-beta.11", "1.0.0-rc.1", "1.0.0", "1.0.1", "1.2.0", "1.10.0", "2.0.0"]


@pytest.mark.parametrize(("i", "j"), list(itertools.combinations(range(len(ORDERED)), 2)))
def test_precedence(i, j):
    assert compare(ORDERED[i], ORDERED[j]) == -1
    assert compare(ORDERED[j], ORDERED[i]) == 1


@pytest.mark.parametrize(("a", "b"), [("1.0.0", "1.0.0"), ("1.0.0+build.1", "1.0.0+other"),
                                      ("1.0.0-rc.1+x", "1.0.0-rc.1")])
def test_equal(a, b):
    assert compare(a, b) == 0


@pytest.mark.parametrize("bad", ["", "1.0", "1.0.0.0", "01.0.0", "1.0.0-", "1.0.0-01", "1.0.0-a..b",
                                 "a.b.c", "1.0.0+", "v1.0.0", "1.0.0-a_b"])
def test_invalid_raises_a_value_error(bad):
    with pytest.raises(ValueError):
        compare(bad, "1.0.0")


def test_sort_versions_uses_semver_precedence():
    assert sort_versions(list(reversed(ORDERED))) == ORDERED
