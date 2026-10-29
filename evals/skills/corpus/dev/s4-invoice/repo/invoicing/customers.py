"""Customers."""

from __future__ import annotations

from dataclasses import dataclass

from invoicing.errors import InvoicingError
from invoicing.rates import RATES


@dataclass(frozen=True)
class Customer:
    cid: str
    name: str
    region: str
    vat_id: str | None = None
    reverse_charge: bool = False


def customer(cid: str, name: str, region: str, vat_id: str | None = None, reverse_charge: bool = False) -> Customer:
    """A checked customer: known region, VAT ids without spaces."""
    if region not in RATES:
        raise InvoicingError("E102", f"customer {cid}: no VAT rates for region {region!r}")
    vat = vat_id.replace(" ", "").upper() if vat_id else None
    return Customer(cid, name.strip(), region, vat, reverse_charge)
