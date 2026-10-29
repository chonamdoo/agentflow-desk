"""Plain-text reports."""

from __future__ import annotations

from collections.abc import Sequence

from surveykit import tabulate
from surveykit.loader import Response
from surveykit.mathutil import as_decimal, as_percent, share
from surveykit.schema import Schema


def _table(headers: Sequence[str], rows: Sequence[Sequence[str]]) -> str:
    """Columns padded to their widest cell; the first column left-aligned,
    the others right-aligned; a dashed line under the header."""
    widths = [len(h) for h in headers]
    for row in rows:
        for i, cell in enumerate(row):
            widths[i] = max(widths[i], len(cell))

    def line(cells: Sequence[str]) -> str:
        out = [cells[0].ljust(widths[0])]
        out += [cell.rjust(widths[i]) for i, cell in enumerate(cells) if i]
        return "  ".join(out).rstrip()

    rule = "  ".join("-" * w for w in widths)
    return "\n".join([line(headers), rule, *(line(r) for r in rows)])


def render_frequency(schema: Schema, responses: Sequence[Response], qid: str) -> str:
    question = schema.question(qid)
    counts = tabulate.frequency(responses, question)
    n = tabulate.respondents(responses, question)
    rows = [[choice, str(count), as_percent(share(count, n))] for choice, count in counts.items()]
    return "\n".join([f"{qid}: {question.text}", _table(["Answer", "Count", "Share"], rows), f"n = {n}"])


def render_ratings(schema: Schema, responses: Sequence[Response], qid: str) -> str:
    question = schema.question(qid)
    summary = tabulate.rating_summary(responses, question)
    rows = [[choice, str(count)] for choice, count in summary["distribution"].items()]
    avg = "-" if summary["mean"] is None else as_decimal(summary["mean"])
    return "\n".join([f"{qid}: {question.text}", _table(["Rating", "Count"], rows),
                      f"n = {summary['count']}, mean = {avg}"])
