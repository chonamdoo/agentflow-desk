"""Command line: ``python -m syncplan.cli SOURCE.lst DEST.lst [--delete]``."""

from __future__ import annotations

import sys
from pathlib import Path

from syncplan import fixes
from syncplan.plan import plan_sync
from syncplan.render import render_plan

USAGE = "usage: syncplan SOURCE.lst DEST.lst [--delete] | --known-fixes\n"


def main(argv: list[str] | None = None) -> int:
    args = list(sys.argv[1:] if argv is None else argv)
    if args == ["--known-fixes"]:
        sys.stdout.write(fixes.describe() + "\n")
        return 0
    delete = "--delete" in args
    files = [a for a in args if a != "--delete"]
    if len(files) != 2 or any(a.startswith("--") for a in files):
        sys.stderr.write(USAGE)
        return 2
    try:
        # newline="" keeps the listing bytes as the lister wrote them
        texts = []
        for filename in files:
            with Path(filename).open(encoding="utf-8", newline="") as source:
                texts.append(source.read())
        sys.stdout.write(render_plan(plan_sync(*texts, delete=delete)) + "\n")
    except (OSError, ValueError) as exc:
        sys.stderr.write(f"syncplan: {exc}\n")
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
