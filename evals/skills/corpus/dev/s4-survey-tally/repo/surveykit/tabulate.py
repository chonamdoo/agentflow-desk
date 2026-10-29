"""Count answers per question."""

from __future__ import annotations

from collections.abc import Iterable

from surveykit.loader import Response
from surveykit.mathutil import mean
from surveykit.schema import Question


def frequency(responses: Iterable[Response], question: Question) -> dict[str, int]:
    """How many respondents chose each of the question's choices.

    A multi-choice respondent counts once for each option they picked.
    """
    counts = {choice: 0 for choice in question.choices}
    for response in responses:
        for value in response.get(question.qid):
            if value in counts:
                counts[value] += 1
    return counts


def respondents(responses: Iterable[Response], question: Question) -> int:
    """How many respondents answered the question."""
    return sum(1 for r in responses if r.get(question.qid))


def rating_summary(responses: Iterable[Response], question: Question) -> dict:
    """Count, exact mean and distribution of a rating question."""
    if question.kind != "rating":
        raise ValueError(f"{question.qid} is not a rating question")
    values: list[int] = []
    for response in responses:
        for value in response.get(question.qid):
            if question.allows(value):
                values.append(int(value))
    distribution = {choice: 0 for choice in question.choices}
    for value in values:
        distribution[str(value)] += 1
    return {"count": len(values), "mean": mean(values), "distribution": distribution}
