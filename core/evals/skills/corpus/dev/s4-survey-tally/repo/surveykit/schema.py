"""Survey schema: the questions and the answers each one allows."""

from __future__ import annotations

import json
from dataclasses import dataclass

KINDS = ("single", "multi", "rating")


class SchemaError(ValueError):
    """A schema document that cannot be used."""


@dataclass(frozen=True)
class Question:
    """One question. ``options`` is used by single/multi, ``scale`` by rating."""

    qid: str
    text: str
    kind: str
    options: tuple[str, ...] = ()
    scale: tuple[int, int] = (1, 5)

    @property
    def choices(self) -> tuple[str, ...]:
        """Every answer value this question allows, in display order."""
        if self.kind == "rating":
            low, high = self.scale
            return tuple(str(n) for n in range(low, high + 1))
        return self.options

    def allows(self, value: str) -> bool:
        return value in self.choices


@dataclass(frozen=True)
class Schema:
    title: str
    questions: tuple[Question, ...]

    def question(self, qid: str) -> Question:
        for q in self.questions:
            if q.qid == qid:
                return q
        raise SchemaError(f"unknown question {qid!r}")

    def ids(self) -> tuple[str, ...]:
        return tuple(q.qid for q in self.questions)


def _question(raw: dict, index: int) -> Question:
    if not isinstance(raw, dict):
        raise SchemaError(f"question #{index} is not an object")
    qid = raw.get("id")
    if not isinstance(qid, str) or not qid:
        raise SchemaError(f"question #{index} has no id")
    kind = raw.get("kind", "single")
    if kind not in KINDS:
        raise SchemaError(f"question {qid!r}: unknown kind {kind!r}")
    text = str(raw.get("text", qid))
    if kind == "rating":
        scale = raw.get("scale", [1, 5])
        if (not isinstance(scale, list) or len(scale) != 2
                or not all(isinstance(n, int) for n in scale) or scale[0] >= scale[1]):
            raise SchemaError(f"question {qid!r}: scale must be [low, high]")
        return Question(qid, text, kind, (), (scale[0], scale[1]))
    options = raw.get("options")
    if not isinstance(options, list) or not options or not all(isinstance(o, str) and o for o in options):
        raise SchemaError(f"question {qid!r}: options must be a non-empty list of strings")
    if len(set(options)) != len(options):
        raise SchemaError(f"question {qid!r}: duplicate options")
    return Question(qid, text, kind, tuple(options))


def load_schema(text: str) -> Schema:
    """Parse a schema document (JSON with ``title`` and ``questions``)."""
    try:
        raw = json.loads(text)
    except json.JSONDecodeError as exc:
        raise SchemaError(f"schema is not JSON: {exc}") from None
    if not isinstance(raw, dict) or not isinstance(raw.get("questions"), list):
        raise SchemaError("schema needs a 'questions' list")
    questions = tuple(_question(q, i) for i, q in enumerate(raw["questions"], 1))
    ids = [q.qid for q in questions]
    if len(set(ids)) != len(ids):
        raise SchemaError("duplicate question ids")
    return Schema(str(raw.get("title", "Survey")), questions)
