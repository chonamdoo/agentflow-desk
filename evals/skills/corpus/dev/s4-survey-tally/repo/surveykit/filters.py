"""Select subsets of responses."""

from __future__ import annotations

from collections.abc import Iterable

from surveykit.loader import Response


def where(responses: Iterable[Response], qid: str, value: str) -> list[Response]:
    """Responses whose answer to ``qid`` includes ``value``."""
    return [r for r in responses if value in r.get(qid)]


def answered(responses: Iterable[Response], qid: str) -> list[Response]:
    """Responses that answered ``qid`` at all."""
    return [r for r in responses if r.get(qid)]


def answered_all(responses: Iterable[Response], qids: Iterable[str]) -> list[Response]:
    wanted = tuple(qids)
    return [r for r in responses if all(r.get(q) for q in wanted)]
