"""Command line: ``python -m bracket.cli FORMAT ROSTER [--courts N]``."""

from __future__ import annotations

import sys
from pathlib import Path

from bracket import formats
from bracket.players import parse_roster
from bracket.render import render_text
from bracket.schedule import assign_courts


def main(argv: list[str] | None = None) -> int:
    args = list(sys.argv[1:] if argv is None else argv)
    courts = None
    if "--courts" in args:
        at = args.index("--courts")
        try:
            courts = int(args[at + 1])
        except (IndexError, ValueError):
            sys.stderr.write("--courts needs a number\n")
            return 2
        del args[at:at + 2]
    if len(args) != 2:
        sys.stderr.write(f"usage: bracket {{{'|'.join(formats.names())}}} ROSTER [--courts N]\n")
        return 2
    name, roster = args
    try:
        bracket = formats.build(name, parse_roster(Path(roster).read_text(encoding="utf-8")))
        schedule = assign_courts(bracket, courts) if courts else None
        sys.stdout.write(render_text(bracket, schedule) + "\n")
    except (OSError, ValueError) as exc:
        sys.stderr.write(f"bracket: {exc}\n")
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
