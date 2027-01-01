"""Command line: ``python -m shelf <catalogue.json> <command> [args]``."""

from __future__ import annotations

import sys

from shelf import report, storage


def main(argv: list[str]) -> int:
    if len(argv) < 2:
        sys.stderr.write("usage: python -m shelf <catalogue.json> report|find|author|search [text]\n")
        return 2
    loans = storage.load(argv[0])
    command, rest = argv[1], " ".join(argv[2:])
    if command == "report":
        out = report.loan_summary(loans)
    elif command == "find":
        out = report.titles(loans, rest)
    elif command == "search":
        out = report.matches(loans, rest)
    elif command == "author":
        out = report.by_author(loans, rest)
    else:
        sys.stderr.write(f"unknown command {command!r}\n")
        return 2
    sys.stdout.write(out + "\n")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
