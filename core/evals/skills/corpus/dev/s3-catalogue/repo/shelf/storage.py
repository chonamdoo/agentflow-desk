"""JSON storage of a catalogue and its loans."""

from __future__ import annotations

import json
from datetime import date
from pathlib import Path

from shelf.catalogue import Catalogue
from shelf.loans import Loans
from shelf.models import Book, Member

FORMAT = 2


def dump(loans: Loans) -> dict:
    return {
        "format": FORMAT,
        "books": [b.to_dict() for b in loans.catalogue],
        "members": [m.to_dict() for m in loans.members.values()],
        "since": [[mid, isbn, d.isoformat()] for (mid, isbn), d in sorted(loans._since.items())],
    }


def load_data(data: dict) -> Loans:
    if data.get("format") != FORMAT:
        raise ValueError(f"unsupported catalogue format: {data.get('format')!r}")
    loans = Loans(Catalogue(Book.from_dict(b) for b in data["books"]))
    for m in data.get("members", ()):
        loans.register(Member.from_dict(m))
    for mid, isbn, day in data.get("since", ()):
        loans._since[(mid, isbn)] = date.fromisoformat(day)
    return loans


def load(path: Path) -> Loans:
    return load_data(json.loads(Path(path).read_text(encoding="utf-8")))


def save(loans: Loans, path: Path) -> None:
    Path(path).write_text(json.dumps(dump(loans), indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
