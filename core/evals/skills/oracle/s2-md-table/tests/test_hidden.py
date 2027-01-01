"""Hidden behavioural tests of s2-md-table."""

import pytest

from mdtools.table import format_table


def test_basic_table():
    assert format_table(["a", "bbbb"], [["xy", "z"], ["1", "22"]]) == (
        "| a   | bbbb |\n"
        "| --- | ---- |\n"
        "| xy  | z    |\n"
        "| 1   | 22   |\n"
    )


def test_wide_characters_count_double():
    assert format_table(["name"], [["日本"], ["x"]]) == (
        "| name |\n"
        "| ---- |\n"
        "| 日本 |\n"
        "| x    |\n"
    )


def test_alignment_changes_only_the_separator():
    out = format_table(["left", "right", "mid"], [["1", "2", "3"]], align=["left", "right", "center"])
    assert out == (
        "| left | right | mid |\n"
        "| ---- | ----: | :-: |\n"
        "| 1    | 2     | 3   |\n"
    )


def test_short_rows_are_filled():
    assert format_table(["a", "b"], [["only"]]) == (
        "| a    | b   |\n"
        "| ---- | --- |\n"
        "| only |     |\n"
    )


def test_no_rows():
    assert format_table(["h"], []) == "| h   |\n| --- |\n"


@pytest.mark.parametrize("align, rule", [(["right"], "-----:"), (["center"], ":----:"), (["left"], "------")])
def test_rule_fills_width(align, rule):
    out = format_table(["header"], [["v"]], align=align)
    assert out.splitlines()[1] == f"| {rule} |"
