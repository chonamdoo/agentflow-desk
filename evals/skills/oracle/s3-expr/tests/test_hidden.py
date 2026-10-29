"""Hidden behavioural tests of s3-expr (never placed in the worker checkout)."""

import pytest

from exprkit import evaluate, format_expr, parse
from exprkit.cli import main

PYTHON_LIKE = [
    "-2 ** 2", "2 ** 3 ** 2", "2 ** -1", "-2 ** -1", "2 * -3 ** 2", "- - 2 ** 2", "+2 ** 2",
    "(2 ** 3) ** 2", "(-2) ** 2", "2 ** 2 ** -1", "1 + 2 * 3 - 4 / 2", "10 % 3 ** 2", "-10 % 3",
    "2 ** -2 * 4", "-3 * 2", "-(2 * 3)", "1 - 2 - 3", "1 - (2 - 3)", "100 / 10 / 5", "2 ** 10 - 1",
    "not 1 == 2", "not -1", "1 and 0 or 5", "-2 ** 2 < 0", "3 ** 2 ** 0 + -1", "4 ** 0.5 ** 2",
]


@pytest.mark.parametrize("text", PYTHON_LIKE)
def test_evaluates_like_python(text):
    assert evaluate(text) == eval(text)  # noqa: S307 — fixed literal expressions


@pytest.mark.parametrize("text", PYTHON_LIKE + ["max(2, x) ** 2 - 1", "-abs(-3) ** 2", "not x < 2 or x"])
def test_format_round_trips(text):
    assert parse(format_expr(text)) == parse(text)


@pytest.mark.parametrize(("text", "formatted"), [
    ("2 ** 3 ** 2", "2 ** 3 ** 2"), ("(2 ** 3) ** 2", "(2 ** 3) ** 2"), ("(-2) ** 2", "(-2) ** 2"),
    ("-2 ** 2", "-2 ** 2"), ("-(2*3)", "-(2 * 3)"), ("(1 - 2) - 3", "1 - 2 - 3"), ("1-(2-3)", "1 - (2 - 3)"),
    ("(1+2)*3", "(1 + 2) * 3"), ("not (a and b)", "not (a and b)"), ("-x * y", "-x * y"),
])
def test_format_output(text, formatted):
    assert format_expr(text) == formatted


def test_variables_and_functions():
    assert evaluate("max(2, x) ** 2 - 1", x=3) == 8
    assert evaluate("-x ** 2", x=3) == -9
    assert evaluate("clamp(-y ** 2, -5, 5)", y=3) == -5


def test_other_open_issues_unchanged():
    assert evaluate("3 > 2 > 1") is False  # EXPR-33: no chaining
    assert evaluate("round(2.5)") == 2  # EXPR-29: half to even


@pytest.mark.parametrize("text", ["2 **", "** 2", "(1 + 2", "1 2", "-"])
def test_syntax_errors(text):
    with pytest.raises(ValueError):
        parse(text)


def test_cli(capsys):
    assert main(["-2 ** 2"]) == 0
    assert main(["--format", "2**3**2"]) == 0
    assert capsys.readouterr().out.splitlines() == ["-4", "2 ** 3 ** 2"]
