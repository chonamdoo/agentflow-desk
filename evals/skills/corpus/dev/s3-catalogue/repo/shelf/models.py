"""Records of the catalogue."""

from __future__ import annotations

from dataclasses import dataclass, field


@dataclass(frozen=True)
class Book:
    isbn: str
    title: str
    authors: tuple[str, ...]
    year: int
    tags: tuple[str, ...] = ()
    copies: int = 1

    def to_dict(self) -> dict:
        return {"isbn": self.isbn, "title": self.title, "authors": list(self.authors),
                "year": self.year, "tags": list(self.tags), "copies": self.copies}

    @classmethod
    def from_dict(cls, data: dict) -> "Book":
        return cls(isbn=str(data["isbn"]), title=data["title"], authors=tuple(data.get("authors", ())),
                   year=int(data["year"]), tags=tuple(data.get("tags", ())), copies=int(data.get("copies", 1)))


@dataclass
class Member:
    member_id: str
    name: str
    loans: list[str] = field(default_factory=list)

    def to_dict(self) -> dict:
        return {"member_id": self.member_id, "name": self.name, "loans": list(self.loans)}

    @classmethod
    def from_dict(cls, data: dict) -> "Member":
        return cls(member_id=data["member_id"], name=data["name"], loans=list(data.get("loans", ())))
