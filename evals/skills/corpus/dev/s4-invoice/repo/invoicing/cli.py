"""Command line: ``python -m invoicing.cli ORDER`` prints the invoice of an order file.

An order file starts with ``customer: <id>, <name>, <region>[, <VAT id>]``
and ``date: YYYY-MM-DD`` lines, then invoice lines (see ``lines.parse_lines``).
"""

from __future__ import annotations

import sys
from datetime import date
from pathlib import Path

from invoicing.customers import customer
from invoicing.invoice import build_invoice
from invoicing.lines import parse_lines
from invoicing.render import render
from invoicing.store import InvoiceStore


def main(argv: list[str] | None = None) -> int:
    args = list(sys.argv[1:] if argv is None else argv)
    if len(args) != 1:
        sys.stderr.write("usage: invoicing ORDER\n")
        return 2
    try:
        head, body = [], []
        for raw in Path(args[0]).read_text(encoding="utf-8").splitlines():
            key = raw.split(":", 1)[0].strip()
            (head if key in ("customer", "date") else body).append(raw)
        fields = {k.strip(): v.strip() for k, v in (h.split(":", 1) for h in head)}
        who = customer(*[p.strip() for p in fields["customer"].split(",")])
        invoice = build_invoice(who, parse_lines("\n".join(body)), InvoiceStore(), date.fromisoformat(fields["date"]))
        sys.stdout.write(render(invoice) + "\n")
    except (OSError, KeyError, ValueError, TypeError) as exc:
        sys.stderr.write(f"invoicing: {exc}\n")
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
