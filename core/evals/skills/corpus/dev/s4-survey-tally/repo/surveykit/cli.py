"""Command line: ``python -m surveykit.cli REPORT SCHEMA RESPONSES QID [QID...]``."""

from __future__ import annotations

import sys
from pathlib import Path

from surveykit import registry
from surveykit.loader import load_responses
from surveykit.schema import load_schema


def main(argv: list[str] | None = None) -> int:
    args = list(sys.argv[1:] if argv is None else argv)
    if len(args) < 4:
        sys.stderr.write(f"usage: surveykit {{{'|'.join(registry.names())}}} SCHEMA RESPONSES QID [QID...]\n")
        return 2
    report, schema_path, responses_path, *qids = args
    try:
        schema = load_schema(Path(schema_path).read_text(encoding="utf-8"))
        responses = load_responses(Path(responses_path).read_text(encoding="utf-8"), schema)
        sys.stdout.write(registry.run(report, schema, responses, *qids) + "\n")
    except (OSError, ValueError) as exc:
        sys.stderr.write(f"surveykit: {exc}\n")
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
