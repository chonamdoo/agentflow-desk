"""Reason codes of ledger entries."""

from enum import Enum


class Reason(str, Enum):
    """Why a quantity moved."""

    RECEIPT = "receipt"
    SHIPMENT = "shipment"
    ADJUSTMENT = "adjustment"
