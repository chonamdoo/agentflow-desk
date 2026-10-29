"""``python -m recon <statement.csv> <ledger.csv>``"""

from __future__ import annotations

import sys
from pathlib import Path

from recon.bank import read_statement
from recon.ledger import read_ledger
from recon.matching import reconcile
from recon.report import render


def main(argv: list[str]) -> int:
    if len(argv) != 2:
        sys.stderr.write("usage: python -m recon <statement.csv> <ledger.csv>\n")
        return 2
    lines = read_statement(Path(argv[0]).read_text(encoding="utf-8"))
    entries = read_ledger(Path(argv[1]).read_text(encoding="utf-8"))
    result = reconcile(lines, entries)
    sys.stdout.write(render(result))
    return 0 if result.balanced else 1


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
