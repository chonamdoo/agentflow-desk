"""Hidden behavioural tests of s2-template-render."""

import pytest

from tmpl.render import render


@pytest.mark.parametrize(("template", "context", "out"), [
    ("Hello {{ name }}!", {"name": "Ada"}, "Hello Ada!"),
    ("{{name}}", {"name": "Ada"}, "Ada"),
    ("{{ user.name }}", {"user": {"name": "Ada"}}, "Ada"),
    ("{{ a.b.c }}", {"a": {"b": {"c": 7}}}, "7"),
    ("{{ count }} new", {"count": 3}, "3 new"),
    ("{a} and }} {", {}, "{a} and }} {"),
    ("plain text", {}, "plain text"),
    ("", {}, ""),
    ("{{ name | upper }}", {"name": "Ada"}, "ADA"),
    ("{{ name|lower }}", {"name": "Ada"}, "ada"),
    ("{{ n | strip | title }}", {"n": "  ada lovelace "}, "Ada Lovelace"),
    ("{{ n | title | strip }}", {"n": "  o'neil "}, "O'Neil"),
    ("{{ n | strip | upper }}!", {"n": " x "}, "X!"),
    ("{{ a }}{{ b }}", {"a": "1", "b": "2"}, "12"),
    ("{0} {{ a }}", {"a": "x"}, "{0} x"),
])
def test_render(template, context, out):
    assert render(template, context) == out


def test_same_template_many_contexts():
    t = "Hi {{ user.name | title }}"
    assert [render(t, {"user": {"name": n}}) for n in ("ada", "bob", "cy")] == ["Hi Ada", "Hi Bob", "Hi Cy"]


@pytest.mark.parametrize(("template", "context", "offset"), [
    ("{{ missing }}", {}, 0),
    ("Hi {{ user.age }}", {"user": {"name": "Ada"}}, 3),
    ("Hi {{ user.name.first }}", {"user": {"name": "Ada"}}, 3),
    ("Hi {{ name", {"name": "Ada"}, 3),
    ("{{ }}", {}, 0),
    ("{{ name | }}", {"name": "Ada"}, 0),
    ("xx{{ name | nope }}", {"name": "Ada"}, 2),
])
def test_errors_are_value_errors_naming_the_offset(template, context, offset):
    with pytest.raises(ValueError) as info:
        render(template, context)
    assert str(offset) in str(info.value)
