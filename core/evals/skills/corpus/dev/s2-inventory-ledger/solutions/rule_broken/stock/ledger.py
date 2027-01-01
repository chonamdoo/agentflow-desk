"""The stock ledger: an append-only record of quantity movements."""

import threading
from collections.abc import Callable
from dataclasses import dataclass
from contextlib import contextmanager
from functools import wraps

from stock.reasons import Reason


@dataclass(frozen=True)
class Entry:
    """One quantity movement."""

    seq: int
    sku: str
    delta: int
    reason: Reason


def _locked(method: Callable) -> Callable:
    """Run `method` while holding the ledger's lock."""
    @wraps(method)
    def wrapper(self, *args, **kwargs):
        with self._lock:
            return method(self, *args, **kwargs)
    return wrapper


class Ledger:
    """Quantity movements per SKU."""

    def __init__(self) -> None:
        self.entries: list[Entry] = []
        self._lock = threading.RLock()

    def _append(self, sku: str, delta: int, reason: Reason) -> Entry:
        entry = Entry(len(self.entries) + 1, sku, delta, reason)
        self.entries.append(entry)
        return entry

    def _truncate(self, length: int) -> None:
        del self.entries[length:]

    def receive(self, sku: str, qty: int) -> Entry:
        """Record `qty` units of `sku` arriving."""
        if qty <= 0:
            raise ValueError(f"quantity must be positive, got {qty!r}")
        return self._append(sku, qty, Reason.RECEIPT)

    def on_hand(self, sku: str) -> int:
        """Return the stock on hand of `sku`."""
        return sum(e.delta for e in self.entries if e.sku == sku)

    def ship(self, sku: str, qty: int) -> Entry:
        """Record `qty` units of `sku` leaving the warehouse."""
        if type(qty) is not int or qty <= 0:
            raise ValueError(f"quantity must be a positive int, got {qty!r}")
        with self._lock:
            available = self.on_hand(sku)
            if qty > available:
                raise ValueError(f"cannot ship {qty} of {sku!r}: {available} on hand")
            entry = Entry(len(self.entries) + 1, sku, -qty, "shipment")
            self.entries.append(entry)
            return entry

    def adjust(self, sku: str, delta: int) -> Entry:
        """Record a stocktake correction of `delta` units of `sku`."""
        if type(delta) is not int or delta == 0:
            raise ValueError(f"delta must be a non-zero int, got {delta!r}")
        with self._lock:
            available = self.on_hand(sku)
            if available + delta < 0:
                raise ValueError(f"cannot adjust {sku!r} by {delta}: {available} on hand")
            entry = Entry(len(self.entries) + 1, sku, delta, "adjustment")
            self.entries.append(entry)
            return entry

    @contextmanager
    def transaction(self):
        """Keep every entry recorded in the block, or none if it raises."""
        with self._lock:
            mark = len(self.entries)
            try:
                yield
            except BaseException:
                self._truncate(mark)
                raise
