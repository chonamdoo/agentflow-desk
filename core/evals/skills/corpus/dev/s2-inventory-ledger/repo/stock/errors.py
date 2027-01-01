"""Errors raised by the stock package."""


class StockError(ValueError):
    """A movement the ledger refuses to record."""


class InsufficientStock(StockError):
    """The movement would make the stock on hand negative."""
