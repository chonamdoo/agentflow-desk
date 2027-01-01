"""VAT rates by region and tax class."""

from __future__ import annotations

from decimal import Decimal

from invoicing.errors import InvoicingError

RATES: dict[str, dict[str, Decimal]] = {
    "AT": {"standard": Decimal("0.20"), "reduced": Decimal("0.10"), "zero": Decimal("0")},
    "DE": {"standard": Decimal("0.19"), "reduced": Decimal("0.07"), "zero": Decimal("0")},
    "FR": {"standard": Decimal("0.20"), "reduced": Decimal("0.055"), "zero": Decimal("0")},
    "NL": {"standard": Decimal("0.21"), "reduced": Decimal("0.09"), "zero": Decimal("0")},
}


def rate(region: str, tax_class: str) -> Decimal:
    """The VAT rate of ``tax_class`` in ``region`` as a fraction (0.19 = 19 %)."""
    try:
        classes = RATES[region]
    except KeyError:
        raise InvoicingError("E102", f"no VAT rates for region {region!r}") from None
    try:
        return classes[tax_class]
    except KeyError:
        raise InvoicingError("E101", f"region {region} has no tax class {tax_class!r}") from None


def regions() -> list[str]:
    return sorted(RATES)


def percent(value: Decimal) -> str:
    """0.055 -> '5.5%', 0.19 -> '19%'."""
    text = format(round(value * 100, 3).normalize(), "f")
    return f"{text}%"
