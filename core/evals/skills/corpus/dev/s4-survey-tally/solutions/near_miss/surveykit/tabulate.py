"""Count answers per question."""

from __future__ import annotations

from logging import getLogger
from collections.abc import Iterable

from surveykit.loader import Response
from surveykit.log import warn_once
from surveykit.mathutil import mean
from surveykit.schema import Question

_DEBUG = getLogger(__name__).debug


def valid_answers(response: Response, question: Question) -> tuple[str, ...]:
    """The response's answers to ``question`` that the schema allows; each
    other value is skipped with a warning."""
    kept = []
    for value in response.get(question.qid):
        if question.allows(value):
            kept.append(value)
        else:
            warn_once(f"answer:{question.qid}:{value}", f"{question.qid}: skipping unknown answer {value!r}")
    return tuple(kept)


def frequency(responses: Iterable[Response], question: Question) -> dict[str, int]:
    """How many respondents chose each of the question's choices.

    A multi-choice respondent counts once for each option they picked.
    """
    counts = {choice: 0 for choice in question.choices}
    for response in responses:
        for value in valid_answers(response, question):
            counts[value] += 1
    return counts


def respondents(responses: Iterable[Response], question: Question) -> int:
    """How many respondents gave at least one valid answer to the question."""
    return sum(1 for r in responses if valid_answers(r, question))


def crosstab(responses: Iterable[Response], row_question: Question,
             col_question: Question) -> dict[str, dict[str, int]]:
    """Counts of every (row answer, column answer) pair per respondent."""
    if row_question.qid == col_question.qid:
        raise ValueError(f"cannot cross-tabulate {row_question.qid} with itself")
    table = {r: {c: 0 for c in col_question.choices} for r in row_question.choices}
    for response in responses:
        rows = valid_answers(response, row_question)
        cols = valid_answers(response, col_question)
        for r in rows:
            for c in cols:
                table[r][c] += 1
    return table


def rating_summary(responses: Iterable[Response], question: Question) -> dict:
    """Count, exact mean and distribution of a rating question."""
    if question.kind != "rating":
        raise ValueError(f"{question.qid} is not a rating question")
    values: list[int] = []
    for response in responses:
        for value in valid_answers(response, question):
            values.append(int(value))
    distribution = {choice: 0 for choice in question.choices}
    for value in values:
        distribution[str(value)] += 1
    return {"count": len(values), "mean": mean(values), "distribution": distribution}
