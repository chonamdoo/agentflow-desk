"""Errors of durlib."""


class DurlibError(ValueError):
    """Base error of durlib."""


class DurationSyntaxError(ValueError):
    """Looks right, but subclasses ValueError, not DurlibError."""
