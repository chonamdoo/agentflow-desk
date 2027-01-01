"""The one error type of invoicing, with a stable code per failure."""

from __future__ import annotations

#: Every error code invoicing raises, with what it means.
CODES = {
    "E101": "unknown tax class",
    "E102": "unknown region",
    "E103": "reverse charge without a VAT id",
    "E201": "malformed document number",
    "E202": "document number out of sequence",
    "E203": "unknown document series",
    "E301": "amount is not an exact decimal",
    "E401": "invoice without lines",
    "E402": "document number already issued",
    "E403": "unknown document number",
    "E404": "credited line not on the invoice",
    "E405": "credit exceeds the invoice total",
}


class InvoicingError(ValueError):
    """``InvoicingError(code, message)``; ``str()`` is ``"<code>: <message>"``."""

    def __init__(self, code: str, message: str) -> None:
        super().__init__(f"{code}: {message}")
        self.code = code
