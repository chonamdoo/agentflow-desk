"""Load responses from CSV text.

The first column is ``respondent``; every other column is a question id.
A blank cell means the question was not answered. Multi-choice cells hold
several answers separated by ``;``. Values are kept as written (trimmed);
checking them against the schema is the tabulator's job.
"""

from __future__ import annotations

import csv
import io
from dataclasses import dataclass, field

from surveykit.log import warn_once
from surveykit.schema import Schema


class LoadError(ValueError):
    """A responses file that cannot be read."""


@dataclass(frozen=True)
class Response:
    respondent: str
    answers: dict[str, tuple[str, ...]] = field(default_factory=dict)

    def get(self, qid: str) -> tuple[str, ...]:
        return self.answers.get(qid, ())


def _cell(schema: Schema, qid: str, raw: str) -> tuple[str, ...]:
    text = (raw or "").strip()
    if not text:
        return ()
    if schema.question(qid).kind == "multi":
        parts = [p.strip() for p in text.split(";")]
        seen: list[str] = []
        for part in parts:
            if part and part not in seen:
                seen.append(part)
        return tuple(seen)
    return (text,)


def load_responses(csv_text: str, schema: Schema) -> list[Response]:
    reader = csv.reader(io.StringIO(csv_text))
    try:
        header = [h.strip() for h in next(reader)]
    except StopIteration:
        return []
    if not header or header[0] != "respondent":
        raise LoadError("the first column must be 'respondent'")
    known = set(schema.ids())
    columns = []
    for name in header[1:]:
        if name in known:
            columns.append(name)
        else:
            warn_once(f"column:{name}", f"ignoring unknown column {name!r}")
            columns.append(None)
    responses: list[Response] = []
    seen: set[str] = set()
    for lineno, row in enumerate(reader, 2):
        if not row or not any(cell.strip() for cell in row):
            continue
        who = row[0].strip()
        if not who:
            raise LoadError(f"line {lineno}: missing respondent")
        if who in seen:
            raise LoadError(f"line {lineno}: duplicate respondent {who!r}")
        seen.add(who)
        answers: dict[str, tuple[str, ...]] = {}
        for qid, raw in zip(columns, row[1:]):
            if qid is None:
                continue
            values = _cell(schema, qid, raw)
            if values:
                answers[qid] = values
        responses.append(Response(who, answers))
    return responses
