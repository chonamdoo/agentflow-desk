"""Hidden behavioural tests of py-slug."""

import pytest

from textkit.slug import slugify


@pytest.mark.parametrize(("text", "slug"), [
    ("Hello World", "hello-world"), ("Crème Brûlée!", "creme-brulee"), ("  --a__b--  ", "a-b"),
    ("Already-a-slug", "already-a-slug"), ("Ünïcödé 2024", "unicode-2024"), ("!!!", ""), ("", ""),
    ("multiple   spaces", "multiple-spaces"), ("x", "x"),
])
def test_slugify(text, slug):
    assert slugify(text) == slug
