"""Command line entry point: `python -m tsheet.cli FILE [--legacy]`."""

from __future__ import annotations

import sys

from tsheet.errors import TsheetError
from tsheet.legacy import flat_export
from tsheet.parse import parse_lines
from tsheet.report import weekly_report


def main(argv: list[str]) -> int:
    if not argv:
        sys.stderr.write("usage: tsheet FILE [--legacy]\n")
        return 2
    try:
        with open(argv[0], encoding="utf-8") as handle:
            entries = parse_lines(handle.read())
    except (OSError, TsheetError) as exc:
        sys.stderr.write(f"tsheet: {exc}\n")
        return 1
    output = flat_export(entries) if "--legacy" in argv[1:] else weekly_report(entries)
    sys.stdout.write(output + "\n")
    return 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
