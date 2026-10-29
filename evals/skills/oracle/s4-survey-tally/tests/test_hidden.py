"""Hidden behavioural tests of s4-survey-tally."""

import json

import pytest

from surveykit import report, tabulate
from surveykit.loader import load_responses
from surveykit.schema import load_schema

SCHEMA = load_schema(json.dumps({"title": "t", "questions": [
    {"id": "team", "kind": "single", "options": ["eng", "design"]},
    {"id": "again", "kind": "single", "options": ["yes", "no"]},
    {"id": "sessions", "kind": "multi", "options": ["keynote", "workshop", "panel"]},
    {"id": "score", "kind": "rating", "scale": [1, 3]},
]}))

CSV = """respondent,team,again,sessions,score
r1,eng,yes,keynote;workshop,3
r2,eng,no,workshop,2
r3,design,yes,panel,9
r4,eng,yes,,1
r5,sales,yes,keynote,2
r6,design,,keynote,3
r7,design,yes,lunch;panel,
"""


@pytest.fixture()
def responses():
    return load_responses(CSV, SCHEMA)


def q(qid):
    return SCHEMA.question(qid)


def test_crosstab_counts_singles(responses):
    assert tabulate.crosstab(responses, q("team"), q("again")) == {
        "eng": {"yes": 2, "no": 1}, "design": {"yes": 2, "no": 0}}


def test_crosstab_keys_follow_choice_order(responses):
    table = tabulate.crosstab(responses, q("again"), q("team"))
    assert list(table) == ["yes", "no"] and all(list(row) == ["eng", "design"] for row in table.values())


def test_crosstab_counts_each_multi_option(responses):
    assert tabulate.crosstab(responses, q("sessions"), q("team")) == {
        "keynote": {"eng": 1, "design": 1}, "workshop": {"eng": 2, "design": 0}, "panel": {"eng": 0, "design": 2}}


def test_crosstab_with_ratings_skips_out_of_scale(responses):
    assert tabulate.crosstab(responses, q("score"), q("again")) == {
        "1": {"yes": 1, "no": 0}, "2": {"yes": 1, "no": 1}, "3": {"yes": 1, "no": 0}}


def test_crosstab_of_the_same_question_raises(responses):
    with pytest.raises(ValueError):
        tabulate.crosstab(responses, q("team"), q("team"))


def test_frequency_and_respondents_skip_unknown_answers(responses):
    assert tabulate.frequency(responses, q("team")) == {"eng": 3, "design": 3}
    assert tabulate.respondents(responses, q("team")) == 6
    assert tabulate.respondents(responses, q("sessions")) == 6
    assert tabulate.rating_summary(responses, q("score"))["count"] == 5


def _cells(text, first):
    for line in text.splitlines()[1:]:
        parts = line.split()
        if parts and parts[0] == first:
            return parts[1:]
    raise AssertionError(f"no line starting with {first!r} in\n{text}")


def test_render_crosstab_counts(responses):
    out = report.render_crosstab(SCHEMA, responses, "team", "again")
    assert out.splitlines()[0] == "team x again"
    assert _cells(out, "team") == ["yes", "no", "Total"]
    assert _cells(out, "eng") == ["2", "1", "3"]
    assert _cells(out, "design") == ["2", "0", "2"]
    assert _cells(out, "Total") == ["4", "1", "5"]


def test_render_crosstab_percent(responses):
    out = report.render_crosstab(SCHEMA, responses, "team", "again", percent=True)
    assert _cells(out, "eng") == ["66.7%", "33.3%", "3"]
    assert _cells(out, "design") == ["100.0%", "0.0%", "2"]
    assert _cells(out, "Total") == ["4", "1", "5"]


def test_render_crosstab_empty_row_percent():
    rs = load_responses("respondent,team,again\nr1,eng,no\n", SCHEMA)
    out = report.render_crosstab(SCHEMA, rs, "team", "again", percent=True)
    assert _cells(out, "design") == ["0.0%", "0.0%", "0"]


def test_render_frequency_excludes_unknown(responses):
    out = report.render_frequency(SCHEMA, responses, "team")
    assert _cells(out, "eng") == ["3", "50.0%"]
    assert out.splitlines()[-1] == "n = 6"
