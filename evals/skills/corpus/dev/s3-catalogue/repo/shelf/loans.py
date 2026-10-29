"""Members and loans."""

from __future__ import annotations

from datetime import date, timedelta

from shelf import log, settings
from shelf.catalogue import Catalogue
from shelf.errors import NoCopiesLeft, ShelfError, UnknownMember
from shelf.models import Member


class LoanLimitReached(ShelfError):
    """The member already has the maximum number of loans."""


class Loans:
    """Who has which copy, and since when."""

    def __init__(self, catalogue: Catalogue):
        self.catalogue = catalogue
        self.members: dict[str, Member] = {}
        self._since: dict[tuple[str, str], date] = {}

    def register(self, member: Member) -> None:
        self.members[member.member_id] = member

    def member(self, member_id: str) -> Member:
        try:
            return self.members[member_id]
        except KeyError:
            raise UnknownMember(member_id) from None

    def on_loan(self, isbn: str) -> int:
        return sum(m.loans.count(isbn) for m in self.members.values())

    def available(self, isbn: str) -> int:
        """Copies of ``isbn`` that are on the shelf right now."""
        return self.catalogue.get(isbn).copies - self.on_loan(isbn)

    def checkout(self, member_id: str, isbn: str, today: date) -> date:
        member = self.member(member_id)
        if len(member.loans) >= settings.MAX_LOANS_PER_MEMBER:
            raise LoanLimitReached(member_id)
        if self.available(isbn) <= 0:
            raise NoCopiesLeft(isbn)
        member.loans.append(isbn)
        self._since[(member_id, isbn)] = today
        log.emit("loan.checkout", isbn=isbn, member=member_id)
        return today + timedelta(days=settings.LOAN_DAYS)

    def give_back(self, member_id: str, isbn: str) -> None:
        member = self.member(member_id)
        member.loans.remove(isbn)
        self._since.pop((member_id, isbn), None)
        log.emit("loan.return", isbn=isbn, member=member_id)

    def overdue(self, today: date) -> list[tuple[str, str, int]]:
        """(member_id, isbn, days late) of every overdue loan, most late first."""
        late = []
        for (member_id, isbn), since in self._since.items():
            days = (today - since).days - settings.LOAN_DAYS
            if days > 0:
                late.append((member_id, isbn, days))
                log.emit("loan.overdue", isbn=isbn, member=member_id, days=days)
        return sorted(late, key=lambda t: (-t[2], t[0], t[1]))
