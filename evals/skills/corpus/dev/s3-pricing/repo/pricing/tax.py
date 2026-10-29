"""VAT per region and tax category."""

from __future__ import annotations

from decimal import Decimal

from pricing.errors import UnknownRegionError
from pricing.money import ZERO, percent_of, quantize

RATES: dict[str, dict[str, Decimal]] = {
    "DE": {"standard": Decimal("19"), "reduced": Decimal("7"), "zero": Decimal("0")},
    "AT": {"standard": Decimal("20"), "reduced": Decimal("10"), "zero": Decimal("0")},
    "FR": {"standard": Decimal("20"), "reduced": Decimal("5.5"), "zero": Decimal("0")},
}


def rates_for(region: str) -> dict[str, Decimal]:
    try:
        return RATES[region]
    except KeyError:
        raise UnknownRegionError(f"no tax table for region {region!r}") from None


def tax_by_category(taxable: dict[str, Decimal], region: str) -> dict[str, Decimal]:
    """Category -> tax on the summed taxable amount of that category, rounded once."""
    rates = rates_for(region)
    out = {}
    for category in sorted(taxable):
        rate = rates[category]
        out[category] = quantize(percent_of(taxable[category], rate)) if rate else ZERO
    return out
