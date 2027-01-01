"""Validate the rows of a CSV file."""
# SPDX-License-Identifier: Apache-2.0

import csv
from pathlib import Path

from rowcheck.output import report

REQUIRED = ("id", "email", "age")


def _first_failure(row: dict, seen: set) -> str | None:
    ident = row.get("id") or ""
    if not ident.isdigit() or int(ident) < 1 or int(ident) in seen:
        return "id"
    seen.add(int(ident))
    local, at, domain = (row.get("email") or "").partition("@")
    if not at or not local or not domain or "@" in domain:
        return "email"
    age = row.get("age") or ""
    if not age.isdigit() or int(age) > 150:
        return "age"
    return None


def validate_file(path: str | Path) -> int:
    """Report the bad rows of a CSV file and return how many there are."""
    with open(path, "r", newline="", encoding="utf8") as handle:
        reader = csv.DictReader(handle)
        missing = [c for c in REQUIRED if c not in (reader.fieldnames or [])]
        if missing:
            raise ValueError(f"missing columns: {', '.join(missing)}")
        bad = 0
        seen: set = set()
        for number, row in enumerate(reader, start=1):
            column = _first_failure(row, seen)
            if column is not None:
                bad += 1
                report(f"row {number}: {column}")
    print(f"{bad} bad rows")
    return bad
