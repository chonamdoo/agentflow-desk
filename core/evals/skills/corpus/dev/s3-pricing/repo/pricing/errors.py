"""Errors of the pricing engine."""


class PricingError(ValueError):
    """Base error of pricing."""


class UnknownSkuError(PricingError):
    """An order line names a SKU the catalog does not have."""


class InvalidQuantityError(PricingError):
    """Quantities are positive integers."""


class InvalidCouponError(PricingError):
    """The coupon code is unknown or its conditions are not met."""


class UnknownRegionError(PricingError):
    """No tax table for the order's region."""
