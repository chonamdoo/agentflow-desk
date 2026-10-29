"""Errors of durlib."""


class DurlibError(ValueError):
    """Base error of durlib."""


class DurationSyntaxError(DurlibError):
    """A duration string that does not parse."""
