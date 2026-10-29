"""Errors of kvsnap."""


class KVError(ValueError):
    """Base error of kvsnap."""


class InvalidKeyError(KVError):
    """Keys are non-empty strings without control characters."""


class InvalidValueError(KVError):
    """Values must be JSON-representable."""


class MissingKeyError(KVError, KeyError):
    """The key is not in the store (or has expired)."""

    def __str__(self) -> str:
        return f"no such key: {self.args[0]!r}"


class UnknownSnapshotError(KVError):
    """No snapshot with that id is retained."""


class UnsupportedVersionError(KVError):
    """The file was written by a format version this kvsnap cannot read."""


class CorruptFileError(KVError):
    """The file is not a well-formed kvsnap file."""
