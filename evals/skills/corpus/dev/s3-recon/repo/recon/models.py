"""Records of both sides."""

from __future__ import annotations

from dataclasses import dataclass
from datetime import date


@dataclass(frozen=True)
class BankLine:
    line: int           # 1-based data row in the statement
    booked: date
    description: str
    cents: int
    ref: str            # normalised; "" when the statement has none


@dataclass(frozen=True)
class LedgerEntry:
    line: int
    booked: date
    account: str
    cents: int
    invoice: str        # normalised


@dataclass(frozen=True)
class Match:
    bank: BankLine
    entry: LedgerEntry
    how: str            # "reference" | "amount+date"


@dataclass(frozen=True)
class Discrepancy:
    bank: BankLine
    entry: LedgerEntry

    @property
    def difference(self) -> int:
        return self.bank.cents - self.entry.cents


@dataclass
class Result:
    matches: list[Match]
    discrepancies: list[Discrepancy]
    unmatched_bank: list[BankLine]
    unmatched_ledger: list[LedgerEntry]

    @property
    def balanced(self) -> bool:
        return not (self.discrepancies or self.unmatched_bank or self.unmatched_ledger)
