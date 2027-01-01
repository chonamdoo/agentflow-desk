"""Hidden behavioural tests of s1-url-query."""

import pytest

from urlkit import build_url, join_path
from urlkit.query import build_url as direct


@pytest.mark.parametrize(("base", "params", "url"), [
    ("https://x.org/s", {"q": "a b", "page": 2}, "https://x.org/s?page=2&q=a%20b"),
    ("https://x.org/s?lang=en", {"q": "x"}, "https://x.org/s?lang=en&q=x"),
    ("/p", {"tag": ["b", "a"], "z": None, "e": []}, "/p?tag=b&tag=a"),
    ("/p", {"t": ("1", 2)}, "/p?t=1&t=2"),
    ("/p", {}, "/p"),
    ("/p", {"only": None}, "/p"),
    ("/p", {"a&b": "c=d/e?"}, "/p?a%26b=c%3Dd%2Fe%3F"),
    ("/p", {"name": "Zoë"}, "/p?name=Zo%C3%AB"),
])
def test_build_url(base, params, url):
    assert build_url(base, params) == url


def test_package_level_import_is_the_same_function():
    assert build_url is direct
    assert join_path("a/", "/b") == "a/b"
