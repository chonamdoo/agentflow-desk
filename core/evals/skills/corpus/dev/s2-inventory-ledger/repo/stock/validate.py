"""Validation of movement quantities."""

from stock.errors import StockError


def positive_qty(qty: int) -> int:
    """Return `qty` if it is a positive int; raise StockError otherwise."""
    if type(qty) is not int or qty <= 0:
        raise StockError(f"quantity must be a positive int, got {qty!r}")
    return qty


def nonzero_delta(delta: int) -> int:
    """Return `delta` if it is a non-zero int; raise StockError otherwise."""
    if type(delta) is not int or delta == 0:
        raise StockError(f"delta must be a non-zero int, got {delta!r}")
    return delta
